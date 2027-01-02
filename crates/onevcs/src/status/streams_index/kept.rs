//! The branch index, held in the process.
//!
//! What a process that asks again and again — a host listing, an idle driver — takes its
//! streams from: the document [`relist`](super::relist) writes, read once, and afterwards
//! checked at each ask by one listing of the streams directory. Four things keep it true.
//!
//! - **A stream's first identity and branch never change**, because a stream is only
//!   appended to. So a stream that has named both is looked at again only where the listing
//!   shows another file in its place, or the same file rewritten rather than grown.
//! - **A stream that has not named both, or was read with a gap, is checked at every ask.**
//!   An append moves no directory, so nothing else would say that it has named one since.
//! - **A stream read by name is always included by name**, whatever it named first: a
//!   branch-keyed verb of an earlier build wrote one stream for every repository that used
//!   the branch name.
//! - **What a stream says is never kept here.** Every stream handed back is taken through
//!   [`REMEMBERED`](super::super::REMEMBERED), which reads again any file that is not the
//!   one it parsed.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::super::{remembered_stream, Recorded};
use super::{
    now_in_nanoseconds, read_document, write_document, Attributed, Branch, Identity, Listed, Stamp,
    Stamps, Stream, VERSION,
};

/// More newly learned streams than this are written back for the next process: fewer cost
/// it less to read than the document costs to write.
const UNWRITTEN: usize = 64;

/// Which streams a read wants.
pub(in crate::status) enum Wanted<'w> {
    /// The ones about any of these branches, whichever repository has it.
    Branches(&'w BTreeSet<&'w str>),
    /// The ones about any of these branches of its own repository, `(identity, branch)`.
    Work(&'w BTreeSet<(&'w str, &'w str)>),
}

/// What one stream named first, as the reader read it, held to the file it was read from.
// llmlint: ignore[invalid_states_unrepresentable] the text a stream holds, matched whole and
// never interpreted, as a read of every stream matches it. One that is no identity or branch is
// kept so that it is not read again at each ask, and `write_back` converts both to the
// document's checked types, leaving such a stream out.
struct Entry {
    stamp: Stamp,
    identity: Option<String>,
    branch: Option<String>,
    /// Whether what was read of it left something out, so nothing may stand for it.
    gapped: bool,
    /// Whether the file was old enough when it was read that a later write cannot share
    /// its times.
    settled: bool,
}

impl Entry {
    /// Whether a later line, or the rest of a torn one, can still say what it is about.
    fn is_open(&self) -> bool {
        self.gapped || self.identity.is_none() || self.branch.is_none()
    }
}

struct Kept {
    directory: PathBuf,
    /// The directory as last listed, where that listing still stands for it.
    listed: Option<Listed>,
    streams: HashMap<String, Entry>,
    by_branch: HashMap<String, BTreeSet<String>>,
    open: BTreeSet<String>,
    /// How many streams this process has learned since the document was last written.
    unwritten: usize,
}

static KEPT: Mutex<Option<Kept>> = Mutex::new(None);

impl Kept {
    fn seeded(directory: &Path, root: Option<&Path>) -> Self {
        let mut kept = Kept {
            directory: directory.to_owned(),
            listed: None,
            streams: HashMap::new(),
            by_branch: HashMap::new(),
            open: BTreeSet::new(),
            unwritten: 0,
        };
        let Some(path) = root.map(|root| root.join("streams-stamps.json")) else {
            return kept;
        };
        // Asked before the document is read, so it is no later than what the document holds.
        let written = std::fs::metadata(&path)
            .map(|meta| Stamp::of(&meta).modified)
            .unwrap_or_default();
        let seed = read_document::<Stamps>(&path)
            .filter(|stamps| stamps.version == VERSION && stamps.directory == directory);
        for (token, known) in seed.into_iter().flat_map(|stamps| stamps.streams) {
            let entry = Entry {
                stamp: known.stamp,
                identity: known.identity.map(String::from),
                branch: known.branch.map(String::from),
                gapped: false,
                settled: known.stamp.settled(written),
            };
            kept.place(token.0, entry);
        }
        kept
    }

    fn place(&mut self, token: String, entry: Entry) {
        self.forget(&token);
        if let Some(branch) = &entry.branch {
            self.by_branch
                .entry(branch.clone())
                .or_default()
                .insert(token.clone());
        }
        if entry.is_open() {
            self.open.insert(token.clone());
        }
        self.streams.insert(token, entry);
    }

    fn forget(&mut self, token: &str) {
        self.open.remove(token);
        let Some(was) = self.streams.remove(token) else {
            return;
        };
        if let Some(tokens) = was
            .branch
            .as_ref()
            .and_then(|branch| self.by_branch.get_mut(branch))
        {
            tokens.remove(token);
        }
    }

