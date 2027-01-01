//! Driving GitHub through the `gh` CLI.
//!
//! This is the one boundary an offline gate cannot exercise for free, so it is kept
//! narrow and behind one seam: every call goes through [`invoke`] or [`attempt`],
//! and the program either of them runs is `ONEVCS_GH` when that names one. An
//! offline journey therefore fakes GitHub's *decisioning* — which change requests
//! exist, what its checks say, whether a merge is allowed — while the merge itself
//! is performed with real git against a real origin. Nothing about the repository
//! side is simulated.
//!
//! `ONEVCS_GH` is what `tests/smoke/` deliberately never sets: there the program
//! that answers as `gh` is `gh`, which is the only way this module's own reading of
//! what `gh` prints can be wrong in a way a test can see.

use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::Value;

use crate::error::{self, Error, Result};
use crate::rules::WaitSeconds;
use crate::usage::Recorder;

/// Names the program that stands in for `gh`.
pub const PROGRAM_ENV: &str = "ONEVCS_GH";
/// Selects the check-reading strategy, when an operator narrows it. The Actions
/// strategy also reads branch rules; unset, the complete rollup is tried first.
pub const CHECK_SOURCE_ENV: &str = "ONEVCS_CHECK_SOURCE";
/// How long a wait for the host's checks may last.
pub const CHECKS_TIMEOUT_ENV: &str = "ONEVCS_CHECKS_TIMEOUT_SECONDS";
/// How often the host is asked again while its checks are unsettled.
pub const CHECKS_POLL_ENV: &str = "ONEVCS_CHECKS_POLL_SECONDS";
/// How long a draft waits for any of its required checks to run before it is lifted
/// so they can — and, after such a lift, how long for them to run again.
pub const DRAFT_GRACE_ENV: &str = "ONEVCS_DRAFT_CHECKS_GRACE_SECONDS";
/// The default grace window. Two minutes is long past the moment a workflow that runs
/// on drafts has registered its first job, and short beside the hour-long bound.
pub const DEFAULT_DRAFT_GRACE_SECONDS: f64 = 120.0;
/// How long a draft's watch reuses a `head_activity` answer that named work in
/// progress before it asks the host again, at the default poll.
///
/// A workflow run between jobs, or an app that keeps its check suite open after its
/// runs finish, can show work in progress with no incomplete check for the whole
/// watch, and asking on every poll then costs two requests every thirty seconds for
/// an answer that moves when the work ends. Five minutes is ten polls. An empty
/// answer, a refusal, or an answer about another commit is never reused. The window
/// scales with `ONEVCS_CHECKS_POLL_SECONDS` (see [`head_activity_reuse`]), so a
/// journey that turns the poll down keeps the real ratio of polls to reuse.
pub const DEFAULT_HEAD_ACTIVITY_REUSE_SECONDS: f64 = 300.0;
/// The default bound on waiting for required checks. Long, because a repository's
/// CI is doing the work and abandoning it mid-flight leaves state nobody recorded.
pub const DEFAULT_CHECKS_TIMEOUT_SECONDS: f64 = 3600.0;
/// The default interval between asking the host again.
///
/// Thirty seconds against an hour-long bound. Each ask is a `gh` subprocess and at
/// least one API call, so a five-second interval spent about three hundred and
/// sixty of them watching a half-hour CI run — for an answer that changes when a
/// job finishes, not when it is asked about. `ONEVCS_CHECKS_POLL_SECONDS` still
/// overrides it, which is how a journey proves a bound rather than waiting one out.
// llmlint: ignore[changed_behavior_has_e2e] observing this default costs thirty seconds
// of sleep; tests/contract.rs holds the number to the contract that publishes it.
pub const DEFAULT_CHECKS_POLL_SECONDS: f64 = 30.0;

/// The program that answers as `gh`.
pub fn program() -> PathBuf {
    std::env::var_os(PROGRAM_ENV)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("gh"))
}

/// What one `gh` invocation wrote, and how it ended.
#[derive(Debug, Clone)]
pub struct Answer {
    /// The status it exited with, or `None` where a signal ended it — the shape
    /// [`std::process::ExitStatus::code`] answers in, kept rather than flattened
    /// into a status no process ever exits with.
    pub code: Option<i32>,
    /// Standard output.
    pub stdout: String,
    /// Standard error.
    pub stderr: String,
}

