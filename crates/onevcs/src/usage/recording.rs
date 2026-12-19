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

/// Whether `arguments` may give `gh` an `Authorization` header: it is sent instead of the token
/// `gh` holds, and what it holds is not read here.
///
/// Any argument that names the header is taken for one, alone or written onto an option,
/// whichever option that is: which of them `gh` reads a header from is `gh`'s to decide and to
/// change. Where one was not, the record names no credential, and never one that was not sent.
fn may_name_authorization(arguments: &[OsString]) -> bool {
    arguments.iter().any(|argument| {
        let argument = argument.to_string_lossy();
        let name = argument.split_once(':').map(|(name, _)| name.trim());
        let name = name.unwrap_or_default().to_ascii_lowercase();
        name.strip_suffix("authorization").is_some_and(|option| {
            option.is_empty() || (option.starts_with('-') && !option.contains(char::is_whitespace))
        })
    })
}

/// Whether `arguments` may have `gh api` answer from its own cache, of which its debug output
/// says nothing.
///
/// Any argument that reads so is taken for it, as one that is another option's value costs
/// nothing: it has an answer's `Date` compared, and only one older than its request is cached.
fn may_ask_the_cache(arguments: &[OsString]) -> bool {
    arguments.iter().any(|argument| {
        let argument = argument.to_string_lossy();
        argument == "--cache" || argument.starts_with("--cache=")
    })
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
    let mut asked = following.map_or_else(Vec::new, |following| following.finish().0);
    let is_cacheable = may_ask_the_cache(arguments);
    for request in &mut asked {
        request.cacheable |= is_cacheable;
    }
    let writer = Writer {
        tool: Tool::PassThrough,
        caller: caller.unwrap_or_else(unknown),
    };
    let tokens = (!may_name_authorization(arguments)).then_some(Tokens { gh: &gh, env: &[] });
    requests::record(&asked, &writer, tokens.as_ref());
    ended.map_err(error::at("read the end of", &gh))
}
