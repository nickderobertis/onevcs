//! Shared helpers for the end-to-end journeys.

use std::path::{Path, PathBuf};

use assert_cmd::cargo::CommandCargoExt;

/// The compiled `onevcs` binary, spawned the way a user runs it — over a state
/// root that belongs to this test binary and to nothing else.
///
/// The state root is **not** an argument, and it is not left to each journey to
/// remember: any verb that resolves a repository reads the registry, migrates what
/// it finds, and writes it back, so a journey that inherited the operator's
/// `ONEVCS_HOME` would be a test mutating the host it runs on. This suite did
/// exactly that until a build wrote a registry version the running `onevcs` could
/// not read into `~/.onevcs`, and every `onevcs` command on that host refused until
/// it was restored by hand. A journey that wants a *particular* root still sets one
/// with `.env`, which overrides this.
pub fn onevcs() -> assert_cmd::Command {
    let mut command = std::process::Command::cargo_bin("onevcs")
        .expect("the `onevcs` binary must be built before the e2e suite runs");
    command.env(ONEVCS_HOME, scratch_home());
    assert_cmd::Command::from_std(command)
}

/// The variable that relocates the whole state root, spelled as this crate spells
/// it.
const ONEVCS_HOME: &str = "ONEVCS_HOME";

/// One scratch state root per test binary, kept for its whole life.
///
/// Kept rather than per-call because the directory has to outlive the process that
/// is pointed at it, and shared because nothing that reaches it is asserting on
/// what is in it — a journey that asserts on state builds a `World` of its own.
fn scratch_home() -> PathBuf {
    static HOME: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    HOME.get_or_init(|| tempfile::tempdir().expect("a scratch state root"))
        .path()
        .to_path_buf()
}

/// The directory the compiled binary lives in, for putting it on a `PATH`.
#[cfg(unix)]
pub fn binary_dir() -> PathBuf {
    let binary = assert_cmd::cargo::cargo_bin("onevcs");
    binary
        .parent()
        .expect("a built binary has a parent directory")
        .to_path_buf()
}

/// The workspace root, so a journey can reach the scripts a release also runs.
///
/// Plain, never verbatim: Windows' `canonicalize` answers `\\?\D:\...`, which
/// Node's module resolver cannot walk (`EISDIR: lstat 'D:'`). `packaging.rs` is
/// the coverage — it runs `node` from here on every platform.
pub fn workspace_root() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the crate lives inside the workspace");
    plain_path(root)
}

#[cfg(windows)]
pub fn plain_path(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|p| p.strip_prefix(r"\\?\")) {
        Some(plain) => PathBuf::from(plain),
        None => path,
    }
}

#[cfg(not(windows))]
pub fn plain_path(path: PathBuf) -> PathBuf {
    path
}

/// The approved contract, which is what a user was promised.
fn contract() -> String {
    std::fs::read_to_string(workspace_root().join("docs/contract.md"))
        .expect("the contract must be readable")
}

/// What the contract left to inference, which is where a verb that closes a gap in
/// it is written down until the contract owner amends the approved text.
fn inferred_surface() -> String {
    std::fs::read_to_string(workspace_root().join("docs/inferred-surface.md"))
        .expect("the inferred-surface record must be readable")
}

/// The default provenance trailer prefix the contract documents.
///
/// The value every existing checkout inherits when nothing is configured is the
/// one promise this hook makes to them, so it is read from the contract rather
/// than repeated here: changing it in the code alone fails the journey that asserts
/// what `onevcs rules check` reports.
#[cfg(unix)]
pub fn documented_default_prefix() -> String {
    let contract = contract();
    let line = contract
        .lines()
        .find(|line| line.starts_with("The prefix is the rules file's"))
        .expect("the contract documents the trailer prefix and its default");
    line.split('`')
        .nth(3)
        .expect("the documented default is written in backticks")
        .to_owned()
}

