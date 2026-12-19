//! Running `gh` so that the requests it makes are recorded, and nothing it is seen to do
//! changes.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

use super::capture::{self, Follower, Following, Passing, Setting};
use super::credential::Tokens;
use super::requests::{self, Tool, Writer};
use super::{operation, processes, shim};
use crate::error::{self, Result};

/// The real `gh` the pass-through runs, where `PATH` is not to be asked.
const REAL_GH_ENV: &str = "ONEVCS_USAGE_REAL_GH";

/// Which process is capturing a `gh` it started, and what `GH_DEBUG` was before it did:
/// `<pid>:-` where it was unset, else `<pid>:=<value>`.
///
/// Only a process that one started itself is already captured. Everything under `gh` — an
/// extension, a hook of a repository it clones — inherits this too, and what such a process
/// asks of `gh` through the shim is its own.
const CAPTURED_BY_ENV: &str = "ONEVCS_USAGE_CAPTURED_BY";

pub(super) fn is_disabled() -> bool {
    std::env::var_os(onevcs_usage::DISABLE_ENV).is_some_and(|value| value == "1")
}

/// What `gh` is told of the capture it is started under.
#[derive(Debug)]
pub(super) struct Handover {
    /// The process capturing this one, where one says it is.
    by: Option<u32>,
    /// The `GH_DEBUG` this process's caller set.
    gh_debug: Option<OsString>,
}

impl Handover {
    pub fn of_this_call() -> Self {
        let inherited = std::env::var(CAPTURED_BY_ENV).ok().and_then(|said| {
            let (pid, before) = said.split_once(':')?;
            let gh_debug = match before {
                "-" => None,
                before => Some(before.strip_prefix('=')?.into()),
            };
            Some(Self {
                by: Some(pid.parse().ok()?),
                gh_debug,
            })
        });
        inherited.unwrap_or_else(|| Self {
            by: None,
            gh_debug: std::env::var_os(capture::DEBUG_ENV),
        })
    }

    /// Whether the process that started this one is already capturing it.
    fn is_captured(&self) -> bool {
        self.by.is_some_and(processes::is_started_by)
    }

    /// Has `command` write its requests down for this process to read.
    pub fn give(&self, command: &mut Command) {
        let before = match &self.gh_debug {
            Some(value) => format!("={}", value.to_string_lossy()),
            None => "-".to_owned(),
        };
        command
            .env(capture::DEBUG_ENV, capture::DEBUG_REQUESTS)
            .env(CAPTURED_BY_ENV, format!("{}:{before}", std::process::id()));
    }

    fn setting(&self) -> Setting {
        Setting::read(self.gh_debug.clone(), std::env::var_os("DEBUG"))
    }
}

/// Records the requests of one `gh` this library starts.
#[derive(Debug)]
pub(crate) struct Recorder<'a> {
    gh: &'a Path,
    env: &'a [(&'a str, &'a str)],
    handover: Handover,
}

impl<'a> Recorder<'a> {
    /// The recorder of a `gh` run as the program `gh` with `env` over this process's own, or
    /// `None` where nothing is to be recorded.
    pub fn of(gh: &'a Path, env: &'a [(&'a str, &'a str)]) -> Option<Self> {
        (!is_disabled()).then(|| Self {
            gh,
            env,
            handover: Handover::of_this_call(),
        })
    }

    /// Has `gh` show this recorder its requests, and hand what it runs this thread's labels.
    pub fn give(&self, command: &mut Command) {
        self.handover.give(command);
        command.envs(operation::labelled(onevcs_usage::child_env));
    }

    /// What will read `gh`'s standard error as it writes it, where there can be one.
    pub fn follower(&self) -> Option<Follower> {
        Follower::ready(self.handover.setting(), Passing::Back)
    }

    /// Records what a `gh` that has ended asked, and answers what it said to its caller.
    pub fn finish(&self, following: Following) -> Vec<u8> {
        let (asked, said) = following.finish();
        self.record(&asked);
        said
    }

    /// [`Recorder::finish`], of a `gh` whose standard error was kept whole.
    pub fn read(&self, stderr: &[u8]) -> Vec<u8> {
        let mut reader = capture::Reader::new(self.handover.setting());
        let mut said = reader.read(stderr);
        said.append(&mut reader.end());
        self.record(&reader.requests());
        said
    }