impl Answer {
    /// The most specific thing it wrote, for a message a human reads.
    pub fn detail(&self) -> String {
        if self.stderr.trim().is_empty() {
            self.stdout.trim().to_owned()
        } else {
            self.stderr.trim().to_owned()
        }
    }
}

/// Run one `gh` invocation and return what it wrote, whatever its status.
///
/// [`invoke`] is this with a non-zero status turned into a refusal, which is right
/// for every call whose answer is only the answer. `gh pr checks` is the exception
/// this exists for: it prints its rollup *and* reports a non-zero status while a
/// check it just reported has not settled, and reading that as a failure would make
/// every unsettled check unreadable.
pub fn attempt(args: &[&str]) -> Result<Answer> {
    attempt_with_env(args, &[])
}

/// [`attempt`], with `env` set on the `gh` process — how a host query hands `gh` the
/// token its caller chose, rather than whatever `gh auth` would pick.
pub fn attempt_with_env(args: &[&str], env: &[(&str, &str)]) -> Result<Answer> {
    attempt_or_fault(args, env).map_err(Fault::into_error)
}

/// [`attempt_with_env`], for a caller to whom a request that may have been sent is not
/// one that never was.
pub(crate) fn attempt_or_fault(
    args: &[&str],
    env: &[(&str, &str)],
) -> std::result::Result<Answer, Fault> {
    let output = run(args, env)?;
    Ok(Answer {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// The labels this implementation gives the calls it makes, declared here once because
/// every `gh` process this crate sends a request through is started by [`start`].
const REST: &str = "rest";
const GRAPHQL: &str = "graphql";
const OTHER: &str = "other";

/// The `gh pr` subcommands `gh` answers through GitHub's GraphQL API.
const GRAPHQL_CHANGE_VERBS: [&str; 10] = [
    "view", "list", "create", "merge", "ready", "edit", "close", "reopen", "checks", "comment",
];

/// Which of this implementation's labels the call `args` makes carries: `gh api graphql`
/// and the `gh pr` verbs known to be GraphQL are `graphql`, every other `gh api` names a
/// REST route, and a command whose API `gh` does not fix by its name is `other`.
fn kind_of(args: &[&str]) -> &'static str {
    match args {
        ["api", rest @ ..] if rest.contains(&"graphql") => GRAPHQL,
        ["api", ..] => REST,
        ["pr", verb, ..] if GRAPHQL_CHANGE_VERBS.contains(verb) => GRAPHQL,
        _ => OTHER,
    }
}

/// Binary-preserving transport for artifact archives.
pub(crate) fn output_with_env(args: &[&str], env: &[(&str, &str)]) -> Result<std::process::Output> {
    run(args, env).map_err(Fault::into_error)
}

/// Runs one `gh`, whose requests are recorded however it ends.
///
/// What it says on standard error is its own under this process's debug setting, and is
/// answered without waiting for a process it left holding that pipe open.
fn run(args: &[&str], env: &[(&str, &str)]) -> std::result::Result<std::process::Output, Fault> {
    use std::io::Read as _;

    let program = program();
    let recording = Recorder::of(&program, env).and_then(|it| Some((it.follower()?, it)));
    let recorder = recording.as_ref().map(|(_, recorder)| recorder);
    let mut started = start(args, env, recorder, Stdio::piped())?;
    let Some((follower, recorder)) = recording else {
        return started.wait_with_output().map_err(Fault::after_start);
    };
    let following = started.stderr.take().map(|said| follower.follow(said));
    let mut stdout = Vec::new();
    let read = match started.stdout.take() {
        Some(mut out) => out.read_to_end(&mut stdout),
        None => Ok(0),
    };
    let ended = started.wait();
    let stderr = following.map_or_else(Vec::new, |following| recorder.finish(following));
    read.map_err(Fault::after_start)?;
    Ok(std::process::Output {
        status: ended.map_err(Fault::after_start)?,
        stdout,
        stderr,
    })
}

/// Why running `gh` gave nothing to read.
#[derive(Debug)]
pub(crate) enum Fault {
    /// It never started, so it sent nothing.
    NotStarted(Error),
    /// It started, and then its output or its end could not be read: whatever it was
    /// asked to send may have been sent.
    Started(Error),
}

impl Fault {
    fn after_start(cause: std::io::Error) -> Self {
        Self::Started(error::at("read the answer of", &program())(cause))
    }

    pub fn into_error(self) -> Error {
        match self {
            Self::NotStarted(error) | Self::Started(error) => error,
        }
    }
}

/// The most [`output_within`] keeps of what `gh` says on standard error, where a refusal
/// is a line or two.
const SAID_LIMIT: usize = 8 * 1024;

/// [`output_with_env`] for an answer somebody else sized: `None` where its standard output
/// runs past `limit` bytes, the process ended there rather than read to its end.
pub(crate) fn output_within(
    args: &[&str],
    limit: u64,
) -> std::result::Result<Option<std::process::Output>, Fault> {
    use std::io::{Read as _, Seek as _};

    // A file rather than a second pipe: a `gh` blocked writing one pipe never closes the
    // other, and only one is read at a time here. The suite fails its creation and the wait
    // below; duplicating it and reading either back take the same two paths, and fail only
    // where the system runs out of descriptors or its own pipe or disk breaks.
    let unsaid = |cause| Fault::NotStarted(error::at("keep what is said by", &program())(cause));
    let mut said = tempfile::tempfile().map_err(unsaid)?;
    let saying = said.try_clone().map_err(unsaid)?;
    let program = program();
    let recorder = Recorder::of(&program, &[]);
    let mut started = start(args, &[], recorder.as_ref(), saying.into())?;
    let mut stdout = Vec::new();
    let read = match started.stdout.take() {
        Some(out) => out.take(limit + 1).read_to_end(&mut stdout),
        None => Ok(0),
    };
    let over = stdout.len() as u64 > limit;
    if over {
        // One that has already exited is the same answer.
        let _ = started.kill();
    }
    let ended = started.wait();
    let mut stderr = Vec::new();
    let kept = said.rewind().and_then(|()| said.read_to_end(&mut stderr));
    if let Some(recorder) = recorder {
        stderr = recorder.read(&stderr);
    }
    stderr.truncate(SAID_LIMIT);
    let status = ended.map_err(Fault::after_start)?;
    read.and(kept).map_err(Fault::after_start)?;
    Ok((!over).then_some(std::process::Output {
        status,
        stdout,
        stderr,
    }))
}

/// The one place a `gh` process is started to send a request: one that started is counted on
/// the calling thread before its answer is read, so one that exits non-zero is counted and
/// one that never started is not.
fn start(
    args: &[&str],
    env: &[(&str, &str)],
    recorder: Option<&Recorder<'_>>,
    stderr: Stdio,
) -> std::result::Result<std::process::Child, Fault> {
    let mut command = Command::new(program());
    if let Some(recorder) = recorder {
        recorder.give(&mut command);
    }
    let started = command
        .args(args)
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(stderr)
        .spawn()
        .map_err(|cause| Fault::NotStarted(error::at("run", &program())(cause)))?;
    crate::remote_calls::count(kind_of(args));
    Ok(started)
}

/// Run one `gh` invocation and return its standard output.
pub fn invoke(args: &[&str]) -> Result<String> {
    let answer = attempt(args)?;
    if answer.code == Some(0) {
        return Ok(answer.stdout);
    }
    Err(refused(args, &answer))
}

/// What GitHub's GraphQL API answers `query` with: the whole page, `errors` beside `data`.
///
/// GitHub answers a query about several things in part, naming what it would not say under
/// `errors`, and `gh` then exits non-zero having printed the page all the same. So a page
/// carrying `data` is the answer whatever `gh` exited with, and anything else is none.
pub(crate) fn graphql_page(query: &str) -> Result<Value> {
    let answer = attempt(&["api", "graphql", "-f", &format!("query={query}")])?;
    match serde_json::from_str::<Value>(answer.stdout.trim()) {
        Ok(page) if page.get("data").is_some_and(Value::is_object) => Ok(page),
        _ => Err(error::invalid(format!(
            "GitHub's GraphQL API did not answer the question: {}",
            answer.detail()
        ))),
    }
}

/// What a `gh` call that did not succeed is reported as, naming what was run — or,
/// where what `gh` wrote says the host did not answer it at all, that
/// [`Unanswered`], so a caller that waits on one can tell it from a refusal.
fn refused(args: &[&str], answer: &Answer) -> Error {
    let reason = format!("gh {} failed: {}", args.join(" "), answer.detail());
    match Unanswered::said_by_gh(args, answer) {
        Some(said) => Unanswered {
            detail: reason,
            ..said
        }
        .into_error(),
        None => Error::Invalid { reason },
    }
}

/// What a `gh` that guards its output takes to print content carrying terminal
/// escape sequences anyway.
const ALLOW_ESCAPES: &str = "--allow-escape-sequences";

/// How a `gh` that has never heard of [`ALLOW_ESCAPES`] says so.
fn unknown_flag(answer: &Answer) -> bool {
    answer
        .stderr
        .contains(&format!("unknown flag: {ALLOW_ESCAPES}"))
}

/// Run one `gh` invocation whose standard output is *content* — a job's log —
/// rather than `gh`'s own words about something.
///
/// `gh` will not print content carrying terminal escape sequences unless it is
/// asked to, and a CI job's log almost always carries colour, so a log fetched
/// without asking comes back as that refusal instead. This asks, and hands back
/// what arrived without stripping anything: the caller stores a log as evidence,
/// and rendering one safely belongs to whatever prints it.
///
/// The flag goes on first and the plain call is the fallback because a `gh` that
/// does not know it rejects it while parsing its arguments, before asking GitHub
/// anything — so either generation of `gh` costs one request. The other order
/// would cost a `gh` that guards its output two.
pub fn invoke_content(args: &[&str]) -> Result<String> {
    let mut asked = args.to_vec();
    asked.push(ALLOW_ESCAPES);
    let answer = attempt(&asked)?;
    if answer.code == Some(0) {
        return Ok(answer.stdout);
    }
    if !unknown_flag(&answer) {
        return Err(refused(&asked, &answer));
    }
    invoke(args)
}

/// Run `asked`, and where `gh` turns it down naming `field`, run `without` instead —
/// for a call that reads one field its caller can do without. Answers what was printed,
/// and which of the two calls printed it.
///
/// Two refusals name the field, and neither is the answer to the rest of the call: a
/// `gh` that predates it rejects it while parsing its arguments, before asking GitHub
/// anything, and GitHub refuses a credential the field is not visible to by failing the
/// *whole* call. So a read whose other fields decide something — whether a change
/// merged — is not lost to the one it could do without. Every other refusal is
/// `asked`'s, unchanged.
pub fn invoke_unless_refused(
    asked: &[&str],
    field: &str,
    without: &[&str],
) -> Result<(String, Answered)> {
    let answer = attempt(asked)?;
    if answer.code == Some(0) {
        return Ok((answer.stdout, Answered::AsAsked));
    }
    if !answer.stderr.contains(field) {
        return Err(refused(asked, &answer));
    }
    let refusal = answer.detail();
    Ok((invoke(without)?, Answered::WithoutTheField { refusal }))
}

/// Which of its two calls [`invoke_unless_refused`] answered with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answered {
    /// The call as asked, the field included.
    AsAsked,
    /// The call without the field, which the first was refused over — carrying what
    /// `gh` said in refusing it, so whoever reports the missing field names why.
    WithoutTheField { refusal: String },
}

/// Parse one `gh --json` response.
pub fn json(raw: &str) -> Result<Value> {
    serde_json::from_str(raw.trim()).map_err(|e| {
        error::invalid(format!(
            "gh returned output that is not JSON ({e}): {raw:?}"
        ))
    })
}

/// The process-wide bound on waiting for the host's checks, where one is set.
///
/// What overrides every identity's `checks.wait_seconds`; unset, the rules file
/// decides.
pub fn checks_timeout_override() -> Result<Option<WaitSeconds>> {
    wait(CHECKS_TIMEOUT_ENV)
}

/// How long to wait between asking the host again.
pub fn checks_poll() -> Result<f64> {
    seconds(CHECKS_POLL_ENV, DEFAULT_CHECKS_POLL_SECONDS)
}

/// How long a draft waits for its required checks to start before it is lifted.
pub fn draft_grace() -> Result<f64> {
    seconds(DRAFT_GRACE_ENV, DEFAULT_DRAFT_GRACE_SECONDS)
}

/// How long a `head_activity` answer naming work in progress is reused:
/// [`DEFAULT_HEAD_ACTIVITY_REUSE_SECONDS`] at the default poll, and the same number of
/// polls at any other.
pub fn head_activity_reuse() -> Result<f64> {
    Ok(DEFAULT_HEAD_ACTIVITY_REUSE_SECONDS * checks_poll()? / DEFAULT_CHECKS_POLL_SECONDS)
}

fn seconds(name: &str, default: f64) -> Result<f64> {
    Ok(wait(name)?.map_or(default, WaitSeconds::get))
}

/// The wait `name` sets, where it sets one: parsed and validated into the same type a
/// rules file's `checks.wait_seconds` is, so neither can carry a wait no watch runs to.
fn wait(name: &str) -> Result<Option<WaitSeconds>> {
    let Some(raw) = std::env::var_os(name) else {
        return Ok(None);
    };
    let raw = raw.to_string_lossy().into_owned();
    let value: f64 = raw.trim().parse().map_err(|_| Error::Invalid {
        reason: format!("{name} must be a number of seconds, not {raw:?}"),
    })?;
    WaitSeconds::try_from(value)
        .map(Some)
        .map_err(|_| Error::Invalid {
            reason: format!("{name} must be {}, not {raw:?}", WaitSeconds::RANGE),
        })
}

/// The host this implementation speaks for.
pub const HOST: &str = "github.com";

/// The `owner/name` slug an identity key spells, when it is a GitHub one.
///
/// The host is checked rather than assumed: a GitLab origin has the same three
/// segments, and handing one to `gh` would address a repository that is not there
/// under credentials that do not apply to it.
pub fn slug(identity: &str) -> Option<String> {
    let mut parts = identity.split('/');
    let host = parts.next()?;
    let owner = parts.next()?;
    let name = parts.next()?;
    if parts.next().is_some() || host != HOST || owner.is_empty() || name.is_empty() {
        return None;
    }
    Some(format!("{owner}/{name}"))
}

/// How the reason an [`Unanswered`] request is refused with begins.
const UNANSWERED: &str = "the host did not answer: ";
/// How that reason's second line names whether it was a rate limit.
const LIMITED: &str = "limited=";
/// How that reason's second line names the moment the host named for asking again.
const RESUME: &str = "resume=";

/// The call `args` makes, named for a message without the repository it addresses:
/// the `gh` subcommand a GraphQL call is, or the REST method and path with the two
/// segments past `repos/` that name a repository spelled as GitHub's documentation
/// spells them. `gh api` sends a GET unless it is told a method, or handed fields,
/// which it sends as a POST.
pub(crate) fn what_was_asked(args: &[&str]) -> String {
    match args {
        ["api", "graphql", ..] => "GitHub's GraphQL API (gh api graphql)".to_owned(),
        ["api", path, rest @ ..] => {
            let path = path.split('?').next().unwrap_or_default();
            let mut segments = path.split('/').collect::<Vec<_>>();
            if segments.first() == Some(&"repos") && segments.len() >= 3 {
                segments.splice(1..3, ["{owner}", "{repo}"]);
            }
            let named = rest
                .windows(2)
                .find(|pair| matches!(pair[0], "--method" | "-X"))
                .map(|pair| pair[1].to_ascii_uppercase());
            let fields = rest.iter().any(|argument| {
                matches!(
                    *argument,
                    "-f" | "-F" | "--field" | "--raw-field" | "--input"
                )
            });
            let method = named.unwrap_or_else(|| if fields { "POST" } else { "GET" }.to_owned());
            format!("GitHub's REST API ({method} /{})", segments.join("/"))
        }
        [command, subcommand, ..] if !subcommand.starts_with('-') => {
            format!("GitHub's GraphQL API (gh {command} {subcommand})")
        }
        _ => "GitHub's API".to_owned(),
    }
}

/// The `5xx` status `gh` reports a request failing with on the host's side, in either
/// of the two ways it words one.
fn server_failure(written: &str) -> Option<u16> {
    ["HTTP ", "status code: "].iter().find_map(|marker| {
        written.match_indices(marker).find_map(|(at, _)| {
            let code = written.get(at + marker.len()..at + marker.len() + 3)?;
            let status: u16 = code.parse().ok()?;
            (500..600).contains(&status).then_some(status)
        })
    })
}

/// When `resource` — `core` or `graphql` — of this credential's allowance resets, as
/// GitHub's `rate_limit` endpoint says, which answers whatever is left of the
/// allowance itself. `None` where it cannot be read, where the allowance is not spent,
/// or where it names a moment already passed.
fn limit_reset(resource: &str) -> Option<time::OffsetDateTime> {
    let answer = attempt(&["api", "rate_limit"]).ok()?;
    if answer.code != Some(0) {
        return None;
    }
    let value: Value = serde_json::from_str(answer.stdout.trim()).ok()?;
    let allowance = value.get("resources")?.get(resource)?;
    // An allowance with requests left is not what refused the call — that is the
    // secondary limiter, which nothing reports — so its reset is not one to wait for.
    if allowance.get("remaining")?.as_i64()? != 0 {
        return None;
    }
    let reset =
        time::OffsetDateTime::from_unix_timestamp(allowance.get("reset")?.as_i64()?).ok()?;
    (reset > time::OffsetDateTime::now_utc()).then_some(reset)
}

/// A request the host did not answer — rate limited, failing on its own side, or never
/// reached — as opposed to one it answered with a refusal such as `404`.
///
/// The difference is what a caller may conclude. A refusal is the host's answer about
/// this credential; a request it did not answer says nothing about the repository, and
/// is retried rather than read as anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unanswered {
    /// What did not answer and why, with the limit and its reset where the host sent
    /// them, built from the response's status and headers alone — so it names no
    /// repository and may be printed.
    pub said: String,
    /// What `gh` wrote, which may name the repository it asked about.
    pub detail: String,
    /// The rate limit the host refused it for, or `None` where it failed or was never
    /// reached instead: only a refused request is one it is safe to send again whatever
    /// it would have changed, because the host did nothing with it.
    pub rate_limit: Option<RateLimit>,
}

