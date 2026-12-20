//! Keeping this machine's usage store to its retention: raw records only, compressed once an
//! hour is old and deleted once its day is.
//!
//! Neither [`onevcs_usage::record`] nor [`onevcs_usage::read`] takes a lock, so each step here
//! leaves a store both can use. A recorder stops appending to an hour's file an hour before it
//! may be compressed, and writes a file of its own from then on. A reader takes the compressed
//! file where there is one and ignores the plain one, so the compressed file appears whole, in
//! one rename, before the plain one goes. One compaction runs at a time, under
//! `compaction.lock`.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use flate2::write::GzEncoder;
use flate2::Compression;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use time::format_description::well_known::Rfc3339;
use time::macros::format_description;
use time::{Date, Duration, OffsetDateTime};

use crate::error::{self, Error, Result};
use crate::{git, home, ids, lock};

const SCHEMA_VERSION: u32 = 1;

/// How long after an hour ended its file is compressed.
const PLAIN_FOR: Duration = Duration::hours(48);
/// How long after a day ended it is deleted.
const KEPT_FOR: Duration = Duration::days(30);
/// How old the last compaction is when a recording process starts another.
const DUE_AFTER: Duration = Duration::hours(24);
/// How long a compaction somebody started is given before another is: one that cannot finish is
/// not to be started again at every request.
const STARTED_FOR: Duration = Duration::hours(1);

const LOCK: &str = "compaction.lock";
const STATE: &str = "compaction.json";
/// Held while `compaction.json` is read and replaced, so that of several recorders that find a
/// compaction due one starts it, and none writes over what a compaction that finished said.
const STATE_LOCK: &str = "compaction.json.lock";

/// What [`compact`](super::compact) came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compaction {
    /// The store is at its retention, and this much was done to bring it there.
    Finished(Compacted),
    /// Another compaction of the same store was running, so this one did nothing.
    AlreadyRunning,
}

/// What one compaction did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Compacted {
    /// The hours whose file was compressed.
    pub hours_compressed: u64,
    /// The days deleted.
    pub days_deleted: u64,
    /// The kept CI artifacts deleted, GitHub having let them go.
    pub ci_artifacts_deleted: u64,
}

impl std::fmt::Display for Compaction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Finished(done) => write!(
                f,
                "hours compressed: {}; days deleted: {}; CI artifacts deleted: {}",
                done.hours_compressed, done.days_deleted, done.ci_artifacts_deleted
            ),
            Self::AlreadyRunning => {
                f.write_str("another compaction of this store is running; nothing done")
            }
        }
    }
}

pub(super) fn compact() -> Result<Compaction> {
    let root = onevcs_usage::root().ok_or_else(|| {
        error::invalid(format!(
            "this machine has no usage store to compact: {} or ONEVCS_HOME is set but empty, or \
             no home directory is known; set {} to a directory",
            onevcs_usage::DIR_ENV,
            onevcs_usage::DIR_ENV,
        ))
    })?;
    match std::fs::metadata(&root) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(Compaction::Finished(Compacted::default()));
        }
        _ => {}
    }
    let Some(_turn) = lock::try_exclusive_at(lock::unlinked(&root.join(LOCK))?)? else {
        return Ok(Compaction::AlreadyRunning);
    };
    let mut pass = Pass {
        now: OffsetDateTime::now_utc(),
        done: Compacted::default(),
        failed: None,
    };
    pass.records(&root.join("records"));
    pass.ci_cache(&root.join("ci-cache"));
    let state_lock = root.join(STATE_LOCK);
    let _state = lock::exclusive_at(lock::unlinked(&state_lock)?)?;
    pass.leftovers(&root);
    if let Some(failed) = pass.failed {
        return Err(failed);
    }
    State {
        schema_version: SCHEMA_VERSION,
        compacted_at: Some(Stamp(OffsetDateTime::now_utc())),
        started_at: None,
    }
    .keep(&root)?;
    Ok(Compaction::Finished(pass.done))
}

/// One compaction under way. What it cannot do it passes over, so that one file nobody may touch
/// does not stop the store being kept small, and it fails naming the first.
struct Pass {
    now: OffsetDateTime,
    done: Compacted,
    failed: Option<Error>,
}

