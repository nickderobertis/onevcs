//! What the recovery cache holds after a busy stretch, and what a close costs over a full
//! one, measured on the release binary this tier builds.
//!
//! **The busy stretch.** One repository with six unfinished branches, each differing from
//! its base in 20,000 paths, so a listing of what one changed is git's to make and the
//! cache's to keep. The base moves twenty times, each move touching one path of every
//! branch, and one whole-host read follows each move.
//!
//! **The backlog.** A cache of 100,000 entries last written twenty days ago, most of them in
//! an older format, and sessions closed one after another until the cleanup has nothing
//! left to examine; then the same close over an empty cache.
//!
//! The journey asserts behaviour and never a figure. The record is written beside
//! `recoverable.json` under `target/budget-records`, stamped with the same invocation,
//! binary and source identity; `crates/onevcs/scripts/recovery-cache-size-budget.mjs` and
//! `session-close-backlog-time-budget.mjs` are its only readers.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt::Write as _;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use onevcs::Lifecycle;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::decisions_support::{run, Host};
use super::scoped::Watch;
use super::telemetry::{self, Build};
use super::{binary, digest, exclusive, load1, milliseconds};

const BRANCHES: usize = 6;
const PATHS: usize = 20_000;
/// Directories each branch's paths are spread over, beside the ones above them.
const DIRECTORIES: usize = 625;
const MOVES: usize = 20;

const OLDER_FORMAT: usize = 80_000;
const CURRENT_FORMAT: usize = 20_000;
const ENTRY_BYTES: usize = 20_000;
const AGE_DAYS: u64 = 20;
/// Enough sessions to drain the backlog at the contract's limit, with room.
const SESSIONS: usize = 10;

const KEPT: [&str; 3] = ["git", "stores", "uses"];

/// One directory of the cache, or all of it.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Held {
    pub files: u64,
    pub bytes: u64,
    /// The disk space of its files and directories, in the blocks allocated to them.
    pub allocated_bytes: u64,
}

/// The cache after the last read of the busy stretch, and what went through it.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Stretch {
    pub branches: usize,
    pub paths: usize,
    pub directories: usize,
    pub moves: usize,
    pub everything: Held,
    pub git: Held,
    pub stores: Held,
    pub uses: Held,
    /// Entries of `git/` that appeared and went between one read's end and the next's.
    pub written: u64,
    pub removed: u64,
    /// Entries left that no uses record names.
    pub unnamed: u64,
    /// The stored bytes the last read opened.
    pub last_read_opened_bytes: u64,
    pub reads_ms: Vec<u64>,
}

/// One `session close`, from spawn to exit.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Close {
    pub wall_ms: u64,
    /// The files its pass opened or deleted, and those it deleted.
    pub examined: u64,
    pub removed: u64,
    pub pass_ms: u64,
    pub more: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Backlog {
    pub older_format: usize,
    pub current_format: usize,
    pub entry_bytes: usize,
    pub age_days: u64,
    /// The closes that drained the cache, in order.
    pub closes: Vec<Close>,
    /// The same close over a cache holding nothing.
    pub empty: Close,
}

/// The record the two budgets' readers read, and nothing else writes.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    pub version: u32,
    pub build: Build,
    pub stretch: Stretch,
    pub backlog: Backlog,
    pub load1: f64,
}

pub(super) fn schema() -> Value {
    let mut schema = serde_json::to_value(schemars::schema_for!(Record)).expect("wire schema");
    schema["x-workload"] = json!({
        "stretch": {
            "branches": BRANCHES, "paths": PATHS, "directories": DIRECTORIES, "moves": MOVES,
        },
        "backlog": {
            "older_format": OLDER_FORMAT, "current_format": CURRENT_FORMAT,
            "entry_bytes": ENTRY_BYTES, "age_days": AGE_DAYS,
        },
    });
    schema
}

#[test]
fn recovery_cleanup_telemetry_schema_matches_the_producer() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/recovery-cleanup-budget.schema.json");
    let checked: Value =
        serde_json::from_slice(&std::fs::read(path).expect("checked schema")).expect("schema JSON");
    assert_eq!(
        schema(),
        checked,
        "the producer and the read-only readers share one schema; regenerate \
         crates/onevcs/scripts/recovery-cleanup-budget.schema.json from this type"
    );
}

