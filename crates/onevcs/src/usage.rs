//! Where a window of GitHub quota went: `onevcs usage report`.
//!
//! The report is the `onevcs-usage-report` crate's; this is what it asks of `onevcs`, so
//! that its requests leave through the one `gh` spawn site and its writes and locks are the
//! ones every other `onevcs` process takes turns on.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use onevcs_usage_report::{Host, Response, Unanswered};
use serde_json::Value;

pub use onevcs_usage_report::{
    Dimension, LabelKey, Listings, Report, ResourceName, WindowChoice, WindowRange,
};

use crate::error::{self, Error, Result};
use crate::gh::{self, Fault, HOST};
use crate::host_query::RepositorySlug;
use crate::{home, lock, yaml};

/// A question for [`report`].
pub type ReportRequest = onevcs_usage_report::ReportRequest<RepositorySlug>;

/// Which CI jobs' records a report fetches.
pub type CiRequest = onevcs_usage_report::CiRequest<RepositorySlug>;

/// The repositories a report fetches CI records from.
pub type CiScope = onevcs_usage_report::CiScope<RepositorySlug>;

/// Answers where the windows `request` names went.
///
/// Sends GitHub nothing but a token's account lookup that is due and, where
/// [`ReportRequest::ci`](onevcs_usage_report::ReportRequest::ci) asks, the artifact
/// listings and downloads those windows need: 60 requests at most. A request GitHub
/// refuses, or one past that stop, leaves its spend in the remainder and is named in the
/// report rather than failing it.
pub fn report(request: &ReportRequest) -> Result<Report> {
    onevcs_usage_report::report(&Onevcs, request)
}

/// This program, as the report asks things of it.
struct Onevcs;

impl Host for Onevcs {
    type Repository = RepositorySlug;
    type Error = Error;
    type Turn = lock::Guard;

    fn slug(repository: &RepositorySlug) -> &str {
        repository.as_str()
    }

    fn refusal(reason: String) -> Error {
        error::invalid(reason)
    }

    fn registered(&self) -> Result<Vec<RepositorySlug>> {
        Ok(crate::registered_identities()?
            .iter()
            .filter_map(|identity| gh::slug(identity)?.parse().ok())
            .collect())
    }

    fn get(&self, path: &str, token: Option<&str>) -> std::result::Result<Response, Unanswered> {
        let env: Vec<(&str, &str)> = token.map(|token| ("GH_TOKEN", token)).into_iter().collect();
        let args = [
            "api",
            "--include",
            "--method",
            "GET",
            "--hostname",
            HOST,
            path,
        ];
        let answer = gh::attempt_or_fault(&args, &env).map_err(unread)?;
        if let Some(unanswered) = gh::Unanswered::read("GitHub's REST API", &answer) {
            return Err(match unanswered.rate_limit {
                Some(_) => Unanswered::RateLimited(unanswered.said),
                None => Unanswered::Failed(unanswered.said),
            });
        }
        let response = gh::Response::read(&answer.stdout);
        let link = response.link().map(str::to_owned);
        match response.status {
            Some(status) => Ok(Response {
                status,
                link,
                body: response.body,
            }),
            None => Err(Unanswered::Failed("gh printed no HTTP response".to_owned())),
        }
    }

    fn download(&self, path: &str, limit: u64) -> std::result::Result<Vec<u8>, Unanswered> {
        let args = ["api", "--method", "GET", "--hostname", HOST, path];
        let Some(output) = gh::output_within(&args, limit).map_err(unread)? else {
            return Err(Unanswered::Failed(format!(
                "the archive is over {limit} bytes"
            )));
        };
        if output.status.success() {
            return Ok(output.stdout);
        }
        let said = String::from_utf8_lossy(&output.stderr);
        let said = said.split_whitespace().collect::<Vec<_>>().join(" ");
        let reason = format!("the download was refused: {said}");
        if said.to_lowercase().contains("rate limit") || said.contains("HTTP 429") {
            Err(Unanswered::RateLimited(reason))
        } else {
            Err(Unanswered::Failed(reason))
        }
    }

    fn signed_in_tokens(&self) -> impl Iterator<Item = String> {
        signed_in_accounts().into_iter().filter_map(|account| {
            let mut args = vec!["auth", "token", "--hostname", HOST];
            if let Some(account) = &account {
                args.extend(["--user", account]);
            }
            // Set empty, which `gh` reads as unset: with either set it prints that one back
            // instead of the token it holds.
            let env = [("GH_TOKEN", ""), ("GITHUB_TOKEN", "")];
            gh::attempt_with_env(&args, &env)
                .ok()
                .filter(|answer| answer.code == Some(0))
                .map(|answer| answer.stdout.trim().to_owned())
        })
    }

    fn turn(&self, lock: &Path) -> Result<lock::Guard> {
        if let Some(directory) = lock.parent() {
            home::ensure_dir(directory)?;
        }
        lock::exclusive_at(lock)
    }

    fn replace(&self, path: &Path, contents: &str) -> Result<()> {
        home::atomic_write(path, contents)
    }
}

fn unread(fault: Fault) -> Unanswered {
    match fault {
        Fault::NotStarted(error) => Unanswered::NotSent(error.to_string()),
        Fault::Started(error) => Unanswered::Failed(error.to_string()),
    }
}

/// The accounts `gh` is signed in to on github.com, read from its own `hosts.yml`:
/// `gh auth status` would send GitHub a request for each. `None` alone stands for
/// whichever account `gh` answers with, where that file lists none.
///
/// Where no variable places that file, `gh` keeps it under `AppData` on Windows and the
/// home directory elsewhere. Both are read: an account listed in the one `gh` does not use
/// costs a `gh auth token` it answers with nothing, and no request.
fn signed_in_accounts() -> Vec<Option<String>> {
    let directory = |name: &str| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let placed = directory("GH_CONFIG_DIR")
        .or_else(|| directory("XDG_CONFIG_HOME").map(|config| config.join("gh")));
    let places: Vec<PathBuf> = match placed {
        Some(placed) => vec![placed],
        None => directory("AppData")
            .map(|data| data.join("GitHub CLI"))
            .into_iter()
            .chain(home::home_directory().map(|home| home.join(".config").join("gh")))
            .collect(),
    };
    let accounts: BTreeSet<String> = places
        .iter()
        .filter_map(|config| std::fs::read_to_string(config.join("hosts.yml")).ok())
        .filter_map(|text| yaml::from_str::<Value>(&text).ok())
        .filter_map(|hosts| {
            let users = hosts.get(HOST)?.get("users")?.as_object()?;
            Some(users.keys().cloned().collect::<Vec<_>>())
        })
        .flatten()
        .collect();
    if accounts.is_empty() {
        return vec![None];
    }
    accounts.into_iter().map(Some).collect()
}
