//! What each stream names — change requests, landed commits, branches — kept beside the
//! branch index, so a question by address or commit opens only the streams that answer it.
//!
//! A stream names its change request and its landed commit long after it has named its
//! branch, and the streams directory says nothing of an append. So every ask holds **every**
//! stream to all five parts of the identity it was read under ([`Stamp`]): one `stat` a
//! stream and no read, and a stream that differs is read again, whole, before anything is
//! answered. One read within the filesystem's timestamp granularity of its last write is
//! read again at the next ask, and so is one read with a gap. What is named nowhere is
//! therefore unknown only after that comparison.
//!
//! The document (`cache/recoverable/v1/streams-addresses.json`) is this build's own: no
//! earlier one opens it. Missing, torn or of another shape, it is rebuilt from the streams.
//! It decides only *which* streams are read; what one says is always taken from the stream.
//!
//! It also keeps, for the decision record, a digest of what each stream said
//! ([`Names::said`]) and which of that record's stream documents already agree with them
//! ([`Streams::agreed`]), so a host-wide recovery read opens neither.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use super::{taken_stream, Listing, Recorded};
use crate::error::Result;
use crate::remembered::{self, Stamp, Tally};
use crate::workspace::Record;
use crate::{home, ids};

/// The shape of the document, and of what is read out of a stream into it.
const VERSION: u32 = 1;

/// How many changed streams are worth writing the document for: fewer cost the next
/// process less to read again than this one to write it.
const UNWRITTEN: usize = 16;

// llmlint: ignore-block[invalid_states_unrepresentable] these are keys, matched for equality
// (a commit, by its beginning) against what a reader asks for and never interpreted: which
// streams a read of every stream would find is decided by the text a stream holds, so a value
// that is no branch, address or commit has to be found by exactly that text too. What is done
// with a match is read out of the stream again, through the checks its own kind meets.
/// What one stream names, held to the file it was read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Names {
    /// The identity it first named, if any.
    pub(crate) identity: Option<String>,
    /// The branch it first named, if any.
    pub(crate) branch: Option<String>,
    /// Every other branch its records can answer for.
    others: Vec<String>,
    /// The branch it records putting on its origin without publishing it.
    preserved: Option<String>,
    /// The change requests it records opening.
    changes: Vec<String>,
    /// The commits it records a landing at.
    landings: Vec<String>,
    /// A digest of everything a recovery read takes from it, as the decision record
    /// fingerprints one.
    pub(crate) said: String,
}

impl Names {
    fn of(record: &Recorded) -> Self {
        let mut others: BTreeSet<String> = record.branches().into_iter().collect();
        if let Some(first) = &record.branch {
            others.remove(first);
        }
        let proofs = || record.proofs.values();
        Names {
            identity: record.identity.clone(),
            branch: record.branch.clone(),
            others: others.into_iter().collect(),
            preserved: record
                .on_origin
                .as_ref()
                .map(|stamped| stamped.value.branch.to_string()),
            changes: proofs()
                .filter_map(|proofs| Some(proofs.opened.as_ref()?.value.url.clone()))
                .collect(),
            landings: proofs()
                .filter_map(|proofs| Some(proofs.landing.as_ref()?.value.commit.as_str().into()))
                .collect(),
            said: crate::decisions::fingerprint(record),
        }
    }

    fn branches(&self) -> impl Iterator<Item = &String> {
        self.branch.iter().chain(&self.others)
    }
}

/// A row of the document: the stream, its stamp, its identity's place in the document's
/// list, and the rest of its [`Names`] in their own order.
type Row = (
    String,
    Stamp,
    Option<usize>,
    Option<String>,
    Vec<String>,
    Option<String>,
    Vec<String>,
    Vec<String>,
    String,
);

#[derive(Serialize, Deserialize)]
struct Document {
    version: u32,
    directory: PathBuf,
    identities: Vec<String>,
    streams: Vec<Row>,
    agreed: BTreeMap<String, Stamp>,
}

