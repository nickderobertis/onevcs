//! The pass a closing session makes over everything this cache keeps.
//!
//! What it removes, when one is due and its limits are stated in `docs/contract.md`.
//! Every way it can fail leaves files for a later pass and the close as it was.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

use super::uses;

/// How long after a pass that left nothing unexamined the next one is due.
const INTERVAL: Duration = Duration::from_secs(60 * 60);
/// How long a file of another format, or a staged one, is left after its last write; and
/// how stale a file's last use may read before a reuse says so.
pub(super) const SETTLING: Duration = Duration::from_secs(24 * 60 * 60);
/// How long a file nothing uses is kept.
const UNUSED: Duration = Duration::from_secs(14 * 24 * 60 * 60);
/// How many of the cache's files one pass may open or delete.
const FILES: usize = 20_000;

/// The shape of `cleanup.json`.
const VERSION: u32 = 1;

const DIAGNOSTICS_ENV: &str = "ONEVCS_CLEANUP_DIAGNOSTICS";

/// `cleanup.json`: where the last pass ended.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cleanup {
    version: u32,
    finished_at: String,
    more: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    after: Option<String>,
}

impl Cleanup {
    fn read(path: &Path) -> Option<Self> {
        let cleanup: Cleanup = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        (cleanup.version == VERSION).then_some(cleanup)
    }

    /// A time in the future is a clock that was wrong once, and must not stop every pass
    /// until it comes round.
    fn is_due(&self) -> bool {
        self.more
            || OffsetDateTime::parse(&self.finished_at, &Rfc3339).map_or(true, |finished| {
                let since = OffsetDateTime::now_utc() - finished;
                since.is_negative() || since >= INTERVAL
            })
    }
}

/// The directories a pass examines, in the order it does: a record is examined before
/// the entries it names.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kept {
    Uses,
    Git,
    Stores,
}

impl Kept {
    const ALL: [Kept; 3] = [Kept::Uses, Kept::Git, Kept::Stores];

    fn directory(self) -> &'static str {
        match self {
            Kept::Uses => "uses",
            Kept::Git => "git",
            Kept::Stores => "stores",
        }
    }

    /// How every file this build writes there begins, since its version is its first
    /// field.
    fn opening(self) -> String {
        let version = match self {
            Kept::Uses => uses::VERSION,
            Kept::Git | Kept::Stores => super::VERSION,
        };
        format!("{{\"version\":{version},")
    }
}

/// A file's place in the order a pass examines them, which a later pass resumes after
/// whether or not the file is still there.
type Place = (Kept, String);

fn place(after: &str) -> Option<Place> {
    let (directory, name) = after.split_once('/')?;
    let kept = Kept::ALL
        .into_iter()
        .find(|kept| kept.directory() == directory)?;
    Some((kept, name.to_owned()))
}

/// Make the pass that is due, if one is and no other close is making it.
pub(crate) fn after_close() {
    let Some(root) = super::directory().filter(|root| root.is_dir()) else {
        return;
    };
    let state = root.join("cleanup.json");
    let due = || Cleanup::read(&state).is_none_or(|last| last.is_due());
    if !due() {
        return;
    }
    let Ok(Some(_alone)) = crate::lock::try_exclusive("recovery-cache-cleanup") else {
        return;
    };
    // Another close may have made this pass between the two.
    if !due() {
        return;
    }
    let started = Instant::now();
    let after = Cleanup::read(&state)
        .filter(|last| last.more)
        .and_then(|last| place(&last.after?));
    let mut pass = Pass::new(&root);
    let stopped = pass.run(after.as_ref());
    let cleanup = Cleanup {
        version: VERSION,
        finished_at: crate::decisions::now(),
        more: stopped.is_some(),
        after: stopped
            .flatten()
            .map(|(kept, name)| format!("{}/{name}", kept.directory())),
    };
    if let Ok(bytes) = serde_json::to_vec(&cleanup) {
        super::replace(&state, "cleanup", &bytes);
    }
    note(&cleanup, &pass, started.elapsed());
}

/// Append one line about a pass to the file [`DIAGNOSTICS_ENV`] names, where it names
/// one: counts and times, and nothing a file, repository or branch is called.
fn note(cleanup: &Cleanup, pass: &Pass<'_>, took: Duration) {
    use std::io::Write as _;
    let Some(path) = std::env::var_os(DIAGNOSTICS_ENV).filter(|value| !value.is_empty()) else {
        return;
    };
    let line = serde_json::json!({
        "pid": std::process::id(),
        "finished_at": cleanup.finished_at,
        "took_ms": u64::try_from(took.as_millis()).unwrap_or(u64::MAX),
        "listed": pass.listed,
        "examined": pass.examined,
        "removed": pass.removed,
        "more": cleanup.more,
    });
    // One write of the whole line, so lines from several processes never interleave.
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| file.write_all(format!("{line}\n").as_bytes()));
}

/// What a checkout says of the positions recorded in it.
enum Checkout {
    Gone,
    /// There and not readable in process: its records are kept.
    Unread,
    /// Every ref's name, and every commit one is at.
    Refs(HashSet<String>),
}