impl Pass {
    fn went<T>(&mut self, step: Result<T>) -> Option<T> {
        match step {
            Ok(answer) => Some(answer),
            Err(error) => {
                self.failed.get_or_insert(error);
                None
            }
        }
    }

    fn records(&mut self, records: &Path) {
        for day in self.went(directories(records)).unwrap_or_default() {
            let Some(begins) = day.midnight() else {
                continue;
            };
            if is_spent(begins, self.now) {
                let deleted = std::fs::remove_dir_all(&day.path);
                if self
                    .went(deleted.map_err(error::at("delete", &day.path)))
                    .is_some()
                {
                    self.done.days_deleted += 1;
                }
                continue;
            }
            for hour in 0..24_u8 {
                if is_old(begins + Duration::hours(hour.into()), self.now) {
                    let compressed = self.went(compress(&day.path, hour));
                    self.done.hours_compressed += u64::from(compressed == Some(true));
                }
            }
        }
    }

    fn ci_cache(&mut self, cache: &Path) {
        for owner in self.went(directories(cache)).unwrap_or_default() {
            for repository in self.went(directories(&owner.path)).unwrap_or_default() {
                let settled = self.ci_artifacts(&repository.path);
                self.went(settled);
            }
        }
    }

    /// Deletes one repository's expired artifacts, and what a report that was ended left half
    /// unpacked, in the turn every report takes to read or fill one.
    fn ci_artifacts(&mut self, repository: &Path) -> Result<()> {
        let now = self.now;
        let is_over = |entry: &Entry| {
            entry.is_unfinished() || (entry.is_artifact() && has_expired(&entry.path, now))
        };
        if !entries(repository)?.iter().any(is_over) {
            return Ok(());
        }
        let _turn = lock::exclusive_at(lock::unlinked(&repository.join("listing.lock"))?)?;
        for entry in entries(repository)?.iter().filter(|entry| is_over(entry)) {
            // `artifact.json` goes last: it is what tells the next compaction to go on, were
            // this one ended here.
            let emptied = if entry.is_directory {
                remove(&entry.path.join("records"))
            } else {
                Ok(())
            };
            let removed = emptied.and_then(|()| remove(&entry.path));
            if self.went(removed).is_some() && !entry.is_unfinished() {
                self.done.ci_artifacts_deleted += 1;
            }
        }
        Ok(())
    }

    /// Deletes what a process ended while it replaced the state file left. None is still at it:
    /// the file's lock is held.
    fn leftovers(&mut self, root: &Path) {
        for entry in self.went(entries(root)).unwrap_or_default() {
            if home::is_unfinished_write(&entry.name, STATE) {
                self.went(remove(&entry.path));
            }
        }
    }
}

/// Whether the hour that began at `begins` is to be compressed.
fn is_old(begins: OffsetDateTime, now: OffsetDateTime) -> bool {
    now - begins >= PLAIN_FOR + Duration::HOUR
}

/// Whether the day that began at `begins` is to be deleted.
fn is_spent(begins: OffsetDateTime, now: OffsetDateTime) -> bool {
    now - begins >= KEPT_FOR + Duration::DAY
}

/// Whether `path` is a file of the store's own: nothing there is none, nor is a link to one.
fn is_file(path: &Path) -> Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(found) => Ok(found.is_file()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error::at("read", path)(error)),
    }
}

/// Replaces an hour's plain file with the same lines compressed, and answers whether it had to
/// be compressed: where it was already, the plain file is what an ended compaction left.
fn compress(day: &Path, hour: u8) -> Result<bool> {
    let plain = day.join(format!("{hour:02}.jsonl"));
    let compressed = day.join(format!("{hour:02}.jsonl.gz"));
    if !is_file(&plain)? {
        return Ok(false);
    }
    let mut lines = File::open(&plain).map_err(error::at("read", &plain))?;
    let is_new = !is_file(&compressed)?;
    if is_new {
        // One name, so that a compaction ended here leaves nothing the next does not replace.
        let temporary = day.join(format!(".{hour:02}.jsonl.gz.tmp"));
        remove(&temporary)?;
        let mut pack = || -> io::Result<()> {
            let mut packed = GzEncoder::new(File::create_new(&temporary)?, Compression::default());
            io::copy(&mut lines, &mut packed)?;
            // On the disk before the only other copy goes.
            packed.finish()?.sync_all()?;
            std::fs::rename(&temporary, &compressed)?;
            #[cfg(unix)]
            File::open(day)?.sync_all()?;
            Ok(())
        };
        if let Err(error) = pack() {
            let _ = std::fs::remove_file(&temporary);
            return Err(error::at("compress", &plain)(error));
        }
    }
    drop(lines);
    std::fs::remove_file(&plain).map_err(error::at("delete", &plain))?;
    Ok(is_new)
}

