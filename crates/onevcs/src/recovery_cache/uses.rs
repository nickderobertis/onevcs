//! Which stored answers each piece of a read's work used, and which of them its last
//! position used and this one does not.
//!
//! The uses record is stated in `docs/contract.md`, and nowhere else. Every failure in
//! here costs a later read time and never changes an answer, so none is reported.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::native_answers::Answered;
use crate::git;

/// The shape of a uses record.
pub(super) const VERSION: u32 = 1;

/// The public read a piece of work is done for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Reader {
    Recovery,
    Landing,
    Session,
    Holders,
    Sweep,
}

impl Reader {
    fn word(self) -> &'static str {
        match self {
            Reader::Recovery => "recovery",
            Reader::Landing => "landing",
            Reader::Session => "session",
            Reader::Holders => "holders",
            Reader::Sweep => "sweep",
        }
    }
}

/// What a piece of work found of the branch it was about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Found {
    /// The branch landed, or holds nothing beyond its base.
    Finished,
    /// Anything else, an undecided branch and one landed in part included.
    Unfinished,
    /// Nothing: other work of this read about the same position may say.
    Unsaid,
}

impl Found {
    pub(crate) fn finished(is: bool) -> Self {
        if is {
            Found::Finished
        } else {
            Found::Unfinished
        }
    }
}

// llmlint: ignore-block[invalid_states_unrepresentable] a stored document's fields, which
// the contract fixes as strings: `read` holds each to its shape before anything uses it.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    pub(super) version: u32,
    pub(super) reader: String,
    pub(super) checkout: PathBuf,
    pub(super) about: String,
    pub(super) against: String,
    pub(super) entries: BTreeSet<String>,
}
// llmlint: ignore-end[invalid_states_unrepresentable]

impl Record {
    /// A record's bytes, where they are this build's shape and name only files an entry
    /// could be: what they name is deleted, so a damaged record must not reach further.
    pub(super) fn read(bytes: &[u8]) -> Option<Self> {
        let record: Record = serde_json::from_slice(bytes).ok()?;
        (record.version == VERSION
            && record.checkout.is_absolute()
            && names_a_position(&record.about)
            && git::ObjectId::parse(&record.against).is_some()
            && record.entries.iter().all(|name| is_entry_name(name)))
        .then_some(record)
    }
}

fn names_a_position(about: &str) -> bool {
    about.starts_with("refs/") || git::ObjectId::parse(about).is_some()
}

fn is_entry_name(name: &str) -> bool {
    name.strip_suffix(".json").is_some_and(|key| {
        key.len() == 64
            && key
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    })
}

struct Work {
    reader: Reader,
    checkout: PathBuf,
    about: Option<String>,
    against: Option<String>,
    used: BTreeSet<String>,
    /// The entries of `used` this work wrote, each with its answer where it is short.
    stored: BTreeMap<String, Option<Answered>>,
    /// Whether the record is left alone where this work used no entry.
    only_if_used: bool,
    /// `None` until the work ends, and for work an error ended.
    found: Option<Found>,
}

#[derive(Default)]
struct Reading {
    reader: Option<Reader>,
    open: Option<Work>,
    ended: Vec<Work>,
}

thread_local! {
    static READING: RefCell<Reading> = RefCell::new(Reading::default());
}

/// Run `read` for `reader`, and settle the records of the work it did. Nothing is
/// settled before then, so that an entry a finished branch used is spared where any
/// other work of the read used it.
pub(super) fn within<T>(reader: Option<Reader>, read: impl FnOnce() -> T) -> T {
    struct Outer(Option<Reading>);
    impl Drop for Outer {
        fn drop(&mut self) {
            if let Some(outer) = self.0.take() {
                READING.with(|reading| *reading.borrow_mut() = outer);
            }
        }
    }
    // A scope opened inside a piece of work is part of that work.
    let nested = READING.with(|reading| reading.borrow().open.is_some());
    if nested {
        return read();
    }
    let outer = READING.with(|reading| {
        let mut reading = reading.borrow_mut();
        let reader = reader.or(reading.reader);
        std::mem::replace(
            &mut *reading,
            Reading {
                reader,
                ..Reading::default()
            },
        )
    });
    let _outer = Outer(Some(outer));
    let answer = read();
    let ended = READING.with(|reading| std::mem::take(&mut reading.borrow_mut().ended));
    settle(&ended);
    answer
}