/// One provenance trailer the contract documents as `<prefix>NAME…`, spelled under
/// `prefix`.
///
/// Same reason as [`commands`]: the amendment tells a user exactly which keys
/// `onevcs` writes and reads, and a journey that took them from the code under test
/// would agree with it however wrong both were.
#[cfg(unix)]
pub fn documented_trailer(name: &str, prefix: &str) -> String {
    const OPENS: &str = "`<prefix>";
    let contract = contract();
    let mut rest = contract.as_str();
    let mut found: Vec<&str> = Vec::new();
    while let Some(at) = rest.find(OPENS) {
        rest = &rest[at + 1..];
        let end = rest.find('`').expect("a backtick span must be closed");
        let span = &rest[..end];
        if span.contains(name) && !found.contains(&span) {
            found.push(span);
        }
        rest = &rest[end + 1..];
    }
    assert_eq!(
        found.len(),
        1,
        "the contract must document exactly one {name} trailer; found {found:?}"
    );
    found[0].replace("<prefix>", prefix)
}

/// The schema version `onevcs status --json` is documented to write.
///
/// Read out of the record rather than repeated here, for the reason
/// [`documented_default_prefix`] is: the version is a promise to whoever consumes
/// that object, and a suite that took it from the code under test would agree with
/// it however wrong both were.
#[cfg(unix)]
pub fn documented_report_version() -> u32 {
    const OPENS: &str = "The report's schema version is ";
    let record = inferred_surface();
    let line = record
        .lines()
        .find(|line| line.starts_with(OPENS))
        .expect("the record documents the report's schema version");
    line[OPENS.len()..]
        .split('`')
        .nth(1)
        .expect("the version is written in backticks")
        .parse()
        .expect("the documented version is a number")
}

/// The longest an actor may be, read out of the amendment that promises it.
///
/// The number is stated in prose an operator reads and decided by a constant this
/// crate keeps private, which makes the document a second statement of it. Reading
/// it here is what stops the two from moving apart: the journey beside this drives
/// a name of exactly this length and one character past it.
#[cfg(unix)]
pub fn documented_actor_limit() -> usize {
    const OPENS: &str = "one line, not blank, at most ";
    let contract = contract();
    let at = contract
        .find(OPENS)
        .expect("the amendment states the length an actor is held to");
    contract[at + OPENS.len()..]
        .split_whitespace()
        .next()
        .and_then(|number| number.parse().ok())
        .expect("the documented length is a number")
}

/// The JSON report `onevcs sweep --format json` is documented to write, read out of
/// the amendment that spells it.
///
/// The field names are the contract a consumer host reads the report by, and they
/// are decided by a `Serialize` impl this crate keeps private — so the document is a
/// second statement of them, and reading it here is what stops the two from moving
/// apart: the journey beside this drives a real sweep and holds every field the
/// binary writes to the shape the amendment spells.
#[cfg(unix)]
pub fn documented_sweep_report() -> serde_json::Value {
    const MARKER: &str = "\"verb\": \"onevcs sweep\"";
    let contract = contract();
    let mut fixtures = Vec::new();
    for block in contract.split("\n```json\n").skip(1) {
        let (body, _) = block
            .split_once("\n```")
            .expect("a json fence in the contract is closed");
        if body.contains(MARKER) {
            fixtures.push(body);
        }
    }
    assert_eq!(
        fixtures.len(),
        1,
        "exactly one json block in the contract spells the sweep report"
    );
    serde_json::from_str(fixtures[0]).expect("the documented sweep report is JSON")
}

/// An object of the contract's usage-report amendment: the one block fenced `json
/// usage-<name>`, which is `report`, what `--json` prints, or a file the report stores.
#[cfg(unix)]
pub fn documented_usage(name: &str) -> serde_json::Value {
    let contract = contract();
    let body = contract
        .split_once(&format!("\n```json usage-{name}\n"))
        .and_then(|(_, block)| block.split_once("\n```"))
        .unwrap_or_else(|| panic!("the contract spells usage-{name} in a block of its own"))
        .0;
    serde_json::from_str(body).expect("the documented object is JSON")
}