/// The release binary over one scratch host, with the `PATH` a person runs it with: the
/// fixture's counting `git` would add a shell to every start it times.
struct Onevcs<'h> {
    host: &'h Host,
    path: OsString,
}

impl Onevcs<'_> {
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(binary());
        command
            .env_clear()
            .env("PATH", &self.path)
            .env("HOME", &self.host.root)
            .env("ONEVCS_HOME", &self.host.home)
            .env("ONEVCS_CLEANUP_DIAGNOSTICS", self.diagnostics())
            .current_dir(&self.host.root)
            .args(args)
            .stdin(Stdio::null());
        command
    }

    fn run(&self, args: &[&str]) -> Vec<u8> {
        let output = self
            .command(args)
            .output()
            .expect("the release binary runs");
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }

    fn rows(&self, reading: &mut Command) -> Vec<Value> {
        let output = reading.output().expect("the release binary runs");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).expect("rows")
    }

    fn cache(&self) -> PathBuf {
        self.host.home.join("cache/recoverable/v1")
    }

    fn diagnostics(&self) -> PathBuf {
        self.host.root.join("cleanup.ndjson")
    }

    /// Close one session and read what its pass said of itself.
    fn close(&self, token: &str) -> Close {
        let _ = std::fs::remove_file(self.diagnostics());
        let started = Instant::now();
        self.run(&["session", "close", token]);
        let wall_ms = milliseconds(started);
        let line = std::fs::read_to_string(self.diagnostics()).expect("the close made a pass");
        let pass: Value = serde_json::from_str(&line).expect("one pass, one line");
        let count = |field: &str| pass[field].as_u64().expect("a count");
        Close {
            wall_ms,
            examined: count("examined"),
            removed: count("removed"),
            pass_ms: count("took_ms"),
            more: pass["more"].as_bool().expect("a flag"),
        }
    }
}

/// A branch's `at`-th path: 64 bytes, in one of its [`DIRECTORIES`].
fn path_of(branch: usize, at: usize) -> String {
    let directory = at % DIRECTORIES;
    format!(
        "work-{branch}/area-{:02}/section-{:02}/component-{at:06}-implementation.source",
        directory / 25,
        directory % 25,
    )
}

/// Six unfinished branches off one base, imported in one stream.
fn busy_repository(host: &Host) {
    let base = run(&host.repo, &["rev-parse", "main"]);
    let mut stream = String::new();
    for branch in 0..BRANCHES {
        let content = format!("the work of branch {branch}\n");
        let message = format!("feat: work {branch}");
        write!(
            stream,
            "commit refs/heads/work/{branch}\n\
             committer Fixture <fixture@example.invalid> {} +0000\n\
             data {}\n{message}\nfrom {base}\n",
            1_700_000_000 + branch,
            message.len(),
        )
        .expect("a string");
        for at in 0..PATHS {
            let path = path_of(branch, at);
            assert_eq!(path.len(), 64, "{path}");
            write!(
                stream,
                "M 100644 inline {path}\ndata {}\n{content}\n",
                content.len()
            )
            .expect("a string");
        }
    }
    let input = host.root.join("branches.fast-import");
    std::fs::write(&input, stream).expect("the import stream");
    let imported = Command::new("git")
        .args(["fast-import", "--quiet"])
        .current_dir(&host.repo)
        .stdin(std::fs::File::open(&input).expect("the import stream"))
        .status()
        .expect("git fast-import runs");
    assert!(imported.success());
    std::fs::remove_file(&input).expect("the import stream goes");
    for branch in 0..BRANCHES {
        host.session(&format!("work/{branch}"), Lifecycle::Closed);
    }
}

/// Every file of one directory of the cache, by name.
fn files(directory: &Path) -> BTreeMap<String, std::fs::Metadata> {
    std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .map(|entry| {
            let entry = entry.expect("an entry");
            let name = entry.file_name().to_string_lossy().into_owned();
            (name, entry.metadata().expect("its metadata"))
        })
        .collect()
}

