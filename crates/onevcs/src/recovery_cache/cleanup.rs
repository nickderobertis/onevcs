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
/// How long one pass may work, its listings and its reading of checkouts included, before
/// it leaves the rest to the next: what a file costs is the disk's to say.
const WORK: Duration = Duration::from_secs(1);

/// The shape of `cleanup.json`.
const VERSION: u32 = 1;

const DIAGNOSTICS_ENV: &str = "ONEVCS_CLEANUP_DIAGNOSTICS";

/// `cleanup.json`, as it is written.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cleanup {
    version: u32,
    finished_at: String,
    more: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    after: Option<String>,
}

/// Where the last pass ended.
struct Ended {
    finished: OffsetDateTime,
    left: Left,
}

/// What a pass left unexamined.
#[derive(Clone)]
enum Left {
    Nothing,
    /// Everything after a place, or everything where the place is not known.
    After(Option<Place>),
}

impl Ended {
    /// What `cleanup.json` says, or `None` where it says nothing this build can act on,
    /// which makes a pass due.
    fn read(path: &Path) -> Option<Self> {
        let cleanup: Cleanup = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        (cleanup.version == VERSION).then_some(())?;
        Some(Ended {
            finished: OffsetDateTime::parse(&cleanup.finished_at, &Rfc3339).ok()?,
            left: if cleanup.more {
                Left::After(cleanup.after.as_deref().and_then(Place::parse))
            } else {
                Left::Nothing
            },
        })
    }

    fn write(&self, path: &Path) {
        let cleanup = Cleanup {
            version: VERSION,
            finished_at: self.finished_at(),
            more: matches!(self.left, Left::After(_)),
            after: match &self.left {
                Left::After(Some(place)) => Some(place.to_string()),
                Left::After(None) | Left::Nothing => None,
            },
        };
        if let Ok(bytes) = serde_json::to_vec(&cleanup) {
            super::replace(path, "cleanup", &bytes);
        }
    }

    fn finished_at(&self) -> String {
        self.finished.format(&Rfc3339).unwrap_or_default()
    }

    /// A time in the future is a clock that was wrong once, and must not stop every pass
    /// until it comes round.
    fn is_due(&self) -> bool {
        let since = OffsetDateTime::now_utc() - self.finished;
        matches!(self.left, Left::After(_)) || since.is_negative() || since >= INTERVAL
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
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Place {
    kept: Kept,
    name: String,
}

impl Place {
    /// `<directory>/<file name>`, as [`Display`](std::fmt::Display) spells one.
    fn parse(place: &str) -> Option<Self> {
        let (directory, name) = place.split_once('/')?;
        let kept = Kept::ALL
            .into_iter()
            .find(|kept| kept.directory() == directory)?;
        crate::ids::is_safe_name(name).then(|| Place {
            kept,
            name: name.to_owned(),
        })
    }
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.kept.directory(), self.name)
    }
}

/// Make the pass that is due, if one is and no other close is making it.
pub(crate) fn after_close() {
    let Some(root) = super::directory().filter(|root| root.is_dir()) else {
        return;
    };
    let state = root.join("cleanup.json");
    let is_due = |last: &Option<Ended>| last.as_ref().is_none_or(Ended::is_due);
    if !is_due(&Ended::read(&state)) {
        return;
    }
    let Ok(Some(_alone)) = crate::lock::try_exclusive("recovery-cache-cleanup") else {
        return;
    };
    // Another close may have made this pass between the two.
    let last = Ended::read(&state);
    if !is_due(&last) {
        return;
    }
    let after = last.and_then(|last| match last.left {
        Left::After(place) => place,
        Left::Nothing => None,
    });
    let mut pass = Pass::new(&root);
    let ended = Ended {
        left: pass.run(after.as_ref()),
        finished: OffsetDateTime::now_utc(),
    };
    ended.write(&state);
    note(&ended, &pass);
}

/// Append one line about a pass to the file [`DIAGNOSTICS_ENV`] names, where it names
/// one: counts and times, and nothing a file, repository or branch is called.
fn note(ended: &Ended, pass: &Pass<'_>) {
    use std::io::Write as _;
    let Some(path) = std::env::var_os(DIAGNOSTICS_ENV).filter(|value| !value.is_empty()) else {
        return;
    };
    let line = serde_json::json!({
        "pid": std::process::id(),
        "finished_at": ended.finished_at(),
        "took_ms": u64::try_from(pass.started.elapsed().as_millis()).unwrap_or(u64::MAX),
        "listed": pass.listed,
        "examined": pass.examined,
        "removed": pass.removed,
        "more": matches!(ended.left, Left::After(_)),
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

/// The pass has opened or deleted as many files as it may, or worked for as long.
struct Spent;

struct Pass<'a> {
    root: &'a Path,
    started: Instant,
    now: SystemTime,
    checkouts: HashMap<PathBuf, Checkout>,
    listed: usize,
    /// Files opened or deleted, each once.
    examined: usize,
    removed: usize,
    /// Whether this pass has got any further than the last: until it has, its time does not
    /// end it, or a disk slow enough would leave every pass where it began.
    has_progressed: bool,
}

impl<'a> Pass<'a> {
    fn new(root: &'a Path) -> Self {
        Pass {
            root,
            started: Instant::now(),
            now: SystemTime::now(),
            checkouts: HashMap::new(),
            listed: 0,
            examined: 0,
            removed: 0,
            has_progressed: false,
        }
    }

    /// Examine every file after `after`, and answer what is left.
    fn run(&mut self, after: Option<&Place>) -> Left {
        let mut last = after.cloned();
        for kept in Kept::ALL {
            if self.is_out_of_time() {
                return Left::After(last);
            }
            let opening = kept.opening();
            for name in self.names(kept) {
                let place = Place { kept, name };
                if after.is_some_and(|done| place <= *done) {
                    continue;
                }
                if self.is_out_of_time() || self.examine(&place, &opening).is_err() {
                    return Left::After(last);
                }
                self.has_progressed = true;
                last = Some(place);
            }
        }
        Left::Nothing
    }

    /// The names in one directory, sorted: one that could not be resumed after is none this
    /// crate writes, and is left alone.
    fn names(&mut self, kept: Kept) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.root.join(kept.directory()))
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|name| crate::ids::is_safe_name(name))
            .collect();
        names.sort_unstable();
        self.listed += names.len();
        names
    }

    fn examine(&mut self, place: &Place, opening: &str) -> Result<(), Spent> {
        let Place { kept, name } = place;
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
        if staged || (*kept != Kept::Uses && age <= SETTLING) {
            return Ok(());
        }
        self.spend()?;
        if *kept != Kept::Uses {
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
        if checkout.still_holds(record.about.as_str()) {
            return Ok(());
        }
        for entry in &record.entries {
            let entry = entry.within(self.root);
            if entry.exists() {
                self.remove(&entry)?;
            }
        }
        self.remove_examined(path);
        Ok(())
    }

    fn is_out_of_time(&self) -> bool {
        self.has_progressed && self.started.elapsed() >= WORK
    }

    fn spend(&mut self) -> Result<(), Spent> {
        if self.examined >= FILES || self.is_out_of_time() {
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
            self.has_progressed = true;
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