/// How the contract names a job's usage artifact, its placeholders as written.
#[cfg(unix)]
pub fn documented_usage_artifact_name() -> String {
    let contract = contract();
    let (_, name) = contract
        .split_once("`github-usage-<first>")
        .expect("the contract names the artifact");
    let (name, _) = name.split_once('`').expect("the name is closed");
    format!("github-usage-<first>{name}")
}

/// The landing event the contract's closures amendment spells: the one json block in
/// the contract that carries `"closes"`, as `{kind, payload}`.
///
/// The amendment is what a consumer relaying landings builds against, so the journey
/// beside this holds the payload the binary writes to it — every field it names, and
/// the issues it says that publication closes.
#[cfg(unix)]
pub fn documented_closing_landing() -> serde_json::Value {
    const MARKER: &str = "\"closes\": [";
    let contract = contract();
    let fixtures: Vec<&str> = contract
        .split("\n```json\n")
        .skip(1)
        .map(|block| {
            block
                .split_once("\n```")
                .expect("a json fence in the contract is closed")
                .0
        })
        .filter(|body| body.contains(MARKER))
        .collect();
    assert_eq!(
        fixtures.len(),
        1,
        "exactly one json block in the contract spells a landing's closes"
    );
    serde_json::from_str(fixtures[0]).expect("the documented landing is JSON")
}

/// The stopwatch the host-scale wall-clock bounds of this suite time under, held
/// exclusively until the guard is dropped.
///
/// A file lock rather than a mutex, because nextest runs each journey in a process of
/// its own. The host-shaped fixtures hold the same lock shared through
/// [`fixture_work`] for as long as they build and drive their estates, so a timed
/// command runs with none of them beside it. Without that, CI's three-core macOS
/// runner put `recoverable`'s host-wide read at 15.2s against its 15s bound while the
/// verdict journeys' host-shaped sweeps ran next to it.
///
/// A journey holding [`fixture_work`] drops it first: `flock` answers a second open
/// of the lock in one process as a stranger, so taking both would wait on itself.
#[cfg(unix)]
pub fn stopwatch() -> std::fs::File {
    use fs4::fs_std::FileExt;
    let file = timing_lock();
    FileExt::lock_exclusive(&file).expect("the stopwatch is taken");
    file
}

/// Host-scale fixture work, which no timed command may run beside: the lock
/// [`stopwatch`] takes, held shared until the guard is dropped.
#[cfg(unix)]
pub fn fixture_work() -> std::fs::File {
    use fs4::fs_std::FileExt;
    let file = timing_lock();
    FileExt::lock_shared(&file).expect("the fixture's share of the stopwatch is taken");
    file
}

#[cfg(unix)]
fn timing_lock() -> std::fs::File {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("e2e-stopwatch.lock");
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .unwrap_or_else(|failure| panic!("the stopwatch at {} opens: {failure}", path.display()))
}

/// A verdict record, as the verdict amendment spells one.
///
/// The record is private to this crate and no consumer reads it, but the amendment names
/// every input its key covers, and a key that dropped one would reuse a verdict a changed
/// input should have re-derived. So the journey beside this holds every record a real pass
/// writes to the shape spelled there.
#[cfg(unix)]
pub fn documented_verdict_record() -> serde_json::Value {
    const MARKER: &str = "\"landed_trailer\":";
    let contract = contract();
    let fixtures: Vec<&str> = contract
        .split("\n```json\n")
        .skip(1)
        .map(|block| {
            block
                .split_once("\n```")
                .expect("a json fence in the contract is closed")
                .0
        })
        .filter(|body| body.contains(MARKER))
        .collect();
    assert_eq!(
        fixtures.len(),
        1,
        "exactly one json block in the contract spells a verdict record"
    );
    serde_json::from_str(fixtures[0]).expect("the documented verdict record is JSON")
}