    fn record(&self, asked: &[capture::Request]) {
        let caller = std::env::current_exe()
            .ok()
            .and_then(|path| requests::executable_name(&path));
        let writer = Writer {
            tool: Tool::Onevcs,
            caller: caller.unwrap_or_else(unknown),
        };
        let tokens = Tokens {
            gh: self.gh,
            env: self.env,
        };
        operation::labelled(|| requests::record(asked, &writer, Some(&tokens)));
    }
}

fn unknown() -> String {
    "unknown".to_owned()
}

fn real_gh() -> Result<PathBuf> {
    let Some(named) = std::env::var_os(REAL_GH_ENV).filter(|value| !value.is_empty()) else {
        return shim::real_gh().ok_or_else(|| {
            error::invalid(format!(
                "no gh on PATH but the usage shim; install the GitHub CLI, or name it with \
                 {REAL_GH_ENV}"
            ))
        });
    };
    let named = PathBuf::from(named);
    if !named.is_absolute() || shim::is_shim(&named) {
        return Err(error::invalid(format!(
            "{REAL_GH_ENV} must be the absolute path of the GitHub CLI itself, not {}",
            named.display()
        )));
    }
    Ok(named)
}

/// Whether `arguments` give `gh` an `Authorization` header, as `gh api` takes one: it is sent
/// instead of the token `gh` holds, and what it holds is not read here.
///
/// Asked of every command, as an alias of `gh api` takes the same option under another name. One
/// of another meaning, such as `gh pr create --head`'s `-H`, can only be taken for a header
/// where it names `authorization:…`, and then the record names no credential.
fn names_authorization_header(arguments: &[OsString]) -> bool {
    let is_authorization = |header: &str| {
        let name = header.split_once(':').map(|(name, _)| name.trim());
        name.is_some_and(|name| name.eq_ignore_ascii_case("authorization"))
    };
    let mut options = arguments.iter().map(|argument| argument.to_string_lossy());
    while let Some(option) = options.next().filter(|option| option != "--") {
        let written = if let Some(long) = option.strip_prefix("--header") {
            match long.strip_prefix('=') {
                None if !long.is_empty() => continue,
                written => written,
            }
        } else {
            // `-i` is the one short option of `gh api` that others may follow in one word.
            let short = option
                .strip_prefix('-')
                .map(|it| it.trim_start_matches('i'));
            let Some(short) = short.and_then(|it| it.strip_prefix('H')) else {
                continue;
            };
            (!short.is_empty()).then_some(short.strip_prefix('=').unwrap_or(short))
        };
        let is_named = match written {
            Some(header) => is_authorization(header),
            None => options
                .next()
                .is_some_and(|header| is_authorization(&header)),
        };
        if is_named {
            return true;
        }
    }
    false
}

/// Runs the real `gh` with `arguments` in this process's place: on its standard input, output
/// and error, reached by the signals sent to this process, and recorded.
pub(super) fn pass_through(arguments: &[OsString]) -> Result<ExitStatus> {
    let gh = real_gh()?;
    let mut command = Command::new(&gh);
    command.args(arguments);
    let handover = Handover::of_this_call();
    let follower = (!is_disabled() && !handover.is_captured())
        .then(|| Follower::ready(handover.setting(), Passing::Through))
        .flatten();
    let Some(follower) = follower else {
        return processes::start(&mut command)
            .and_then(processes::Passed::wait)
            .map_err(error::at("run", &gh));
    };
    // Asked while whoever started this process is still there to be named.
    let caller = processes::parent().and_then(processes::name_of);
    handover.give(&mut command);
    command.stderr(Stdio::piped());
    let mut passed = processes::start(&mut command).map_err(error::at("run", &gh))?;
    let following = passed
        .child
        .stderr
        .take()
        .map(|stderr| follower.follow(stderr));
    let ended = passed.wait();
    let asked = following.map(|following| following.finish().0);
    let writer = Writer {
        tool: Tool::PassThrough,
        caller: caller.unwrap_or_else(unknown),
    };
    let tokens = (!names_authorization_header(arguments)).then_some(Tokens { gh: &gh, env: &[] });
    requests::record(&asked.unwrap_or_default(), &writer, tokens.as_ref());
    ended.map_err(error::at("read the end of", &gh))
}