/// A rate limit a request was refused for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimit {
    /// The moment, in seconds since the Unix epoch, the host named for asking again —
    /// its rate limit's reset, or `Retry-After` from when it answered — where it named
    /// one. Nothing is to be sent before it.
    pub resume: Option<time::OffsetDateTime>,
}

// llmlint: ignore-block[invalid_states_unrepresentable] the classification crosses the
// `RemoteHost::visibility -> Result<Visibility>` seam, whose signature and whose `Error`
// variants docs/contract.md fixes, so a typed carrier would be a public item the contract
// does not name. The one reader is `boundary::visibility`, which asks only of a
// `visibility()` error, and the parse is strict; a reason that merely began with this
// sentence would hold the write as unavailable, which is the direction that never lets a
// write through unchecked.
impl Unanswered {
    /// The error a [`RemoteHost`](crate::host::RemoteHost) method answers with, which
    /// [`Unanswered::of`] reads back.
    pub fn into_error(self) -> Error {
        Error::Invalid {
            reason: format!(
                "{UNANSWERED}{}\n{LIMITED}{} {RESUME}{}\n{}",
                self.said.replace('\n', " "),
                u8::from(self.rate_limit.is_some()),
                self.rate_limit
                    .and_then(|limit| limit.resume)
                    .map_or_else(|| "-".to_owned(), |at| at.unix_timestamp().to_string()),
                self.detail
            ),
        }
    }