/// The variables a probe is given, read out of the record that documents them.
///
/// Same reason: the list is stated for an operator wondering what their probe can
/// see, and decided by a private constant. The journey beside this runs a real probe
/// and compares what it was handed against exactly this.
#[cfg(unix)]
pub fn documented_probe_environment() -> Vec<String> {
    const OPENS: &str = "| a probe's environment |";
    let record = inferred_surface();
    let row = record
        .lines()
        .find(|line| line.starts_with(OPENS))
        .expect("the record documents what a probe is given");
    let cell = row[OPENS.len()..]
        .split('|')
        .next()
        .expect("the row has a shape column");
    let mut names: Vec<String> = cell
        .split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect();
    names.sort_unstable();
    assert!(
        !names.is_empty(),
        "the record names the variables in backticks"
    );
    names
}

/// Every command a user is promised, read out of `docs/contract.md`'s usage block.
///
/// Deliberately not read from the parser: these journeys assert what the *user*
/// was told the CLI does, and a list taken from the thing under test would agree
/// with it however wrong both were. `tests/contract.rs` is what holds the parser
/// to this same block.
pub fn commands() -> Vec<String> {
    // Both documents, and every usage block in them: the approved text is never
    // edited, so a verb that closes a gap in it is written down in
    // `docs/inferred-surface.md` — and a reader of the contract alone would stop
    // asserting the newest promise the moment it was made.
    let usage = format!("{}\n{}", contract(), inferred_surface());
    let blocks: Vec<&str> = usage
        .split("\n```\n")
        .filter(|block| {
            block
                .lines()
                .next()
                .is_some_and(|l| l.starts_with("onevcs "))
        })
        .collect();
    assert!(
        !blocks.is_empty(),
        "the contract spells the command surface in a bare code block"
    );

    let mut names: Vec<String> = blocks
        .iter()
        .flat_map(|block| block.lines())
        .flat_map(|line| line.split('|'))
        .filter_map(|alternative| {
            let segment = alternative.trim();
            let segment = segment.strip_prefix("onevcs ").unwrap_or(segment);
            segment.split_whitespace().next()
        })
        // A command name, never an option: `[--body TEXT | --body-file PATH]` puts an
        // option first in an alternative, and it names no command.
        .filter(|name| {
            !name.starts_with('-') && name.chars().all(|c| c.is_ascii_lowercase() || c == '-')
        })
        .map(str::to_owned)
        .collect();
    names.sort_unstable();
    names.dedup();
    assert!(!names.is_empty(), "no commands parsed out of the contract");
    names
}

/// Wait for a condition something running beside a journey has to reach, or fail saying so.
pub fn until(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !condition() {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out after 60s waiting until {what}"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// How long a concurrent journey may run before it is failed rather than waited on.
///
/// Every one finishes in seconds; this is a bound on a defect, not on a slow host.
pub const CONCURRENT_JOURNEY_BOUND: std::time::Duration = std::time::Duration::from_secs(300);

/// Fail the running journey, by aborting its process, if it is still running when
/// `bound` elapses; dropped when the journey ends.
///
/// A journey that runs threads beside each other can wait on one that will never end
/// — a scope joins every thread it spawned, however the others ended — and nextest
/// waits on a hung test for ever. An abort is reported as a failure naming the test,
/// which is what a hang has to become.
pub fn watchdog(journey: &'static str, bound: std::time::Duration) -> Watchdog {
    let (done, finished) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        if let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = finished.recv_timeout(bound) {
            eprintln!("{journey} was still running after {bound:?}, so it is failed rather than left hanging");
            std::process::abort();
        }
    });
    Watchdog { _done: done }
}

/// A running [`watchdog`]; dropping it stands the watchdog down.
pub struct Watchdog {
    _done: std::sync::mpsc::Sender<()>,
}
