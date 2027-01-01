//! Files a long-lived process read once and reads again only when they have changed.
//!
//! An engine's idle maintenance calls the finished-branches pass once per identity, and
//! each call read every session record and every event stream of the host afresh — the
//! host's records times its identities, for answers that had not moved between two
//! calls a second apart. So what one process parsed out of a file is kept beside what
//! the file *was* when it was read, and a later read of a file that is still that file
//! takes the parse rather than the bytes.
//!
//! **A file is the same file only by everything the filesystem says of it**: its device
//! and inode, its size, and both of its times — the change time among them, which no
//! writer can set. And an entry is reused only where the file was already
//! [`SETTLED_SECONDS`] old when it was read: one written within the filesystem's
//! timestamp granularity of that read could be replaced by another the same size at the
//! same instant, and the stamp could not tell the two apart. Such a file is simply read
//! again.
//!
//! Nothing here outlives its process or is shared between two, and a host without these
//! file identities (anything but Unix) keeps nothing and reads every time.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

/// How old a file must be when it is read for its parse to be kept: longer than the
/// coarsest timestamp a filesystem this crate's state root lives on keeps.
const SETTLED_SECONDS: i64 = 2;

/// What the filesystem says a file is.
///
/// A document that keeps one writes it as one array in this field order, which keeps a
/// host's worth of them small.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Written", into = "Written")]
pub(crate) struct Stamp {
    device: u64,
    inode: u64,
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

/// A [`Stamp`] as a document holds it: each time as seconds, then nanoseconds.
type Written = (u64, u64, u64, i64, i64, i64, i64);

impl From<Written> for Stamp {
    fn from((device, inode, size, mtime, mtime_nsec, ctime, ctime_nsec): Written) -> Self {
        Stamp {
            device,
            inode,
            size,
            modified: (mtime, mtime_nsec),
            changed: (ctime, ctime_nsec),
        }
    }
}

impl From<Stamp> for Written {
    fn from(stamp: Stamp) -> Self {
        (
            stamp.device,
            stamp.inode,
            stamp.size,
            stamp.modified.0,
            stamp.modified.1,
            stamp.changed.0,
            stamp.changed.1,
        )
    }
}

/// Now, as [`Stamp::settled`] compares it.
pub(crate) fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

impl Stamp {
    /// What the file at `path` is now, or nothing where the filesystem does not say.
    pub(crate) fn of(path: &Path) -> Option<Self> {
        Self::read(&std::fs::metadata(path).ok()?)
    }

    #[cfg(unix)]
    pub(crate) fn read(metadata: &std::fs::Metadata) -> Option<Self> {
        use std::os::unix::fs::MetadataExt;
        Some(Stamp {
            device: metadata.dev(),
            inode: metadata.ino(),
            size: metadata.size(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        })
    }

    #[cfg(not(unix))]
    pub(crate) fn read(_: &std::fs::Metadata) -> Option<Self> {
        None
    }

    /// Whether the file was last written long enough before `now` that a later write
    /// cannot share its times.
    pub(crate) fn settled(&self, now: i64) -> bool {
        let newest = self.modified.0.max(self.changed.0);
        now.checked_sub(newest)
            .is_some_and(|age| age >= SETTLED_SECONDS)
    }
}

/// What one read made of a file, and whether that is all the file holds.
pub(crate) enum Parsed<T> {
    /// The whole file's answer: kept for the next listing where the file is settled.
    Whole(T),
    /// An answer with something left out — a line that would not read — which is handed
    /// back and never kept, so the next listing reads the file again.
    Partial(T),
}

/// The parses one process keeps of the files of one kind.
pub(crate) struct Files<T> {
    kept: Mutex<BTreeMap<PathBuf, (Stamp, T)>>,
}

/// How many files one listing took from what was kept, and how many it read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Tally {
    pub(crate) reused: usize,
    pub(crate) read: usize,
}

impl<T: Clone> Files<T> {
    pub(crate) const fn new() -> Self {
        Files {
            kept: Mutex::new(BTreeMap::new()),
        }
    }

    /// What `path` holds: the parse kept for it while the file is still the file that
    /// was parsed, and otherwise what `read` makes of it now — kept for the next call
    /// where `read` says its answer is the whole file's and the file is settled.
    pub(crate) fn take<E>(
        &self,
        path: &Path,
        tally: &mut Tally,
        read: impl FnOnce() -> Result<Parsed<T>, E>,
    ) -> Result<T, E> {
        // Stamped before it is read, so a file replaced in between is kept under the
        // stamp of the one it replaced and never matches again.
        let stamp = Stamp::of(path);
        let now = now();
        if let (Some(stamp), Ok(kept)) = (stamp, self.kept.lock()) {
            if let Some((_, value)) = kept.get(path).filter(|(was, _)| *was == stamp) {
                tally.reused += 1;
                return Ok(value.clone());
            }
        }
        tally.read += 1;
        let (value, whole) = match read()? {
            Parsed::Whole(value) => (value, true),
            Parsed::Partial(value) => (value, false),
        };
        if let Ok(mut kept) = self.kept.lock() {
            match stamp.filter(|stamp| whole && stamp.settled(now)) {
                Some(stamp) => {
                    kept.insert(path.to_path_buf(), (stamp, value.clone()));
                }
                None => {
                    kept.remove(path);
                }
            }
        }
        Ok(value)
    }

    /// Drop what is kept for every file of `directory` a listing no longer names.
    pub(crate) fn forget_unlisted(&self, directory: &Path, listed: &[PathBuf]) {
        if let Ok(mut kept) = self.kept.lock() {
            let listed: HashSet<&PathBuf> = listed.iter().collect();
            kept.retain(|path, _| path.parent() != Some(directory) || listed.contains(path));
        }
    }
}