    /// The request `error` reports the host did not answer, when it is one: an
    /// [`Error::Invalid`] spelled exactly as [`Unanswered::into_error`] spells one.
    pub fn of(error: &Error) -> Option<Unanswered> {
        let Error::Invalid { reason } = error else {
            return None;
        };
        let (said, rest) = reason.strip_prefix(UNANSWERED)?.split_once('\n')?;
        let (meta, detail) = rest.split_once('\n')?;
        let (limited, resume) = meta.split_once(' ')?;
        let limited = match limited.strip_prefix(LIMITED)? {
            "0" => false,
            "1" => true,
            _ => return None,
        };
        let resume = match resume.strip_prefix(RESUME)? {
            "-" => None,
            at => Some(time::OffsetDateTime::from_unix_timestamp(at.parse().ok()?).ok()?),
        };
        if said.is_empty() || (!limited && resume.is_some()) {
            return None;
        }
        Some(Unanswered {
            said: said.to_owned(),
            detail: detail.to_owned(),
            rate_limit: limited.then_some(RateLimit { resume }),
        })
    }

    /// How the host's not answering `args` reads in what `gh` wrote, where it was
    /// not asked for the response's status and headers: a rate limit (GitHub's own
    /// words for one, in a REST message or a GraphQL error), a `5xx`, or no
    /// connection at all. A rate limit's reset is then asked of GitHub's
    /// `rate_limit` endpoint, which no limit applies to — for the GraphQL allowance
    /// where the refusal came from a GraphQL call, and the REST one otherwise — and is
    /// left unnamed where that cannot be read. Every other failure is an answer.
    fn said_by_gh(args: &[&str], answer: &Answer) -> Option<Unanswered> {
        let written = format!("{}\n{}", answer.stderr, answer.stdout);
        let lowered = written.to_lowercase();
        let call = what_was_asked(args);
        let graphql = !matches!(args.first(), Some(&"api")) || lowered.contains("graphql");
        if lowered.contains("rate limit") || lowered.contains("(http 429)") {
            let secondary = lowered.contains("secondary rate limit");
            // A secondary limit is not the allowance `rate_limit` reports, so its reset
            // is not one to wait for, and it is not asked.
            let resume = if secondary {
                None
            } else {
                limit_reset(if graphql { "graphql" } else { "core" })
            };
            let which = if secondary {
                "a secondary rate limit"
            } else {
                "its rate limit"
            };
            let mut said = format!("{call} is refused for {which}");
            if let Some(at) = resume {
                said.push_str(&format!(", resets at {}", crate::ids::stamp(at)));
            }
            return Some(Unanswered {
                said,
                detail: String::new(),
                rate_limit: Some(RateLimit { resume }),
            });
        }
        if let Some(status) = server_failure(&written) {
            return Some(Unanswered {
                said: format!("{call} failed on the host's side: HTTP {status}"),
                detail: String::new(),
                rate_limit: None,
            });
        }
        if lowered.contains("error connecting to") {
            return Some(Unanswered {
                said: format!("{call} gave no HTTP response"),
                detail: String::new(),
                rate_limit: None,
            });
        }
        None
    }

