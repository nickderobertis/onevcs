//! GitHub usage: the requests of every `gh` this crate starts or stands in front of,
//! recorded as they are made, and where a window of quota went.
//!
//! `capture` reads the requests out of what `gh` says under `GH_DEBUG=api`, `requests` makes
//! a record of each, and `recording` is the two ways that is reached: a `gh` this library
//! starts, from `gh.rs`, and the pass-through a `shim` puts in front of everybody else's.
//! Recording sends GitHub nothing, and a call nobody could record is made all the same.
//! `compact` keeps the store those records go to within its retention.
//!
//! The report is the `onevcs-usage-report` crate's; this is what it asks of `onevcs`, so
//! that its requests leave through the one `gh` spawn site and its writes and locks are the
//! ones every other `onevcs` process takes turns on.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;

use onevcs_usage_report::{Host, Response, Unanswered};
use serde_json::Value;

pub use onevcs_usage_report::{
    Dimension, LabelKey, Listings, Report, ResourceName, WindowChoice, WindowRange,
};

use crate::error::{self, Error, Result};
use crate::gh::{self, Fault, HOST};
use crate::host_query::RepositorySlug;
use crate::{home, lock, yaml};

mod capture;
mod compact;
mod credential;
mod operation;
mod processes;
mod recording;
mod requests;
mod shim;

pub use compact::{Compacted, Compaction};
pub(crate) use operation::{about, running, Saying};
#[cfg(unix)]
pub(crate) use processes::end_by;
pub(crate) use recording::Recorder;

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
    let _running = running("usage report");
    onevcs_usage_report::report(&Onevcs, request)
}

/// Brings this machine's usage store to its retention: compresses each hour that ended 48 or
/// more hours ago, deletes each day that ended 30 or more days ago, and deletes the kept
/// records of each CI artifact GitHub has let go.
///
/// The library form of `onevcs usage compact`. It asks GitHub nothing and writes nothing
/// outside the store. One runs at a time, and another started meanwhile does nothing. What
/// one could not do it answers as an error once it has done the rest, and the next does it.
///
/// An `onevcs` that recorded a request starts this by itself once the last is 24 hours old. A
/// program that links this library instead has no such command of its own to start, so it calls
/// this.
pub fn compact() -> Result<Compaction> {
    compact::compact()
}

/// Runs the real `gh` with `arguments` in this process's place, recording each request it
/// makes, and answers how it ended.
///
/// The library form of `onevcs gh`. `gh` reads this process's standard input and writes to
/// its standard output itself, and everything it says on standard error is passed on as it
/// arrives, but for the debug output recording turns on, unless the caller asked for that. A
/// signal that would end this process is handed to `gh` for as long as it runs.
///
/// The real one is `ONEVCS_USAGE_REAL_GH` where that is set, else the first `gh` on `PATH`
/// that [`install_shim`] did not write.
pub fn pass_through(arguments: &[OsString]) -> Result<ExitStatus> {
    recording::pass_through(arguments)
}

/// Writes into `directory` a `gh`, and on Windows a `gh.cmd`, that runs [`pass_through`] by
/// way of this program, and answers the files written.
///
/// The library form of `onevcs usage shim install`. It takes effect for whoever finds that
/// directory on `PATH` before the real one's. A `gh` there that this did not write is refused.
pub fn install_shim(directory: &Path) -> Result<Vec<PathBuf>> {
    shim::install(directory)
}

/// Deletes from `directory` what [`install_shim`] wrote there and nothing else, and answers
/// the files deleted.
///
/// The library form of `onevcs usage shim remove`.
pub fn remove_shim(directory: &Path) -> Result<Vec<PathBuf>> {
    shim::remove(directory)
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
        lock::exclusive_at(lock::unlinked(lock)?)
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
/// Every place `gh` may keep that file is read: an account listed in one it does not use
/// costs a `gh auth token` it answers with nothing, and no request.
fn signed_in_accounts() -> Vec<Option<String>> {
    let accounts: BTreeSet<String> = credential::configurations()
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