fn held(directory: &Path) -> Held {
    let mut held = Held {
        allocated_bytes: directory.metadata().map_or(0, |at| at.blocks() * 512),
        ..Held::default()
    };
    for (name, metadata) in files(directory) {
        if metadata.is_dir() {
            let below = self::held(&directory.join(name));
            held.files += below.files;
            held.bytes += below.bytes;
            held.allocated_bytes += below.allocated_bytes;
        } else {
            held.files += 1;
            held.bytes += metadata.len();
            held.allocated_bytes += metadata.blocks() * 512;
        }
    }
    held
}

fn stretch(path: &OsString) -> Stretch {
    let host = Host::new();
    busy_repository(&host);
    let onevcs = Onevcs {
        host: &host,
        path: path.clone(),
    };
    let cache = onevcs.cache();
    let read = ["recoverable", "--all", "--json"];
    let names = || -> BTreeSet<String> { files(&cache.join("git")).into_keys().collect() };

    let mut before = names();
    let (mut written, mut removed) = (0, 0);
    let mut reads_ms = Vec::new();
    let mut last_read_opened_bytes = 0;
    let mut rows = Vec::new();
    for at in 0..MOVES {
        for branch in 0..BRANCHES {
            let path = host.repo.join(path_of(branch, at));
            std::fs::create_dir_all(path.parent().expect("a directory")).expect("a directory");
            std::fs::write(&path, format!("the base's, at move {at}\n")).expect("a base file");
        }
        super::decisions_support::base_commit(&host, &format!("chore: move {at}"), "moved.txt");

        let watched = KEPT.map(|kept| cache.join(kept));
        let last = (at + 1 == MOVES).then(|| {
            let sizes = watched.each_ref().map(|directory| files(directory));
            (Watch::on(&watched), sizes)
        });
        let started = Instant::now();
        rows = onevcs.rows(&mut onevcs.command(&read));
        reads_ms.push(milliseconds(started));
        if let Some((watch, sizes)) = last {
            let opened: BTreeSet<(usize, String)> = watch.opened().into_iter().collect();
            last_read_opened_bytes = opened
                .iter()
                .filter_map(|(directory, name)| sizes[*directory].get(name))
                .map(std::fs::Metadata::len)
                .sum();
        }
        let after = names();
        written += after.difference(&before).count() as u64;
        removed += before.difference(&after).count() as u64;
        before = after;
    }

    assert_eq!(rows.len(), BRANCHES, "every branch is still unfinished");
    let uncached = onevcs.rows(onevcs.command(&read).env("GIT_NAMESPACE", ""));
    assert_eq!(rows, uncached, "the last read answers what git alone does");
    let mut named = BTreeSet::new();
    for name in files(&cache.join("uses")).keys() {
        let record = std::fs::read(cache.join("uses").join(name)).expect("a uses record");
        let record: Value = serde_json::from_slice(&record).expect("a JSON record");
        for entry in record["entries"].as_array().expect("its entries") {
            named.insert(entry.as_str().expect("a file name").to_owned());
        }
    }
    let [git, stores, uses] = KEPT.map(|kept| held(&cache.join(kept)));
    assert!(git.files > 0, "the workload's listings are stored");
    Stretch {
        branches: BRANCHES,
        paths: PATHS,
        directories: DIRECTORIES,
        moves: MOVES,
        everything: held(&cache),
        git,
        stores,
        uses,
        written,
        removed,
        unnamed: before.difference(&named).count() as u64,
        last_read_opened_bytes,
        reads_ms,
    }
}

/// The format the build under test writes, read where it is stated.
fn current_format() -> u32 {
    let stated = include_str!("../../src/recovery_cache.rs")
        .lines()
        .find_map(|line| {
            line.strip_prefix("const VERSION: u32 = ")?
                .strip_suffix(';')
        });
    stated
        .and_then(|version| version.parse().ok())
        .expect("the cache states its format")
}