/// What a kept artifact says of itself, as the report that fetched it wrote it down.
#[derive(Deserialize)]
struct KeptArtifact {
    schema_version: u32,
    expires_at: Stamp,
}

/// Whether `entry` is a kept artifact GitHub no longer has. One that does not say is left: the
/// next report to want it fetches it again.
fn has_expired(entry: &Path, now: OffsetDateTime) -> bool {
    std::fs::read_to_string(entry.join("artifact.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<KeptArtifact>(&text).ok())
        .filter(|kept| kept.schema_version == SCHEMA_VERSION)
        .is_some_and(|kept| kept.expires_at.0 <= now)
}

struct Entry {
    name: String,
    path: PathBuf,
    /// Whether it is one itself: a link to one is not, and what it leads to is not the store's.
    is_directory: bool,
}

impl Entry {
    /// Whether it is what a report that was ended left of an artifact it was unpacking or of a
    /// listing it was replacing. Anything else hidden is somebody's own.
    fn is_unfinished(&self) -> bool {
        if self.is_directory {
            self.name.starts_with(".unpacking-")
        } else {
            home::is_unfinished_write(&self.name, "listing.json")
        }
    }

    /// Whether it is named as a kept artifact is: by GitHub's id of it.
    fn is_artifact(&self) -> bool {
        self.is_directory && self.name.parse::<u64>().is_ok()
    }

    /// When the day this is the records of began, where it is one's.
    fn midnight(&self) -> Option<OffsetDateTime> {
        let day = format_description!("[year]-[month]-[day]");
        let date = Date::parse(&self.name, day).ok()?;
        Some(date.midnight().assume_utc())
    }
}

/// What is in `directory`, by name: nothing where it is not a directory, or not there.
fn entries(directory: &Path) -> Result<Vec<Entry>> {
    let listed = std::fs::read_dir(directory).and_then(|entries| {
        entries
            .map(|entry| {
                let entry = entry?;
                Ok(Entry {
                    name: entry.file_name().to_string_lossy().into_owned(),
                    path: entry.path(),
                    is_directory: entry.file_type()?.is_dir(),
                })
            })
            .collect::<io::Result<Vec<_>>>()
    });
    match listed {
        Ok(mut entries) => {
            entries.sort_by(|one, other| one.name.cmp(&other.name));
            Ok(entries)
        }
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(Vec::new())
        }
        Err(error) => Err(error::at("list", directory)(error)),
    }
}

/// The directories in `directory`, by name: none where it is a link to one.
fn directories(directory: &Path) -> Result<Vec<Entry>> {
    if directory.is_symlink() {
        return Ok(Vec::new());
    }
    let mut entries = entries(directory)?;
    entries.retain(|entry| entry.is_directory);
    Ok(entries)
}

/// Whether the `day` that began at `begins` holds anything a compaction would do.
fn has_work(day: &Entry, begins: OffsetDateTime, now: OffsetDateTime) -> bool {
    let is_compressible = |hour: u8| {
        is_old(begins + Duration::hours(hour.into()), now)
            && is_file(&day.path.join(format!("{hour:02}.jsonl"))).unwrap_or(false)
    };
    is_spent(begins, now) || (0..24).any(is_compressible)
}

/// Deletes a file, or a directory and all it holds, where there is one.
fn remove(path: &Path) -> Result<()> {
    let removed = match std::fs::symlink_metadata(path) {
        Ok(found) if found.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(error) => Err(error),
    };
    match removed {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            Err(error::at("delete", path)(error))
        }
        _ => Ok(()),
    }
}

