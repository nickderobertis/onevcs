//! Driving `onevcs usage compact` beside whatever else may be at a store: held where a journey
//! says, started by a recording process, and looked at before and after.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use super::host::{now, read_json, stamp, tree, Desk, DAY, HOUR};

/// How long a step of another process is waited for before the journey fails.
pub const PATIENCE: Duration = Duration::from_secs(60);

/// Waits for `what`, which another process is about to bring about. Nothing is decided by how
/// long that takes.
pub fn until(what: &str, mut is_so: impl FnMut() -> bool) {
    let began = std::time::Instant::now();
    while !is_so() {
        assert!(began.elapsed() < PATIENCE, "never came about: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Every file under `directory`, with what it holds and when it was last written.
pub type Files = BTreeMap<PathBuf, (Vec<u8>, std::time::SystemTime)>;

pub fn files(directory: &Path) -> Files {
    let read = |path: PathBuf| {
        let holds = std::fs::read(&path).expect("a file");
        let written = std::fs::metadata(&path).and_then(|file| file.modified());
        let name = path.strip_prefix(directory).expect("a path under it");
        (name.to_owned(), (holds, written.expect("a time")))
    };
    tree(directory).into_iter().map(read).collect()
}

/// What each of `files` holds.
#[cfg(target_os = "linux")]
pub fn contents(files: &Files) -> BTreeMap<&Path, &[u8]> {
    files
        .iter()
        .map(|(name, (holds, _))| (name.as_path(), holds.as_slice()))
        .collect()
}

pub fn gunzip(packed: &[u8]) -> Vec<u8> {
    let mut lines = Vec::new();
    let mut unpacking = flate2::read::GzDecoder::new(packed);
    std::io::Read::read_to_end(&mut unpacking, &mut lines).expect("a compressed hour");
    lines
}

/// The day and hour of `at`, as the store names them.
pub fn hour_of(at: i64) -> (String, String) {
    let (day, time) = stamp(at)
        .split_once('T')
        .map(|(day, time)| (day.to_owned(), time.to_owned()))
        .expect("a stamp");
    (day, time[..2].to_owned())
}

/// Waits for the next hour where this one is nearly over, so that a journey counting hours, and
/// the days they are of, ends in the one it began in.
pub fn clear_of_the_hour_s_end() {
    let left = HOUR - now().rem_euclid(HOUR);
    if left < 30 {
        std::thread::sleep(Duration::from_secs(left.unsigned_abs() + 1));
    }
}

/// `value` as it would read had everything in it happened `by` seconds earlier.
fn earlier(value: &Value, by: i64) -> Value {
    match value {
        Value::Object(fields) => fields
            .iter()
            .map(|(key, field)| match field.as_i64() {
                Some(reset) if key == "reset" => (key.clone(), (reset - by).into()),
                _ => (key.clone(), earlier(field, by)),
            })
            .collect(),
        Value::Array(entries) => entries.iter().map(|entry| earlier(entry, by)).collect(),
        Value::String(text) => {
            let at =
                time::OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339);
            let Ok(at) = at else {
                return value.clone();
            };
            let millis = text[19..].to_owned();
            let seconds = stamp(at.unix_timestamp() - by);
            (seconds[..19].to_owned() + &millis).into()
        }
        _ => value.clone(),
    }
}

impl Desk {
    /// `onevcs usage compact`, as whoever runs it by hand starts it.
    pub fn compaction(&self) -> std::process::Command {
        self.running(&["usage", "compact"])
    }

    /// The real binary told `words`, on this desk's own variables.
    pub fn running(&self, words: &[&str]) -> std::process::Command {
        let onevcs = self.onevcs();
        let mut command = std::process::Command::new(onevcs.get_program());
        command
            .env_clear()
            .envs(
                onevcs
                    .get_envs()
                    .filter_map(|(name, value)| Some((name, value?))),
            )
            .current_dir(self.path())
            .args(words);
        command
    }

    /// Compacts the store and answers what it said.
    pub fn compacts(&self) -> String {
        let ended = self.compaction().output().expect("the binary runs");
        let said = String::from_utf8_lossy(&ended.stderr).into_owned();
        assert!(ended.status.success(), "{said}");
        assert_eq!(said, "");
        String::from_utf8(ended.stdout).expect("UTF-8")
    }

    /// Has GitHub let go of the artifact a report kept as `id`, an hour ago.
    pub fn lets_go_of(&self, id: u64) {
        self.lets_go_of_its("acme/alpha", id);
    }

    /// The same, of an artifact of `repository`.
    pub fn lets_go_of_its(&self, repository: &str, id: u64) {
        let cache = self.store().join("ci-cache").join(repository);
        let kept = cache.join(id.to_string()).join("artifact.json");
        let mut said = read_json(&kept);
        said["expires_at"] = stamp(now() - 3600).into();
        // llmlint: ignore[tests_mirror_real_usage] GitHub keeps an artifact a day at least and the binary has no clock to hand it, so only the time in the file it wrote itself is changed.
        std::fs::write(kept, format!("{said}\n")).expect("an artifact let go");
    }

    /// Where a report keeps artifact `id` of `acme/alpha`.
    pub fn kept(&self, id: u64) -> PathBuf {
        let cache = self.store().join("ci-cache/acme/alpha");
        cache.join(id.to_string())
    }

    pub fn state(&self) -> Value {
        read_json(&self.store().join("compaction.json"))
    }

    /// Has the store say it was last compacted at `at`.
    pub fn was_compacted(&self, at: i64) {
        let state = serde_json::json!({"schema_version": 1, "compacted_at": stamp(at)});
        self.says_of_compaction(&state.to_string());
    }

    /// Has the store's own file of its compactions hold `state`.
    pub fn says_of_compaction(&self, state: &str) {
        std::fs::create_dir_all(self.store()).expect("a store");
        let file = self.store().join("compaction.json");
        // llmlint: ignore[tests_mirror_real_usage] the rule is a day long and the binary has no clock to hand it; the file is the stored shape the contract fixes, and another journey holds the binary to writing it.
        std::fs::write(file, format!("{state}\n")).expect("the compaction's file");
    }

    /// Holds `answer`, what this desk reported of `args`, to what the same machine reports of
    /// the same window once its records are days old, and to what it goes on saying once a
    /// compaction has compressed every hour of them: word for word, as JSON and as text.
    pub fn says_the_same_once_compacted(&self, args: &[&str], answer: &Value) {
        const DAYS: i64 = 3;
        let past = self.aged(DAYS);
        let asked: Vec<String> = args
            .iter()
            .map(|arg| {
                let sides: Option<Vec<i64>> =
                    arg.split("..").map(|side| side.parse().ok()).collect();
                sides.map_or_else(
                    || (*arg).to_owned(),
                    |sides| {
                        let sides = sides.iter().map(|side| (side - DAYS * DAY).to_string());
                        sides.collect::<Vec<_>>().join("..")
                    },
                )
            })
            .collect();
        let asked: Vec<&str> = asked.iter().map(String::as_str).collect();
        // Once to fetch any CI job's records, so that what follows reads the same kept ones.
        past.json(&asked);
        let said = || (past.json(&asked), past.human(&asked));
        let before = said();
        assert_eq!(
            before.0["windows"],
            earlier(&answer["windows"], DAYS * DAY),
            "{args:?}, {DAYS} days on"
        );
        past.compacts();
        let plain: Vec<PathBuf> = tree(&past.store().join("records"))
            .into_iter()
            .filter(|file| !file.to_string_lossy().ends_with(".jsonl.gz"))
            .collect();
        assert_eq!(
            plain,
            [""; 0].map(PathBuf::from),
            "every hour is compressed"
        );
        assert_eq!(said(), before, "{args:?} once compacted");
    }
}

/// A process that stops where a journey says, until it is let go.
#[cfg(target_os = "linux")]
pub struct Held {
    directory: tempfile::TempDir,
    _bound: crate::support::Watchdog,
}

#[cfg(target_os = "linux")]
impl Held {
    /// Has `command`, and whatever it starts, stop as it is about to make the system call
    /// `call` on a path ending in `path`.
    pub fn at(command: &mut std::process::Command, call: &str, path: &str) -> Self {
        let directory = tempfile::tempdir().expect("a meeting place");
        command
            .env("LD_PRELOAD", library())
            .env("HELD_AT", format!("{call} {path}"))
            .env("HELD_IN", directory.path())
            .env("HELD_FOR", PATIENCE.as_secs().to_string());
        Self {
            directory,
            _bound: crate::support::watchdog("a journey holding a process", PATIENCE * 2),
        }
    }

    /// Waits for the process to have stopped there, and answers its id.
    pub fn reached(&self) -> u32 {
        let reached = self.directory.path().join("reached");
        until("the held process reaches its point", || reached.exists());
        let pid = std::fs::read_to_string(reached).expect("who reached it");
        pid.parse().expect("a process id")
    }

    pub fn let_go(&self) {
        std::fs::write(self.directory.path().join("go"), "").expect("the word to go on");
    }

    /// The path ending in `end` of each rename a process under this watch was about to make,
    /// whether or not it went on to.
    pub fn renames_begun(&self, end: &str) -> Vec<String> {
        let log = std::fs::read_to_string(self.directory.path().join("renamed"));
        let log = log.unwrap_or_default();
        let mut named: Vec<String> = log
            .lines()
            .filter(|path| path.ends_with(end))
            .map(str::to_owned)
            .collect();
        named.sort();
        named
    }
}

/// `held.rs`, compiled once for this test binary: `rustc` rather than a cargo target for the
/// reason `inherited_pipes.rs` gives for its own helper.
#[cfg(target_os = "linux")]
fn library() -> PathBuf {
    static BUILT: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    let built = BUILT.get_or_init(|| {
        let directory = tempfile::tempdir().expect("a scratch directory for the library");
        let source = directory.path().join("held.rs");
        std::fs::write(&source, include_str!("held.rs")).expect("its source");
        let compiled = std::process::Command::new("rustc")
            .args(["--edition", "2021", "--crate-type", "cdylib"])
            .args(["-C", "debuginfo=0", "-o"])
            .arg(directory.path().join("held.so"))
            .arg(&source)
            .output()
            .expect("rustc must be on PATH — the suite runs under the toolchain that provides it");
        assert!(
            compiled.status.success(),
            "the library must compile:\n{}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        directory
    });
    built.path().join("held.so")
}

/// Waits for process `pid` to be queued behind another on an advisory lock, as the kernel
/// lists those that are.
#[cfg(target_os = "linux")]
pub fn waits_for_a_lock(pid: u32) {
    until("the second process waits on the lock", || {
        let locks = std::fs::read_to_string("/proc/locks").expect("the kernel's locks");
        locks.lines().any(|line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            words.get(1) == Some(&"->") && words.contains(&pid.to_string().as_str())
        })
    });
}

/// The processes working in `directory`, which a compaction nobody waits for is started in.
#[cfg(target_os = "linux")]
pub fn working_in(directory: &Path) -> Vec<u32> {
    let directory = directory.canonicalize().expect("a directory");
    std::fs::read_dir("/proc")
        .expect("the processes")
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let pid = entry.file_name().to_str()?.parse().ok()?;
            let cwd = std::fs::read_link(entry.path().join("cwd")).ok()?;
            (cwd == directory).then_some(pid)
        })
        .collect()
}