    /// Whether the `gh api --include` call that wrote `answer` is one the host did
    /// not answer, and how to say so: `api` names the endpoint without the repository.
    ///
    /// Rate limited is any `429`, and a `403` the host marks as one — no requests
    /// remaining, a `Retry-After`, or its message saying so; failing is any `5xx`;
    /// never reached is a call `gh` printed no status line for. Every other status is
    /// an answer.
    pub fn read(api: &str, answer: &Answer) -> Option<Unanswered> {
        if answer.code == Some(0) {
            return None;
        }
        let response = Response::read(&answer.stdout);
        let detail = answer.detail();
        let said = match response.status {
            None => format!("{api} gave no HTTP response"),
            Some(status) if status >= 500 => {
                format!("{api} failed on the host's side: HTTP {status}")
            }
            Some(status @ (403 | 429)) => {
                let message = format!("{detail} {}", response.body).to_lowercase();
                let remaining = response.count("x-ratelimit-remaining");
                let retry = response.count("retry-after");
                if status == 403
                    && remaining != Some(0)
                    && retry.is_none()
                    && !message.contains("rate limit")
                {
                    return None;
                }
                let which = if message.contains("secondary rate limit") {
                    "a secondary rate limit"
                } else {
                    "its rate limit"
                };
                let mut said = format!("{api} is refused for {which}: HTTP {status}");
                if let Some(limit) = response.count("x-ratelimit-limit") {
                    said.push_str(&format!(", limit {limit}"));
                    if let Some(resource) = response.word("x-ratelimit-resource") {
                        said.push_str(&format!(" ({resource})"));
                    }
                }
                if let Some(remaining) = remaining {
                    said.push_str(&format!(", {remaining} remaining"));
                }
                if let Some(reset) = response.moment("x-ratelimit-reset") {
                    said.push_str(&format!(", resets at {}", crate::ids::stamp(reset)));
                }
                if let Some(retry) = retry {
                    said.push_str(&format!(", retry after {retry}s"));
                }
                let reset = response.moment("x-ratelimit-reset");
                // A `Retry-After` too large to name a moment names none.
                let after = retry.and_then(|retry| {
                    i64::try_from(retry).ok().and_then(|retry| {
                        time::OffsetDateTime::now_utc().checked_add(time::Duration::seconds(retry))
                    })
                });
                return Some(Unanswered {
                    said,
                    detail,
                    // The later of the two where the host named both: before either,
                    // the request is refused again.
                    rate_limit: Some(RateLimit {
                        resume: reset.max(after),
                    }),
                });
            }
            Some(_) => return None,
        };
        Some(Unanswered {
            said,
            detail,
            rate_limit: None,
        })
    }
}
// llmlint: ignore-end[invalid_states_unrepresentable]

