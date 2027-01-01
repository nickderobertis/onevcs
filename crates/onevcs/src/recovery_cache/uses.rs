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
use crate::git::{self, ObjectId};

/// The shape of a uses record.
pub(super) const VERSION: u32 = 1;

/// The public read a piece of work is done for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) enum Reader {
    Recovery,
    Landing,
    Session,
    Holders,
    Sweep,
}

impl Reader {
    const ALL: [Reader; 5] = [
        Reader::Recovery,
        Reader::Landing,
        Reader::Session,
        Reader::Holders,
        Reader::Sweep,
    ];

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

impl TryFrom<String> for Reader {
    type Error = String;

    fn try_from(word: String) -> Result<Self, Self::Error> {
        Reader::ALL
            .into_iter()
            .find(|reader| reader.word() == word)
            .ok_or_else(|| format!("{word:?} is no read this build makes"))
    }
}

impl From<Reader> for String {
    fn from(reader: Reader) -> Self {
        reader.word().to_owned()
    }
}

/// What a piece of work is about.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub(super) enum About {
    /// A branch, by the commit its tip is at.
    Tip(ObjectId),
    /// A base, by its full ref name.
    Base(String),
}

impl TryFrom<String> for About {
    type Error = String;

    fn try_from(about: String) -> Result<Self, Self::Error> {
        if let Some(tip) = ObjectId::parse(&about) {
            return Ok(About::Tip(tip));
        }
        if about.starts_with("refs/") && git::plainly_a_ref_name(&about) {
            return Ok(About::Base(about));
        }
        Err(format!("{about:?} is neither a commit nor a full ref name"))
    }
}

impl From<About> for String {
    fn from(about: About) -> Self {
        about.as_str().to_owned()
    }
}

impl About {
    pub(super) fn as_str(&self) -> &str {
        match self {
            About::Tip(tip) => tip.as_str(),
            About::Base(name) => name,
        }
    }
}

/// The name of a file in `git/`: an entry's key, which is a digest, and its suffix. What a
/// record names is deleted, so a damaged one must not be able to name anything else.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) struct EntryName(String);

impl TryFrom<String> for EntryName {
    type Error = String;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        let is_one = name.strip_suffix(".json").is_some_and(|key| {
            key.len() == 64
                && key
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        });
        is_one
            .then_some(EntryName(name))
            .ok_or_else(|| "an entry is named by its key".to_owned())
    }
}

impl From<EntryName> for String {
    fn from(name: EntryName) -> Self {
        name.0
    }
}

impl EntryName {
    /// The name of the entry stored under `key`, one of this crate's digests.
    pub(super) fn of(key: &str) -> Self {
        EntryName(format!("{key}.json"))
    }