/// Fill a cache with a backlog: entries of two formats, all last written long ago.
fn fill(directory: &Path) {
    std::fs::create_dir_all(directory).expect("the cache");
    let written = SystemTime::now() - Duration::from_secs(AGE_DAYS * 24 * 60 * 60);
    let current = current_format();
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| loop {
                let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if at >= OLDER_FORMAT + CURRENT_FORMAT {
                    break;
                }
                let version = if at < OLDER_FORMAT {
                    current - 1
                } else {
                    current
                };
                let key = digest(at.to_string().as_bytes());
                let opening = format!("{{\"version\":{version},\"key\":\"{key}\",\"answer\":\"");
                let fill = ENTRY_BYTES - opening.len() - 2;
                let entry = format!("{opening}{}\"}}", "x".repeat(fill));
                let path = directory.join(format!("{key}.json"));
                std::fs::write(&path, entry).expect("an entry");
                std::fs::File::open(&path)
                    .and_then(|file| file.set_modified(written))
                    .expect("its age");
            });
        }
    });
    // At rest, as files written weeks ago are: a close timed while the kernel is still
    // writing the fixture out would be timing that.
    let filled = std::fs::File::open(directory).expect("the cache opens");
    // SAFETY: a plain syscall on a descriptor this function holds open.
    let synced = unsafe { libc::syncfs(filled.as_raw_fd()) };
    assert_eq!(synced, 0, "the fixture reached the disk");
}

fn backlog(path: &OsString) -> Backlog {
    let host = Host::new();
    let onevcs = Onevcs {
        host: &host,
        path: path.clone(),
    };
    let open = |branch: String| {
        let opened = onevcs.run(&["session", "open", "only", "--branch", &branch]);
        let opened: Value = serde_json::from_slice(&opened).expect("a session");
        opened["token"].as_str().expect("a token").to_owned()
    };
    let mut sessions: Vec<String> = (0..=SESSIONS)
        .map(|at| open(format!("session/{at}")))
        .collect();
    let last = sessions.pop().expect("a session for the empty cache");

    let cache = onevcs.cache();
    let _ = std::fs::remove_dir_all(&cache);
    fill(&cache.join("git"));
    let mut closes = Vec::new();
    for token in &sessions {
        let close = onevcs.close(token);
        let more = close.more;
        closes.push(close);
        if !more {
            break;
        }
    }
    assert!(
        closes.last().is_some_and(|close| !close.more),
        "the closes leave nothing to examine: {closes:#?}"
    );
    let removed: u64 = closes.iter().map(|close| close.removed).sum();
    assert!(
        removed >= (OLDER_FORMAT + CURRENT_FORMAT) as u64,
        "{closes:#?}"
    );

    std::fs::remove_dir_all(&cache).expect("the cache goes");
    std::fs::create_dir_all(cache.join("git")).expect("an empty cache");
    Backlog {
        older_format: OLDER_FORMAT,
        current_format: CURRENT_FORMAT,
        entry_bytes: ENTRY_BYTES,
        age_days: AGE_DAYS,
        closes,
        empty: onevcs.close(&last),
    }
}

#[test]
fn recovery_cache_size_and_session_close_backlog_time() {
    let _exclusive = exclusive();
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/budget-records");
    std::fs::create_dir_all(&directory).expect("telemetry directory");
    let record_path = directory.join("recovery-cleanup.json");
    if record_path.exists() {
        std::fs::remove_file(&record_path).expect("remove stale evidence");
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let run_id = std::env::var("ONEVCS_RECOVERY_INVOCATION").unwrap_or_else(|_| {
        digest(format!("{} {:?}", std::process::id(), SystemTime::now()).as_bytes())
    });
    let build = Build {
        run_id,
        binary: "onevcs".into(),
        binary_sha256: digest(&std::fs::read(binary()).expect("current binary")),
        source_sha256: telemetry::source_fingerprint(&root),
    };
    let path = std::env::var_os("PATH").unwrap_or_default();
    let load1 = load1();
    let record = Record {
        version: 1,
        build,
        stretch: stretch(&path),
        backlog: backlog(&path),
        load1,
    };
    assert_eq!(
        record.build.source_sha256,
        telemetry::source_fingerprint(&root),
        "build inputs stayed unchanged during the journey"
    );
    std::fs::write(
        &record_path,
        serde_json::to_vec_pretty(&record).expect("a record"),
    )
    .expect("complete validated telemetry");
}