    /// Bring the index up to what the directory holds now, or answer `None` where it could
    /// not be listed whole.
    fn refresh(&mut self) -> Option<()> {
        // Asked before the listing, so a directory that moves during it does not stand.
        let now = Listed::of(&std::fs::metadata(&self.directory).ok()?);
        let mut moved: BTreeSet<String> = BTreeSet::new();
        if self.listed != Some(now) {
            let settled = now.settled();
            let mut seen = HashSet::new();
            for entry in std::fs::read_dir(&self.directory).ok()? {
                let entry = entry.ok()?;
                let name = entry.file_name();
                if !name.as_encoded_bytes().ends_with(b".ndjson") {
                    continue;
                }
                let token = name.to_str()?.strip_suffix(".ndjson")?;
                let stamp = Stamp::of(&entry.metadata().ok()?);
                match self.streams.get_mut(token) {
                    Some(known) if known.stamp == stamp => {}
                    // Appended to since, which cannot change what it named first.
                    Some(known) if !known.is_open() && known.stamp.grew_to(&stamp) => {
                        known.stamp = stamp;
                    }
                    _ => {
                        moved.insert(token.to_owned());
                    }
                }
                seen.insert(token.to_owned());
            }
            let gone: Vec<String> = self
                .streams
                .keys()
                .filter(|token| !seen.contains(*token))
                .cloned()
                .collect();
            for token in gone {
                self.forget(&token);
            }
            self.listed = settled.then_some(now);
        }
        let stamp_of = |token: &str| {
            std::fs::metadata(self.directory.join(format!("{token}.ndjson")))
                .ok()
                .map(|meta| Stamp::of(&meta))
        };
        for token in &self.open {
            let entry = &self.streams[token];
            if entry.gapped || !entry.settled || stamp_of(token) != Some(entry.stamp) {
                moved.insert(token.clone());
            }
        }
        let moved: Vec<String> = moved.into_iter().collect();
        // Stamped before it is read, so what a writer adds in between is a later move.
        let read_at = now_in_nanoseconds();
        let learned = crate::vcs::concurrently(&moved, |token| {
            (stamp_of(token), remembered_stream(&self.directory, token))
        });
        for (token, (stamp, record)) in moved.into_iter().zip(learned) {
            let Some(stamp) = stamp else {
                // Gone while it was read: the directory has moved, and is listed again.
                self.forget(&token);
                self.listed = None;
                continue;
            };
            let entry = Entry {
                stamp,
                identity: record.identity.clone(),
                branch: record.branch.clone(),
                gapped: record.gaps,
                settled: stamp.settled(read_at),
            };
            self.place(token, entry);
            self.unwritten += 1;
        }
        Some(())
    }

    /// Hand what was learned to the next process, in the form every build already reads.
    fn write_back(&mut self, root: &Path) {
        if self.unwritten <= UNWRITTEN {
            return;
        }
        self.unwritten = 0;
        let streams: BTreeMap<Stream, Attributed> = self
            .streams
            .iter()
            .filter(|(_, entry)| !entry.gapped && (entry.settled || !entry.is_open()))
            .filter_map(|(token, entry)| {
                let identity = entry.identity.clone().map(Identity::try_from);
                let branch = entry.branch.clone().map(Branch::try_from);
                let attributed = Attributed {
                    stamp: entry.stamp,
                    identity: identity.transpose().ok()?,
                    branch: branch.transpose().ok()?,
                };
                Some((Stream::try_from(token.clone()).ok()?, attributed))
            })
            .collect();
        write_document(
            &root.join("streams-stamps.json"),
            &Stamps {
                version: VERSION,
                directory: self.directory.clone(),
                streams,
            },
        );
    }

    /// The names of the streams wanted, `named` among them where the directory holds one.
    fn tokens(&self, wanted: &Wanted<'_>, named: &BTreeSet<String>) -> BTreeSet<String> {
        let mut tokens: BTreeSet<String> = named
            .iter()
            .filter(|token| self.streams.contains_key(*token))
            .cloned()
            .collect();
        match wanted {
            Wanted::Branches(branches) => {
                for branch in *branches {
                    tokens.extend(self.by_branch.get(*branch).into_iter().flatten().cloned());
                }
            }
            Wanted::Work(work) => {
                for (_, branch) in *work {
                    let about = self.by_branch.get(*branch).into_iter().flatten();
                    tokens.extend(
                        about
                            .filter(|token| {
                                let identity = self.streams[*token].identity.as_deref();
                                identity.is_some_and(|identity| work.contains(&(identity, *branch)))
                            })
                            .cloned(),
                    );
                }
                // A stream that could not say whose it is leaves every reader of a
                // repository unsure, so it is handed over to say so.
                tokens.extend(
                    self.open
                        .iter()
                        .filter(|token| {
                            let entry = &self.streams[*token];
                            entry.gapped && (entry.identity.is_none() || entry.branch.is_none())
                        })
                        .cloned(),
                );
            }
        }
        tokens
    }
}

/// The streams wanted, and the ones `named`, in token order — or `None` where this index
/// cannot answer and every stream has to be read.
pub(in crate::status) fn about(
    directory: &Path,
    root: Option<&Path>,
    wanted: &Wanted<'_>,
    named: &BTreeSet<String>,
) -> Option<Vec<Arc<Recorded>>> {
    let mut held = KEPT.lock().ok()?;
    if held.as_ref().is_none_or(|kept| kept.directory != directory) {
        *held = Some(Kept::seeded(directory, root));
    }
    let kept = held.as_mut()?;
    if kept.refresh().is_none() {
        // Half a refresh is no index: the next ask starts from the document again.
        *held = None;
        return None;
    }
    if let Some(root) = root {
        kept.write_back(root);
    }
    let tokens = kept.tokens(wanted, named);
    Some(
        tokens
            .iter()
            .map(|token| remembered_stream(directory, token))
            .collect(),
    )
}