/// One piece of a read's work, from [`begin`] until it is ended. Dropped without being
/// ended, it is work an error ended: no record names what it used.
#[must_use]
pub(crate) struct Working {
    /// Whether this is the work being recorded: work begun inside other work is part
    /// of it.
    recorded: bool,
}

/// Begin the work a read does about the branch tip `about`, a commit or a ref at one, in
/// `checkout`, compared with the base commit `against`.
pub(crate) fn begin(checkout: &Path, about: &str, against: &str) -> Working {
    begin_about(checkout, commit(checkout, about), against)
}

/// Begin the work a read does about a base of `checkout` itself: what it gained, and
/// where it stands.
pub(crate) fn begin_base(checkout: &Path, base: &str, against: &str) -> Working {
    let name = match crate::native_refs::raw_tip(checkout, &format!("refs/remotes/origin/{base}")) {
        Some(Some(_)) => format!("refs/remotes/origin/{base}"),
        _ => format!("refs/heads/{base}"),
    };
    begin_about(checkout, Some(name), against)
}

fn begin_about(checkout: &Path, about: Option<String>, against: &str) -> Working {
    let recorded = READING.with(|reading| {
        let mut reading = reading.borrow_mut();
        let (None, Some(reader)) = (&reading.open, reading.reader) else {
            return false;
        };
        reading.open = Some(Work {
            reader,
            checkout: checkout.to_owned(),
            about,
            against: None,
            used: BTreeSet::new(),
            stored: BTreeMap::new(),
            only_if_used: false,
            found: None,
        });
        true
    });
    let working = Working { recorded };
    working.compare_with(against);
    working
}

/// The commit a checkout has under `name`, which is one already or is a ref.
fn commit(checkout: &Path, name: &str) -> Option<String> {
    match git::ObjectId::parse(name) {
        Some(id) => Some(id.as_str().to_owned()),
        None => crate::native_refs::tip(checkout, name).flatten(),
    }
}

impl Working {
    /// The base commit this work turned out to be compared with, where it was begun
    /// before that was known.
    pub(crate) fn compare_with(&self, against: &str) {
        self.with(|work| work.against = commit(&work.checkout, against));
    }

    /// Leave the record alone where this work uses no entry: for work that answered
    /// from something a read recorded elsewhere, and so says nothing of its entries.
    pub(crate) fn only_if_used(&self) {
        self.with(|work| work.only_if_used = true);
    }

    pub(crate) fn end(self, found: Found) {
        self.with(|work| work.found = Some(found));
    }

    fn with(&self, change: impl FnOnce(&mut Work)) {
        if !self.recorded {
            return;
        }
        // Taken out while it changes: resolving a ref may itself use the cache.
        let open = READING.with(|reading| reading.borrow_mut().open.take());
        if let Some(mut work) = open {
            change(&mut work);
            READING.with(|reading| reading.borrow_mut().open = Some(work));
        }
    }
}

impl Drop for Working {
    fn drop(&mut self) {
        if self.recorded {
            READING.with(|reading| {
                let mut reading = reading.borrow_mut();
                if let Some(work) = reading.open.take() {
                    reading.ended.push(work);
                }
            });
        }
    }
}

/// Note that the work under way was answered from the entry `name`.
pub(super) fn reused(name: &str) {
    with_open(|work| {
        work.used.insert(name.to_owned());
    });
}

/// Whether an answer stored now would be named by a record. One made by a public read
/// outside any piece of its work would not, so it is not stored.
pub(super) fn would_be_named() -> bool {
    READING.with(|reading| {
        let reading = reading.borrow();
        reading.open.is_some() || reading.reader.is_none()
    })
}

/// Note that the work under way stored the entry `name`.
pub(super) fn stored(name: &str, answered: Option<Answered>) {
    with_open(|work| {
        work.used.insert(name.to_owned());
        work.stored.insert(name.to_owned(), answered);
    });
}

fn with_open(note: impl FnOnce(&mut Work)) {
    READING.with(|reading| {
        if let Some(work) = reading.borrow_mut().open.as_mut() {
            note(work);
        }
    });
}