/// Every stream this host holds and what it names, as one ask found them.
#[derive(Default)]
pub(crate) struct Streams {
    directory: PathBuf,
    /// The streams whose file is settled and was read whole.
    known: HashMap<String, (Stamp, Names)>,
    /// The ones nothing may stand for, read by this ask.
    fresh: BTreeMap<String, (Arc<Recorded>, Names)>,
    /// What this ask could not read, in the order a read of every stream says it.
    notes: Vec<String>,
    listing: Option<Listing>,
    /// The decision record's stream documents, by directory name, that hold exactly what
    /// the streams of their identity said, each held to its own stamp.
    agreed: BTreeMap<String, Stamp>,
    /// How much of this the document on disk does not hold.
    unwritten: usize,
}

/// What a question is asked about: any stream that answers for one of these is read.
#[derive(Debug, Default)]
pub(crate) struct About {
    /// The addresses of change requests.
    pub(crate) changes: BTreeSet<String>,
    /// Landed commits, or the beginnings of some, in lower case.
    pub(crate) commits: BTreeSet<String>,
    /// Branches, whichever repository has them.
    pub(crate) branches: BTreeSet<String>,
}
// llmlint: ignore-end[invalid_states_unrepresentable]

static KEPT: Mutex<Option<Streams>> = Mutex::new(None);

fn document_path() -> Result<PathBuf> {
    Ok(home::root()?.join("cache/recoverable/v1/streams-addresses.json"))
}

/// Ask `read` of every stream this host holds, as each stands now.
pub(crate) fn with<T>(read: impl FnOnce(&mut Streams) -> Result<T>) -> Result<T> {
    let directory = home::streams_dir()?;
    let mut kept = KEPT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // Taken out while it is used, so a read that ends part way leaves nothing half made.
    let mut streams = kept
        .take()
        .filter(|streams| streams.directory == directory)
        .unwrap_or_else(|| Streams::stored(&directory));
    streams.refresh();
    let answer = read(&mut streams)?;
    streams.settle(&mut kept);
    Ok(answer)
}

/// Every stream as each stands now, for a read that asks about them for as long as it
/// runs: another ask of this process meanwhile starts from the document instead of waiting.
pub(crate) fn taken() -> Result<Streams> {
    let directory = home::streams_dir()?;
    let held = KEPT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    let mut streams = held
        .filter(|streams| streams.directory == directory)
        .unwrap_or_else(|| Streams::stored(&directory));
    streams.refresh();
    Ok(streams)
}

impl Streams {
    /// Give back what [`taken`] took, for the next ask of this process and the next process.
    pub(crate) fn give_back(self) {
        self.settle(
            &mut KEPT
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
    }

    fn settle(mut self, kept: &mut Option<Streams>) {
        // A directory that could not be listed says nothing of the streams it holds.
        if !self.listed_whole() {
            return;
        }
        if self.unwritten >= UNWRITTEN {
            self.store();
        }
        *kept = Some(self);
    }

    fn empty(directory: &Path) -> Self {
        Streams {
            directory: directory.to_owned(),
            ..Streams::default()
        }
    }

    /// What an earlier process left, or nothing where there is no whole document of this
    /// shape about this directory.
    fn stored(directory: &Path) -> Self {
        let found = document_path().ok().and_then(|path| {
            let raw = std::fs::read_to_string(path).ok()?;
            let (digest, body) = raw.split_once('\n')?;
            (ids::digest(body) == digest)
                .then(|| serde_json::from_str::<Document>(body).ok())
                .flatten()
                .filter(|found| found.version == VERSION && found.directory == directory)
        });
        let Some(found) = found else {
            return Self::empty(directory);
        };
        let mut streams = Self::empty(directory);
        streams.agreed = found.agreed;
        for (token, stamp, identity, branch, others, preserved, changes, landings, said) in
            found.streams
        {
            let identity = match identity.map(|at| found.identities.get(at).cloned()) {
                // A row naming an identity the document does not list is no document.
                Some(None) => return Self::empty(directory),
                Some(named) => named,
                None => None,
            };
            let names = Names {
                identity,
                branch,
                others,
                preserved,
                changes,
                landings,
                said,
            };
            streams.known.insert(token, (stamp, names));
        }
        streams
    }

    /// Leave what is known for the next process. Best effort: a document that could not be
    /// written costs the next read its time, never its answer.
    fn store(&mut self) {
        self.unwritten = 0;
        let mut identities: BTreeMap<&str, usize> = BTreeMap::new();
        for (_, names) in self.known.values() {
            if let Some(identity) = &names.identity {
                let next = identities.len();
                identities.entry(identity).or_insert(next);
            }
        }
        let mut listed = vec![String::new(); identities.len()];
        for (identity, at) in &identities {
            listed[*at] = (*identity).to_owned();
        }
        let mut tokens: Vec<&String> = self.known.keys().collect();
        tokens.sort_unstable();
        let document = Document {
            version: VERSION,
            directory: self.directory.clone(),
            streams: tokens
                .into_iter()
                .map(|token| {
                    let (stamp, names) = &self.known[token];
                    (
                        token.clone(),
                        *stamp,
                        names.identity.as_deref().map(|named| identities[named]),
                        names.branch.clone(),
                        names.others.clone(),
                        names.preserved.clone(),
                        names.changes.clone(),
                        names.landings.clone(),
                        names.said.clone(),
                    )
                })
                .collect(),
            identities: listed,
            agreed: self.agreed.clone(),
        };
        let (Ok(path), Ok(body)) = (document_path(), serde_json::to_string(&document)) else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = home::ensure_dir(parent);
        }
        let _ = home::atomic_write(&path, &format!("{}\n{body}", ids::digest(&body)));
    }