    pub(super) fn within(&self, root: &Path) -> PathBuf {
        root.join("git").join(&self.0)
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

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    pub(super) version: u32,
    pub(super) reader: Reader,
    pub(super) checkout: PathBuf,
    pub(super) about: About,
    pub(super) against: ObjectId,
    pub(super) entries: BTreeSet<EntryName>,
}

impl Record {
    /// A record's bytes, where they are this build's shape.
    pub(super) fn read(bytes: &[u8]) -> Option<Self> {
        let record: Record = serde_json::from_slice(bytes).ok()?;
        (record.version == VERSION && record.checkout.is_absolute()).then_some(record)
    }
}

struct Work {
    reader: Reader,
    checkout: PathBuf,
    about: Option<About>,
    against: Option<ObjectId>,
    used: BTreeSet<EntryName>,
    /// The entries of `used` this work wrote, each with its answer where it is short.
    stored: BTreeMap<EntryName, Option<Answered>>,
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
    begin_about(checkout, commit(checkout, about).map(About::Tip), against)
}

/// Begin the work a read does about a base of `checkout` itself: what it gained, and
/// where it stands.
pub(crate) fn begin_base(checkout: &Path, base: &str, against: &str) -> Working {
    let name = match crate::native_refs::raw_tip(checkout, &format!("refs/remotes/origin/{base}")) {
        Some(Some(_)) => format!("refs/remotes/origin/{base}"),
        _ => format!("refs/heads/{base}"),
    };
    begin_about(checkout, About::try_from(name).ok(), against)
}

fn begin_about(checkout: &Path, about: Option<About>, against: &str) -> Working {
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
fn commit(checkout: &Path, name: &str) -> Option<ObjectId> {
    ObjectId::parse(name)
        .or_else(|| ObjectId::parse(&crate::native_refs::tip(checkout, name).flatten()?))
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
pub(super) fn reused(name: &EntryName) {
    with_open(|work| {
        work.used.insert(name.clone());
    });
}

/// Whether an answer may be stored now. One a public read makes outside any piece of its
/// work may not, since no record would name it; outside a public read nothing is recorded,
/// and an answer is stored as it always was.
pub(super) fn may_store() -> bool {
    READING.with(|reading| {
        let reading = reading.borrow();
        reading.open.is_some() || reading.reader.is_none()
    })
}

/// Note that the work under way stored the entry `name`.
pub(super) fn stored(name: &EntryName, answered: Option<Answered>) {
    with_open(|work| {
        work.used.insert(name.clone());
        work.stored.insert(name.clone(), answered);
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
    let mut positions: BTreeMap<(Reader, &Path, &About), Vec<&Work>> = BTreeMap::new();
    let mut unnamed: BTreeSet<&EntryName> = BTreeSet::new();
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
    // A branch answered from what an earlier read recorded used nothing here, and its own
    // record still names what it uses. Read only where a finished branch has something to
    // drop, which is the one time it matters.
    let dropping = finished.iter().any(|((reader, checkout, about), works)| {
        works.iter().any(|work| !work.used.is_empty())
            || path_of(&root, *reader, checkout, about).exists()
    });
    let standing: Vec<Record> = going
        .iter()
        .filter(|(_, works)| dropping && answered_from_a_record(works))
        .filter_map(|((reader, checkout, about), _)| {
            read_record(&path_of(&root, *reader, checkout, about))
        })
        .map(|(record, _)| record)
        .collect();
    let spared: BTreeSet<&EntryName> = going
        .iter()
        .flat_map(|(_, works)| works.iter().flat_map(|work| &work.used))
        .chain(standing.iter().flat_map(|record| &record.entries))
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

/// Whether all of this work was answered from something a read recorded elsewhere.
fn answered_from_a_record(works: &[&Work]) -> bool {
    works
        .iter()
        .all(|work| work.only_if_used && work.used.is_empty())
}

impl Work {
    fn position(&self) -> Option<(&About, &ObjectId)> {
        Some((self.about.as_ref()?, self.against.as_ref()?))
    }
}

/// Leave no record of a finished branch, and nothing it used but what is `spared`.
///
/// The record goes last, so one stopped part way still names what is left. This process
/// keeps the short answers it worked out here in memory: one that asks about the branch again
/// and again, as a view re-rendering a review round does, works them out once.
fn drop_finished(root: &Path, path: &Path, works: &[&Work], spared: &BTreeSet<&EntryName>) {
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
    (reader, checkout, about): (Reader, &Path, &About),
    works: &[&Work],
    spared: &BTreeSet<&EntryName>,
) {
    if answered_from_a_record(works) {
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
        reader,
        checkout: checkout.to_owned(),
        about: about.clone(),
        against: against.clone(),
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
    names: impl IntoIterator<Item = &'a EntryName>,
    spared: &BTreeSet<&EntryName>,
) {
    for name in names {
        if !spared.contains(name) {
            let _ = std::fs::remove_file(name.within(root));
        }
    }
}

fn write(path: &Path, record: &Record) {
    let Some(name) = path.file_stem() else { return };
    if let Ok(bytes) = serde_json::to_vec(record) {
        super::replace(path, &name.to_string_lossy(), &bytes);
    }
}

fn path_of(root: &Path, reader: Reader, checkout: &Path, about: &About) -> PathBuf {
    let name = crate::ids::digest(&format!(
        "{}\0{}\0{}",
        reader.word(),
        checkout.to_string_lossy(),
        about.as_str()
    ));
    root.join("uses").join(format!("{name}.json"))
}