/// Write the records of a read's ended work, and delete what they no longer name.
fn settle(ended: &[Work]) {
    if ended.is_empty() {
        return;
    }
    let Some(root) = super::directory() else {
        return;
    };
    let mut positions: BTreeMap<(Reader, &Path, &str), Vec<&Work>> = BTreeMap::new();
    let mut unnamed: BTreeSet<&String> = BTreeSet::new();
    for work in ended {
        match (work.found, work.position()) {
            (Some(_), Some((about, _))) => positions
                .entry((work.reader, &work.checkout, about))
                .or_default()
                .push(work),
            // Ended by an error, or about nothing a record can name.
            _ => unnamed.extend(work.stored.keys()),
        }
    }
    let (finished, going): (Vec<_>, Vec<_>) = positions.into_iter().partition(|(_, works)| {
        let found = |one| works.iter().any(|work| work.found == Some(one));
        found(Found::Finished) && !found(Found::Unfinished)
    });
    let spared: BTreeSet<&String> = going
        .iter()
        .flat_map(|(_, works)| works.iter().flat_map(|work| &work.used))
        .collect();
    for ((reader, checkout, about), works) in finished {
        let path = path_of(&root, reader, checkout, about);
        drop_finished(&root, &path, &works, &spared);
    }
    for ((reader, checkout, about), works) in going {
        let path = path_of(&root, reader, checkout, about);
        record(&root, &path, (reader, checkout, about), &works, &spared);
    }
    delete_entries(&root, unnamed, &spared);
}

impl Work {
    fn position(&self) -> Option<(&str, &str)> {
        Some((self.about.as_deref()?, self.against.as_deref()?))
    }
}

/// Leave no record of a finished branch, and nothing it used but what is `spared`.
///
/// The record goes last, so one stopped part way still names what is left. This process
/// keeps the short answers it worked out here in memory: one that asks about the branch again
/// and again, as a view re-rendering a review round does, works them out once.
fn drop_finished(root: &Path, path: &Path, works: &[&Work], spared: &BTreeSet<&String>) {
    let before = read_record(path);
    let used = works.iter().flat_map(|work| &work.used);
    let named = before.iter().flat_map(|(record, _)| &record.entries);
    for work in works {
        for answered in work.stored.values().flatten() {
            super::native_answers::keep(answered.clone());
        }
    }
    delete_entries(root, used.chain(named), spared);
    if before.is_some() {
        let _ = std::fs::remove_file(path);
    }
}

/// Bring one position's record up to what this read used there, and delete what only its
/// last base position used.
fn record(
    root: &Path,
    path: &Path,
    (reader, checkout, about): (Reader, &Path, &str),
    works: &[&Work],
    spared: &BTreeSet<&String>,
) {
    if works
        .iter()
        .all(|work| work.only_if_used && work.used.is_empty())
    {
        return;
    }
    // The last, because work that only lists a branch is begun before the base its own
    // session recorded is known.
    let Some((_, against)) = works.last().and_then(|work| work.position()) else {
        return;
    };
    let before = read_record(path);
    let mut now = Record {
        version: VERSION,
        reader: reader.word().to_owned(),
        checkout: checkout.to_owned(),
        about: about.to_owned(),
        against: against.to_owned(),
        entries: works.iter().flat_map(|work| work.used.clone()).collect(),
    };
    let mut superseded = BTreeSet::new();
    if let Some((before, modified)) = before {
        if before.against == now.against {
            now.entries.extend(before.entries.iter().cloned());
            if before == now {
                return super::used(path, modified);
            }
        } else {
            superseded = before.entries;
        }
    }
    if now.entries.is_empty() {
        if !superseded.is_empty() {
            delete_entries(root, &superseded, spared);
            let _ = std::fs::remove_file(path);
        }
        return;
    }
    write(path, &now);
    superseded.retain(|name| !now.entries.contains(name));
    delete_entries(root, &superseded, spared);
}

/// A record and when it was last used, where there is one this build reads.
fn read_record(path: &Path) -> Option<(Record, Option<std::time::SystemTime>)> {
    let (bytes, modified) = super::opened(path)?;
    Some((Record::read(&bytes)?, modified))
}

fn delete_entries<'a>(
    root: &Path,
    names: impl IntoIterator<Item = &'a String>,
    spared: &BTreeSet<&String>,
) {
    for name in names {
        if !spared.contains(name) {
            let _ = std::fs::remove_file(root.join("git").join(name));
        }
    }
}

fn write(path: &Path, record: &Record) {
    let Some(name) = path.file_stem() else { return };
    if let Ok(bytes) = serde_json::to_vec(record) {
        super::replace(path, &name.to_string_lossy(), &bytes);
    }
}

fn path_of(root: &Path, reader: Reader, checkout: &Path, about: &str) -> PathBuf {
    let name = crate::ids::digest(&format!(
        "{}\0{}\0{about}",
        reader.word(),
        checkout.to_string_lossy()
    ));
    root.join("uses").join(format!("{name}.json"))
}