/// When this store was last compacted, and when a recording process last started a compaction
/// that has not finished: `compaction.json`.
#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    compacted_at: Option<Stamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    started_at: Option<Stamp>,
}

/// A moment as the store's files write one.
#[derive(Debug, Clone, Copy)]
struct Stamp(OffsetDateTime);

impl Stamp {
    /// Whether it is under `age` ago. A time to come says nothing: a clock was wrong.
    fn is_within(self, age: Duration, now: OffsetDateTime) -> bool {
        (Duration::ZERO..age).contains(&(now - self.0))
    }
}

impl Serialize for Stamp {
    fn serialize<S: Serializer>(&self, to: S) -> std::result::Result<S::Ok, S::Error> {
        to.serialize_str(&ids::stamp(self.0))
    }
}

impl<'de> Deserialize<'de> for Stamp {
    fn deserialize<D: Deserializer<'de>>(from: D) -> std::result::Result<Self, D::Error> {
        OffsetDateTime::parse(&String::deserialize(from)?, &Rfc3339)
            .map(Self)
            .map_err(serde::de::Error::custom)
    }
}

impl State {
    /// What `root` holds. A file this build cannot read says nothing, and is replaced.
    fn of(root: &Path) -> Self {
        std::fs::read_to_string(root.join(STATE))
            .ok()
            .and_then(|text| serde_json::from_str::<Self>(&text).ok())
            .filter(|state| state.schema_version == SCHEMA_VERSION)
            .unwrap_or_default()
    }

    fn keep(&self, root: &Path) -> Result<()> {
        let text = serde_json::to_string(self)
            .map_err(|e| error::invalid(format!("cannot write {STATE}: {e}")))?;
        home::atomic_write(&root.join(STATE), &format!("{text}\n"))
    }

    /// Whether the store at `root` is to be compacted now. One that never was is, once it holds
    /// an hour to compress or a day to delete.
    fn is_due(&self, root: &Path, now: OffsetDateTime) -> bool {
        if self
            .started_at
            .is_some_and(|at| at.is_within(STARTED_FOR, now))
        {
            return false;
        }
        match self.compacted_at {
            Some(at) => !at.is_within(DUE_AFTER, now),
            None => directories(&root.join("records")).is_ok_and(|days| {
                days.iter().any(|day| {
                    day.midnight()
                        .is_some_and(|begins| has_work(day, begins, now))
                })
            }),
        }
    }
}

/// Starts one compaction of the store this process has just recorded into, where the last is a
/// day old, and does not wait for it.
///
/// What goes wrong is nobody's to hear of, as with the record: a later request tries again.
pub(super) fn start_if_due() {
    let _ = started();
}

fn started() -> Option<()> {
    let root = std::path::absolute(onevcs_usage::root()?).ok()?;
    let now = OffsetDateTime::now_utc();
    if !State::of(&root).is_due(&root, now) {
        return None;
    }
    // A program that links this library has no `usage compact` to be run as.
    let program = std::env::current_exe()
        .ok()
        .filter(|program| program.file_stem().is_some_and(|name| name == "onevcs"))?;
    {
        // Never waited for: whoever holds it is starting one, or has finished one.
        let state_lock = root.join(STATE_LOCK);
        let _state = lock::try_exclusive_at(lock::unlinked(&state_lock).ok()?).ok()??;
        // Asked again, since another recorder may have started one before this had the lock.
        let state = State::of(&root);
        if !state.is_due(&root, now) {
            return None;
        }
        // Written first, so that a store that cannot say one was started has none started.
        State {
            schema_version: SCHEMA_VERSION,
            started_at: Some(Stamp(now)),
            ..state
        }
        .keep(&root)
        .ok()?;
    }
    let mut command = Command::new(program);
    command
        .args(["usage", "compact"])
        .env(onevcs_usage::DIR_ENV, &root)
        // Nobody's worktree: a session is not closed while a process works inside it.
        .current_dir(&root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // What ends this process, or the group it is in, is not to end that one.
    git::detach_process_group(&mut command);
    command.spawn().ok().map(drop)
}