    /// Hold every stream to its file, and read again each one that is not the file it was.
    fn refresh(&mut self) {
        self.fresh.clear();
        self.notes.clear();
        let now = remembered::now();
        let listed = super::listed_tokens(&self.directory, &mut self.notes);
        self.listing = Some(listed.listing);
        let stamps =
            crate::vcs::concurrently_on(8, &listed.tokens, |token| Stamp::of(&self.path(token)));
        let mut changed: Vec<(String, Option<Stamp>)> = Vec::new();
        let mut standing = 0;
        for (token, stamp) in listed.tokens.iter().zip(stamps) {
            match self.known.get(token) {
                Some((known, _)) if Some(*known) == stamp => standing += 1,
                _ => changed.push((token.clone(), stamp)),
            }
        }
        if standing + changed.len() != listed.tokens.len() || standing != self.known.len() {
            let held: BTreeSet<&String> = listed.tokens.iter().collect();
            let gone: Vec<String> = self
                .known
                .keys()
                .filter(|token| !held.contains(token))
                .cloned()
                .collect();
            for token in gone {
                self.forget(&token);
            }
        }
        // Each was stamped before it is read here, so a write in between differs next time.
        let read = crate::vcs::concurrently(&changed, |(token, _)| {
            let mut notes = Vec::new();
            let record = taken_stream(&self.directory, token, &mut Tally::default(), &mut notes);
            (record, notes)
        });
        for ((token, stamp), (record, notes)) in changed.into_iter().zip(read) {
            self.notes.extend(notes);
            let names = Names::of(&record);
            let before = self.known.get(&token).map(|(_, names)| names);
            if before.is_none_or(|before| {
                (&before.identity, &before.said) != (&names.identity, &names.said)
            }) {
                self.forget(&token);
                self.disagree(names.identity.as_deref());
            }
            match stamp.filter(|stamp| !record.gaps && stamp.settled(now)) {
                Some(stamp) => {
                    self.known.insert(token, (stamp, names));
                    self.unwritten += 1;
                }
                None => {
                    self.forget(&token);
                    self.fresh.insert(token, (record, names));
                }
            }
        }
    }

    fn path(&self, token: &str) -> PathBuf {
        self.directory.join(format!("{token}.ndjson"))
    }

    fn forget(&mut self, token: &str) {
        if let Some((_, names)) = self.known.remove(token) {
            self.disagree(names.identity.as_deref());
            self.unwritten += 1;
        }
    }

    /// A stream of this identity says something its decision record was not written from.
    fn disagree(&mut self, identity: Option<&str>) {
        self.agreed
            .remove(&ids::digest(identity.unwrap_or_default()));
    }