/// The status GitHub answers a conditional request with when nothing changed since
/// the answer whose `ETag` it carried. `gh` exits non-zero on it, as on every status
/// above 299, and prints its status line and headers with `--include`.
pub(crate) const NOT_MODIFIED: u16 = 304;

/// The longest `ETag` this build will send back. GitHub's are a quoted digest, well
/// under this; anything longer is not one of them.
const ETAG_LIMIT: usize = 200;

/// Whether `value` can go back to the host as an `If-None-Match` header on `gh`'s
/// argument vector: printable ASCII with no control character, and short.
pub(crate) fn sendable_etag(value: &str) -> bool {
    (1..=ETAG_LIMIT).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_graphic() || byte == b' ')
}

/// What one `gh api --include` wrote to standard output: the response's status line
/// and headers, then its body.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Response {
    /// The status, where a status line came first.
    pub status: Option<u16>,
    /// Every header, as sent.
    headers: Vec<(String, String)>,
    /// The body: everything after the headers, or the whole output with no status line.
    pub body: String,
}

impl Response {
    /// Read `stdout`, which carries no status line or headers where `gh` sent no
    /// request — and is then all body.
    pub fn read(stdout: &str) -> Response {
        let Some(rest) = stdout.strip_prefix("HTTP/") else {
            return Response {
                body: stdout.to_owned(),
                ..Response::default()
            };
        };
        let mut lines = rest.split_inclusive('\n');
        let status = lines
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|code| code.parse().ok());
        let mut headers = Vec::new();
        let mut consumed = 0;
        for line in lines.by_ref() {
            consumed += line.len();
            let line = line.trim_end_matches(['\r', '\n']);
            if line.is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                headers.push((name.trim().to_owned(), value.trim().to_owned()));
            }
        }
        let start = rest.find('\n').map_or(rest.len(), |end| end + 1) + consumed;
        Response {
            status,
            headers,
            body: rest.get(start..).unwrap_or_default().to_owned(),
        }
    }

    /// The value of header `name`, compared without case.
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header, _)| header.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// The response's `ETag`, where it sent one this build can send back as it came.
    ///
    /// The value goes back to the host as a request header on `gh`'s argument vector,
    /// so it is held to what an `ETag` is — printable ASCII with no control character,
    /// and short — and one that is not is no `ETag`: that answer is simply read in full
    /// next time.
    pub(crate) fn etag(&self) -> Option<&str> {
        self.header("ETag").filter(|value| sendable_etag(value))
    }

    /// The response's `Link` header, which names the pages around this one.
    pub(crate) fn link(&self) -> Option<&str> {
        self.header("Link")
    }

    /// Header `name` as a count — a limit, a remainder, seconds, or an epoch — or
    /// nothing where it is absent or not one.
    fn count(&self, name: &str) -> Option<u64> {
        self.header(name)?.parse().ok()
    }

    /// Header `name` as a moment, sent as seconds since the Unix epoch, or nothing
    /// where it is absent or no moment this build can name.
    fn moment(&self, name: &str) -> Option<time::OffsetDateTime> {
        let epoch: i64 = self.header(name)?.parse().ok()?;
        time::OffsetDateTime::from_unix_timestamp(epoch).ok()
    }

    /// Header `name` as one short word of lower-case letters, digits and `_` — the
    /// shape GitHub names a rate limit's resource in — or nothing where it is not one.
    fn word(&self, name: &str) -> Option<&str> {
        self.header(name).filter(|value| {
            (1..=40).contains(&value.len())
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        })
    }
}
