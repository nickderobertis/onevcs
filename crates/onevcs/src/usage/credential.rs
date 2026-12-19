//! Which token a request used, as a fingerprint of it.
//!
//! `gh` masks the token in its debug output, so this reads it where `gh` does: from the two
//! variables it takes one from, and otherwise from `gh auth token`, which sends no request.
//! That second answer is kept as a fingerprint under `credential/` in the usage store, and
//! asked for again only once `gh`'s `hosts.yml` has been written since.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::UNIX_EPOCH;

use onevcs_usage::{Credential, Fingerprint};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::capture;
use super::recording::Handover;
use crate::gh::HOST;
use crate::home;

const SCHEMA_VERSION: u32 = 1;

/// Where a `gh` process finds the token it sends.
#[derive(Debug)]
pub(super) struct Tokens<'a> {
    /// The `gh` it ran.
    pub gh: &'a Path,
    /// What it was run with over this process's own environment.
    pub env: &'a [(&'a str, &'a str)],
}

/// What `gh auth token` answered, and what `gh`'s configuration was when it did.
#[derive(Debug, Serialize, Deserialize)]
struct Kept {
    schema_version: u32,
    configuration: String,
    credential: Option<Credential>,
}

impl Tokens<'_> {
    /// The credential github.com's API was sent, where it can be read.
    pub fn credential(&self) -> Option<Credential> {
        ["GH_TOKEN", "GITHUB_TOKEN"]
            .iter()
            .find_map(|name| self.variable(name))
            .and_then(|token| credential(&token))
            .or_else(|| self.signed_in())
    }

    fn variable(&self, name: &str) -> Option<String> {
        let given = self.env.iter().rev().find(|(set, _)| *set == name);
        match given {
            Some((_, value)) => Some((*value).to_owned()),
            None => std::env::var(name).ok(),
        }
        .filter(|value| !value.is_empty())
    }

    fn signed_in(&self) -> Option<Credential> {
        let places = configurations();
        let path = kept_at(&places)?;
        let configuration = written(&places);
        let kept = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<Kept>(&text).ok())
            .filter(|kept| kept.schema_version == SCHEMA_VERSION);
        if let Some(kept) = kept.filter(|kept| kept.configuration == configuration) {
            return kept.credential;
        }
        // A store that takes no answer would have `gh` asked again at every call.
        let keep = |credential: Option<Credential>| {
            let kept = Kept {
                schema_version: SCHEMA_VERSION,
                configuration: configuration.clone(),
                credential,
            };
            let text = serde_json::to_string(&kept).ok()?;
            home::atomic_write(&path, &text).ok()
        };
        keep(None)?;
        let answered = self.ask();
        keep(answered.clone())?;
        answered
    }

    /// Asks `gh` itself, which a shim standing in for it hands straight on.
    fn ask(&self) -> Option<Credential> {
        let mut command = Command::new(self.gh);
        command
            .args(["auth", "token", "--hostname", HOST])
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        Handover::of_this_call().give(&mut command);
        command.env_remove(capture::DEBUG_ENV);
        let answer = command.output().ok()?;
        let token = String::from_utf8(answer.stdout).ok()?;
        credential(token.trim()).filter(|_| answer.status.success())
    }
}

fn digits(bytes: impl AsRef<[u8]>) -> String {
    let digest = Sha256::digest(bytes);
    digest[..4].iter().map(|b| format!("{b:02x}")).collect()
}

fn credential(token: &str) -> Option<Credential> {
    if token.is_empty() {
        return None;
    }
    let token_type = [
        ("ghp_", "classic-pat"),
        ("github_pat_", "fine-grained-pat"),
        ("gho_", "oauth"),
        ("ghu_", "user-to-server"),
        ("ghs_", "installation"),
    ]
    .iter()
    .find_map(|(prefix, kind)| token.starts_with(prefix).then_some(*kind))
    .unwrap_or("unknown");
    Some(Credential {
        fingerprint: Fingerprint::try_from(digits(token)).ok()?,
        token_type: token_type.to_owned(),
    })
}

/// The directories `gh` may keep its configuration in.
///
/// Where no variable places it, `gh` keeps it under `AppData` on Windows and the home
/// directory elsewhere, and both are answered.
pub(super) fn configurations() -> Vec<PathBuf> {
    let directory = |name: &str| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let placed = directory("GH_CONFIG_DIR")
        .or_else(|| directory("XDG_CONFIG_HOME").map(|config| config.join("gh")));
    match placed {
        Some(placed) => vec![placed],
        None => directory("AppData")
            .map(|data| data.join("GitHub CLI"))
            .into_iter()
            .chain(home::home_directory().map(|home| home.join(".config").join("gh")))
            .collect(),
    }
}

/// The file that holds what was answered under the configuration in `places`.
fn kept_at(places: &[PathBuf]) -> Option<PathBuf> {
    let named: Vec<u8> = places
        .iter()
        .flat_map(|place| [place.as_os_str().as_encoded_bytes(), b"\0"].concat())
        .collect();
    let root = onevcs_usage::root()?.join("credential");
    Some(root.join(format!("{}.json", digits(named))))
}

/// When each `hosts.yml` in `places` was last written, and how long it is.
fn written(places: &[PathBuf]) -> String {
    let stamps: Vec<String> = places
        .iter()
        .map(|place| {
            let file = std::fs::metadata(place.join("hosts.yml"));
            file.map_or_else(
                |_| "none".to_owned(),
                |file| {
                    let modified = file.modified().ok();
                    let at = modified.and_then(|at| at.duration_since(UNIX_EPOCH).ok());
                    format!("{}-{}", at.unwrap_or_default().as_nanos(), file.len())
                },
            )
        })
        .collect();
    stamps.join(" ")
}