    /// Whether the directory was listed whole.
    pub(crate) fn listed_whole(&self) -> bool {
        self.listing == Some(Listing::Whole)
    }

    /// What this ask could not read, said as a read of every stream says it.
    pub(crate) fn notes(&self) -> &[String] {
        &self.notes
    }

    /// Every stream and what it names, in no order.
    pub(crate) fn names(&self) -> impl Iterator<Item = (&String, &Names)> {
        self.known
            .iter()
            .map(|(token, (_, names))| (token, names))
            .chain(self.fresh.iter().map(|(token, (_, names))| (token, names)))
    }

    /// The streams nothing may stand for, which this ask read.
    pub(crate) fn unsettled(&self) -> impl Iterator<Item = (&String, &Names)> {
        self.fresh.iter().map(|(token, (_, names))| (token, names))
    }

    /// Whether the decision record's stream document in `directory` still holds what its
    /// identity's streams said.
    pub(crate) fn agrees(&self, directory: &str, document: Option<Stamp>) -> bool {
        document.is_some() && self.agreed.get(directory).copied() == document
    }

    /// Keep that it does, where its stamp is one a later write cannot share.
    pub(crate) fn agree(&mut self, directory: String, document: Stamp) {
        if self.agreed.insert(directory, document) != Some(document) {
            // Worth the document at once: without it the next process reads that one whole.
            self.unwritten += UNWRITTEN;
        }
    }

    /// The branches of `identity` its streams record putting on origin unpublished.
    pub(crate) fn preserved<'s>(&'s self, identity: &'s str) -> impl Iterator<Item = &'s String> {
        self.names()
            .filter(move |(_, names)| names.identity.as_deref() == Some(identity))
            .filter_map(|(_, names)| names.preserved.as_ref())
    }

    /// Every stream that can answer about `about`, in token order, each read from its file.
    ///
    /// A stream naming an address or a commit brings the other streams of its branch with
    /// it: whose the work is, and what became of it, is often another stream's to say.
    ///
    /// `sessions` are this host's records: a session's stream is one of its branch's by its
    /// name alone, whatever it says.
    pub(crate) fn about(&self, about: &About, sessions: &[Record]) -> Vec<Arc<Recorded>> {
        let mut branches: BTreeSet<&str> = about.branches.iter().map(String::as_str).collect();
        let mut tokens: BTreeSet<&String> = BTreeSet::new();
        if !about.changes.is_empty() || !about.commits.is_empty() {
            for (token, names) in self.names() {
                let answers = names.changes.iter().any(|url| about.changes.contains(url))
                    || names
                        .landings
                        .iter()
                        .any(|landed| about.commits.iter().any(|asked| landed.starts_with(asked)));
                if answers {
                    tokens.insert(token);
                    branches.extend(names.branches().map(String::as_str));
                }
            }
        }
        let named = super::named_for(&branches, sessions);
        // A stream that could not say whose it is leaves every answer unsure, so it is
        // handed over to say so.
        let unsure = |token: &String, names: &Names| {
            (names.identity.is_none() || names.branch.is_none())
                && self.fresh.get(token).is_some_and(|(read, _)| read.gaps)
        };
        for (token, names) in self.names() {
            if named.contains(token)
                || unsure(token, names)
                || names
                    .branches()
                    .any(|named| branches.contains(named.as_str()))
            {
                tokens.insert(token);
            }
        }
        self.read(tokens.into_iter())
    }

    /// Every stream, for a question that cannot be narrowed.
    pub(crate) fn every(&self) -> Vec<Arc<Recorded>> {
        let tokens: BTreeSet<&String> = self.names().map(|(token, _)| token).collect();
        self.read(tokens.into_iter())
    }

    fn read<'t>(&self, tokens: impl Iterator<Item = &'t String>) -> Vec<Arc<Recorded>> {
        let tokens: Vec<&String> = tokens.collect();
        crate::vcs::concurrently_on(8, &tokens, |token| match self.fresh.get(*token) {
            Some((record, _)) => record.clone(),
            None => taken_stream(
                &self.directory,
                token,
                &mut Tally::default(),
                &mut Vec::new(),
            ),
        })
    }
}
