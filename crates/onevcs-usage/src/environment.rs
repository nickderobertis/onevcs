//! Where this process is: its store, its machine and its CI job.

use std::path::PathBuf;
use std::sync::OnceLock;

use crate::model::Ci;
use crate::{CI_INSTANCE_ENV, DIR_ENV, MACHINE_ENV};

/// The root of this process's store: [`DIR_ENV`], else `$ONEVCS_HOME/usage`, else
/// `~/.onevcs/usage`; `None` where none of them names a directory.
///
/// [`DIR_ENV`] or `ONEVCS_HOME` set to nothing answers `None` rather than falling
/// through, as `onevcs` refuses an empty `ONEVCS_HOME`: it is likelier a variable that
/// failed to expand than a choice, and the fallback would write into a real home.
pub fn root() -> Option<PathBuf> {
    let directory = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let usable = |path: PathBuf| Some(path).filter(|path| !path.as_os_str().is_empty());
    if let Some(dir) = directory(DIR_ENV) {
        return usable(dir);
    }
    if let Some(home) = directory("ONEVCS_HOME") {
        return usable(home).map(|home| home.join("usage"));
    }
    let user_home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    directory(user_home)
        .and_then(usable)
        .map(|home| home.join(".onevcs").join("usage"))
}

fn named(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

/// What a writer records as [`Record::machine`](crate::Record::machine):
/// [`MACHINE_ENV`] where it is set to a name, else the host name, else `unknown`.
pub fn machine() -> String {
    static HOST_NAME: OnceLock<String> = OnceLock::new();
    named(MACHINE_ENV).unwrap_or_else(|| HOST_NAME.get_or_init(host_name).clone())
}

/// The standard library has no host name to ask for, so this reads the one Linux
/// publishes and starts `hostname` everywhere else.
///
/// The suite holds both to the host's real name on the platforms CI runs, and drives a
/// `hostname` that is missing, fails or answers no name to `unknown`. CI's macOS lane is
/// where that shows: a Linux that publishes no name would take a mount namespace, so there
/// `a_host_with_no_usable_name_is_unknown` proves that `hostname` is not asked at all.
fn host_name() -> String {
    let published = std::fs::read_to_string("/proc/sys/kernel/hostname").ok();
    let asked = || {
        let answer = std::process::Command::new("hostname").output().ok()?;
        String::from_utf8(answer.stdout)
            .ok()
            .filter(|_| answer.status.success())
    };
    let usable = |name: String| Some(name.trim().to_owned()).filter(|name| !name.is_empty());
    published
        .and_then(usable)
        .or_else(|| asked().and_then(usable))
        .unwrap_or_else(|| "unknown".to_owned())
}

/// What a writer records as [`Record::ci`](crate::Record::ci): the GitHub Actions job
/// this process runs in, or `None` where `GITHUB_ACTIONS` is not `true`.
///
/// [`Ci::instance`] is [`CI_INSTANCE_ENV`]'s and every other field the runner's own
/// variable; one that is unset is the empty string.
pub fn ci() -> Option<Ci> {
    let variable = |name: &str| std::env::var(name).unwrap_or_default();
    (variable("GITHUB_ACTIONS") == "true").then(|| Ci {
        repository: variable("GITHUB_REPOSITORY"),
        workflow: variable("GITHUB_WORKFLOW"),
        job: variable("GITHUB_JOB"),
        run_id: variable("GITHUB_RUN_ID"),
        run_attempt: variable("GITHUB_RUN_ATTEMPT"),
        instance: variable(CI_INSTANCE_ENV),
        runner_os: variable("RUNNER_OS"),
    })
}