impl Checkout {
    fn read(path: &Path) -> Self {
        match path.try_exists() {
            Ok(false) => Checkout::Gone,
            Ok(true) => match crate::native_refs::every_ref_and_commit(path) {
                Some(refs) => Checkout::Refs(refs),
                None => Checkout::Unread,
            },
            Err(_) => Checkout::Unread,
        }
    }

    fn still_holds(&self, about: &str) -> bool {
        match self {
            Checkout::Gone => false,
            Checkout::Unread => true,
            Checkout::Refs(refs) => refs.contains(about),
        }
    }
}

/// The pass has opened or deleted as many files as it may.
struct Spent;

struct Pass<'a> {
    root: &'a Path,
    now: SystemTime,
    checkouts: HashMap<PathBuf, Checkout>,
    listed: usize,
    /// Files opened or deleted, each once.
    examined: usize,
    removed: usize,
}

impl<'a> Pass<'a> {
    fn new(root: &'a Path) -> Self {
        Pass {
            root,
            now: SystemTime::now(),
            checkouts: HashMap::new(),
            listed: 0,
            examined: 0,
            removed: 0,
        }
    }

    /// Examine every file after `after`. Answers `None` where none is left, and
    /// otherwise the last one examined, where any was.
    fn run(&mut self, after: Option<&Place>) -> Option<Option<Place>> {
        let mut last = after.cloned();
        for kept in Kept::ALL {
            if after.is_some_and(|(done, _)| *done > kept) {
                continue;
            }
            let opening = kept.opening();
            for name in self.names(kept) {
                if after.is_some_and(|(done, at)| *done == kept && name <= *at) {
                    continue;
                }
                if self.examine(kept, &name, &opening).is_err() {
                    return Some(last);
                }
                last = Some((kept, name));
            }
        }
        None
    }

    /// The names in one directory, sorted: a name that is not text is none this crate
    /// writes, and could not be resumed after.
    fn names(&mut self, kept: Kept) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.root.join(kept.directory()))
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .collect();
        names.sort_unstable();
        self.listed += names.len();
        names
    }

    fn examine(&mut self, kept: Kept, name: &str, opening: &str) -> Result<(), Spent> {
        let path = self.root.join(kept.directory()).join(name);
        let Some(age) = std::fs::symlink_metadata(&path)
            .ok()
            .filter(std::fs::Metadata::is_file)
            .and_then(|metadata| metadata.modified().ok())
            .map(|used| self.now.duration_since(used).unwrap_or_default())
        else {
            return Ok(());
        };
        let staged = name.ends_with(".tmp");
        if age > UNUSED || (staged && age > SETTLING) {
            return self.remove(&path);
        }
        // Nothing a file this young holds can remove it, unless it is a uses record.
        if staged || (kept != Kept::Uses && age <= SETTLING) {
            return Ok(());
        }
        self.spend()?;
        if kept != Kept::Uses {
            if !opens_with(&path, opening) {
                self.remove_examined(&path);
            }
            return Ok(());
        }
        match std::fs::read(&path) {
            Ok(bytes) => match uses::Record::read(&bytes) {
                Some(record) => self.hold_to_its_checkout(&path, &record),
                None => {
                    if age > SETTLING {
                        self.remove_examined(&path);
                    }
                    Ok(())
                }
            },
            Err(_) => Ok(()),
        }
    }

    /// Remove a record, and the entries it names, whose position its checkout no longer
    /// has. The record goes last, so a pass that stops between leaves it naming the rest.
    fn hold_to_its_checkout(&mut self, path: &Path, record: &uses::Record) -> Result<(), Spent> {
        let checkout = self
            .checkouts
            .entry(record.checkout.clone())
            .or_insert_with(|| Checkout::read(&record.checkout));
        if checkout.still_holds(&record.about) {
            return Ok(());
        }
        for entry in &record.entries {
            let entry = self.root.join("git").join(entry);
            if entry.exists() {
                self.remove(&entry)?;
            }
        }
        self.remove_examined(path);
        Ok(())
    }

    fn spend(&mut self) -> Result<(), Spent> {
        if self.examined >= FILES {
            return Err(Spent);
        }
        self.examined += 1;
        Ok(())
    }

    fn remove(&mut self, path: &Path) -> Result<(), Spent> {
        self.spend()?;
        self.remove_examined(path);
        Ok(())
    }

    /// Remove a file the pass has already counted.
    fn remove_examined(&mut self, path: &Path) {
        if std::fs::remove_file(path).is_ok() {
            self.removed += 1;
        }
    }
}

/// The line a document of `stores/` may follow, which digests it.
const DIGEST_LINE: usize = 64 + 1;

/// Whether a file's document begins with `opening`. One that cannot be read is left as
/// it is.
fn opens_with(path: &Path, opening: &str) -> bool {
    use std::io::Read as _;
    let Ok(file) = std::fs::File::open(path) else {
        return true;
    };
    let mut begins = Vec::with_capacity(DIGEST_LINE + opening.len());
    let limit = u64::try_from(begins.capacity()).unwrap_or(u64::MAX);
    if file.take(limit).read_to_end(&mut begins).is_err() {
        return true;
    }
    let document = match begins.get(DIGEST_LINE - 1) {
        Some(b'\n') => &begins[DIGEST_LINE..],
        _ => &begins,
    };
    document.starts_with(opening.as_bytes())
}
