//! In-process answers to the immutable reads a recovery report asks most often.
//!
//! Each argument shape here is one whose whole output git derives from the objects
//! it names, and is answered only inside a context [`crate::recovery_cache`] has
//! already accepted: an ordinary SHA-1 repository with no graft, replacement or
//! shallow boundary, no configuration outside the admitted categories and no `GIT_*`
//! override. Inside that, the answer is computed from the same objects git would
//! read, spelled byte for byte as git spells it — and wherever a shape could be
//! answered more than one way (a range with a merge in it, several best merge
//! bases, a message in another encoding) or a read fails, nothing is answered here
//! and git is asked, so every refusal and every unusual answer stays git's own.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::git::{Ended, ObjectId, Output};

/// Whether `args` is one of the shapes read here.
pub(crate) fn reads(args: &[&str]) -> bool {
    Shape::of(args).is_some()
}

/// The count of objects, not read already by this read, at which one answer here is
/// declined: an answer is made here only where it reads fewer than this.
///
/// What a real host's checkouts make expensive is size — a count over a long history,
/// a listing of two large trees — and those are the reads a stored proof answers in
/// a fraction of the time. So an answer that reaches this limit is not made here at
/// all, and is left to the proofs and to git.
const OBJECT_LIMIT: usize = 512;

thread_local! {
    static UNSPENT: std::cell::Cell<usize> = const { std::cell::Cell::new(usize::MAX) };
    /// What each object a repository handle of this read was asked about is, by the
    /// handle — which lives until the read ends, when this is forgotten with it.
    static KINDS: std::cell::RefCell<std::collections::HashMap<(usize, git2::Oid), git2::ObjectType>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
    /// Named objects whose complete bytes this read has already held to their id.
    static VERIFIED: std::cell::RefCell<std::collections::HashSet<(usize, git2::Oid)>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
}

/// Verify a named object's content once per handle in this read, as headers are
/// read once in KINDS. No result outlives the handle or the read that owns it.
pub(crate) fn verify(repository: &git2::Repository, id: git2::Oid) -> Option<()> {
    let remembering = crate::recovery_cache::enabled();
    let handle = (git2::Binding::raw(repository) as usize, id);
    if remembering && VERIFIED.with(|verified| verified.borrow().contains(&handle)) {
        return Some(());
    }
    let odb = repository.odb().ok()?;
    let object = odb.read(id).ok()?;
    if git2::Oid::hash_object(object.kind(), object.data()).ok()? != id {
        return None;
    }
    if remembering {
        VERIFIED.with(|verified| verified.borrow_mut().insert(handle));
    }
    Some(())
}

/// Count one object read for the answer being made, or decline once its allowance is
/// spent.
fn spend() -> Option<()> {
    UNSPENT.with(|unspent| {
        let left = unspent.get();
        (left > 0).then(|| unspent.set(left - 1))
    })
}

/// The answer git would give to `args`, where this is one of the shapes read here.
pub(crate) fn answer(args: &[&str], repo: &Path, borrowing: Option<&Path>) -> Option<Output> {
    let shape = Shape::of(args)?;
    UNSPENT.with(|unspent| unspent.set(OBJECT_LIMIT));
    let answered = within_allowance(&shape, repo, borrowing);
    let spent = UNSPENT.with(|unspent| unspent.replace(usize::MAX)) == 0;
    answered.filter(|_| !spent)
}

fn within_allowance(shape: &Shape<'_>, repo: &Path, borrowing: Option<&Path>) -> Option<Output> {
    let view = graph::View::of(repo, borrowing);
    if let Some(answered) = shape.walked(&view) {
        return Some(answered);
    }
    if UNSPENT.with(std::cell::Cell::get) == 0 {
        return None;
    }
    // A count or a range the graph above declined is a walk of a long history, which
    // libgit2 would make in full each time; its proof, where one is stored, is the
    // cheaper answer, so those are left to the proofs and to git. A declined merge
    // base goes there too: libgit2 may overlook the missing parent that declined it.
    if matches!(
        shape,
        Shape::MergeBase(..) | Shape::Count(..) | Shape::Listed(..) | Shape::Messages(..)
    ) {
        return None;
    }
    crate::native_refs::with_objects_holding(repo, borrowing, &shape.named(), |repository| {
        shape.answer(repository)
    })
}

/// Whether `ancestor` is an ancestor of `descendant` (or is it), as git's
/// `merge-base --is-ancestor` decides, where the walk can be made here.
pub(crate) fn is_ancestor(
    repo: &Path,
    borrowing: Option<&Path>,
    ancestor: git2::Oid,
    descendant: git2::Oid,
) -> Option<bool> {
    graph::View::of(repo, borrowing).is_ancestor(ancestor, descendant)
}

/// `Some` where merging `from` into `into` is plainly a merge that changes nothing, and
/// `None` everywhere else, which says nothing of what git's merge would do.
///
/// Plain is: the two forked from exactly one commit, neither has taken a path away since,
/// and `into` has the very entry `from` has — its mode and its object — at every path
/// `from` changed. With no path gone from either side there is nothing a rename could
/// start from, so git's merge reads no file and takes each path by its entry: the one both
/// sides have, or the one only `into` changed. Every tree either side changed is read, so
/// a tree git's merge would stop at is never passed over as unchanged.
pub(crate) fn plainly_holds(
    repo: &Path,
    borrowing: Option<&Path>,
    into: git2::Oid,
    from: git2::Oid,
) -> Option<()> {
    let fork = graph::View::of(repo, borrowing).merge_base(into, from)?;
    UNSPENT.with(|unspent| unspent.set(OBJECT_LIMIT));
    let held = crate::native_refs::with_objects_holding(
        repo,
        borrowing,
        &[fork, into, from],
        |repository| {
            let tree = |id| tree_of(repository, id).map(Some);
            holds_changes(repository, tree(fork)?, tree(from)?, tree(into)?)
        },
    );
    let spent = UNSPENT.with(|unspent| unspent.replace(usize::MAX)) == 0;
    held.filter(|()| !spent)
}

/// [`plainly_holds`], of one directory as each of the three commits has it.
fn holds_changes(
    repository: &git2::Repository,
    fork: Option<git2::Oid>,
    from: Option<git2::Oid>,
    into: Option<git2::Oid>,
) -> Option<()> {
    if fork == from && from == into {
        return Some(());
    }
    let read = |id: Option<git2::Oid>| {
        id.map_or_else(
            || Some(Entries::new()),
            |id| entries(repository, id, |entry| entry.filemode_raw()),
        )
    };
    let (fork, from, into) = (read(fork)?, read(from)?, read(into)?);
    let names: BTreeSet<&Vec<u8>> = fork.keys().chain(from.keys()).chain(into.keys()).collect();
    for name in names {
        let (was, is, held) = (fork.get(name), from.get(name), into.get(name));
        let gone = |side: Option<&(git2::Oid, i32)>| was.is_some() && side.is_none();
        if gone(is) || gone(held) {
            return None;
        }
        let trees: Vec<bool> = [was, is, held]
            .into_iter()
            .flatten()
            .map(|(_, mode)| *mode == TREE)
            .collect();
        if trees.iter().all(|tree| *tree) {
            let tree = |entry: Option<&(git2::Oid, i32)>| entry.map(|(id, _)| *id);
            holds_changes(repository, tree(was), tree(is), tree(held))?;
        } else if trees.contains(&true) || (is != was && held != is) {
            // A file that became a directory, or the other way round, is a path gone.
            return None;
        }
    }
    Some(())
}

/// Of the commits reachable from `tips`, those no commit in `hidden` or `also` reaches:
/// what `git rev-list TIPS --not HIDDEN ALSO` prints, as a set.
///
/// The commits `hidden` reaches — a checkout's origin tips, thousands of them on a busy
/// host, which git parses every one of on each walk — are kept between reads in
/// `$ONEVCS_HOME/cache/reach-v1/`, with the tips they were taken from. Which commits a
/// commit reaches is a fact of its id, so a kept set stands for those tips whatever the
/// store; a later read walks down from each tip added since, stopping at the kept set,
/// and keeps it where every tip taken away is one the added tips still reach — so the
/// set is exactly what the tips reach now. Anything else — a tip taken away whose commits
/// may no longer be reached, a set past [`REACHED_LIMIT`], a commit this view cannot
/// read — is git's walk to make, as before.
pub(crate) fn unreached(
    repo: &Path,
    borrowing: Option<&Path>,
    tips: &[git2::Oid],
    hidden: &BTreeSet<git2::Oid>,
    also: &[git2::Oid],
) -> Option<std::collections::HashSet<git2::Oid>> {
    let view = graph::View::of(repo, borrowing);
    let reached = reach::kept(&view, repo, borrowing, hidden)?;
    let (beyond, _) = reach::walk(&view, also.iter().copied(), &reached)?;
    let mut printed = std::collections::HashSet::new();
    let mut pending: Vec<git2::Oid> = tips.to_vec();
    while let Some(next) = pending.pop() {
        if reached.contains(&next) || beyond.contains(&next) || !printed.insert(next) {
            continue;
        }
        pending.extend(view.commit(next)?.parents.iter().copied());
        if printed.len() > REACHED_LIMIT {
            return None;
        }
    }
    Some(printed)
}

/// The most commits [`unreached`] keeps or walks: past it, git's own walk, which stops
/// where its exclusions meet, is the cheaper one.
// llmlint: ignore[changed_behavior_has_e2e] a cost bound whose only effect is to leave the
// walk to git, which is the path every uncached read the journeys compare against takes;
// reaching it takes a history of over a hundred thousand commits.
const REACHED_LIMIT: usize = 1 << 17;

/// What the origin's tips reach, kept between reads.
mod reach {
    use std::collections::{BTreeSet, HashSet};
    use std::path::{Path, PathBuf};

    use sha2::{Digest, Sha256};

    use super::graph::View;
    use super::REACHED_LIMIT;

    /// The kept file's first bytes: one of any other shape is computed again.
    const VERSION: &[u8] = b"onevcs reach 2\n";
    /// Every commit reachable from `starts` and not in `known`, and the commits of
    /// `known` the walk met, or `None` past [`REACHED_LIMIT`] or at a commit it cannot
    /// read.
    pub(super) fn walk(
        view: &View,
        starts: impl IntoIterator<Item = git2::Oid>,
        known: &HashSet<git2::Oid>,
    ) -> Option<(HashSet<git2::Oid>, HashSet<git2::Oid>)> {
        let mut visited = HashSet::new();
        let mut met = HashSet::new();
        let mut pending: Vec<git2::Oid> = starts.into_iter().collect();
        while let Some(next) = pending.pop() {
            if known.contains(&next) {
                met.insert(next);
                continue;
            }
            if !visited.insert(next) {
                continue;
            }
            pending.extend(view.commit(next)?.parents.iter().copied());
            if visited.len() > REACHED_LIMIT {
                return None;
            }
        }
        Some((visited, met))
    }

    fn path(repo: &Path, borrowing: Option<&Path>) -> Option<PathBuf> {
        let mut digest = Sha256::new();
        digest.update(
            std::fs::canonicalize(repo)
                .ok()?
                .to_string_lossy()
                .as_bytes(),
        );
        digest.update([0]);
        if let Some(borrowing) = borrowing {
            digest.update(borrowing.to_string_lossy().as_bytes());
        }
        Some(
            crate::home::root()
                .ok()?
                .join("cache/reach-v1")
                .join(format!("{:x}", digest.finalize())),
        )
    }

    /// A kept file: its version, the count of tips, the count of reached commits, every
    /// id as its twenty bytes, and the SHA-256 of all of that last — a file cut short or
    /// altered would otherwise read as a smaller set, and a smaller set lists published
    /// branches as unpublished.
    fn read(path: &Path) -> Option<(BTreeSet<git2::Oid>, HashSet<git2::Oid>)> {
        let bytes = std::fs::read(path).ok()?;
        let (body, digest) = bytes.split_at_checked(bytes.len().checked_sub(32)?)?;
        if Sha256::digest(body).as_slice() != digest {
            return None;
        }
        let rest = body.strip_prefix(VERSION)?;
        let (counts, ids) = rest.split_at_checked(16)?;
        let count = |at: usize| {
            usize::try_from(u64::from_le_bytes(counts[at..at + 8].try_into().ok()?)).ok()
        };
        let (tips, reached_count) = (count(0)?, count(8)?);
        if ids.len() != (tips.checked_add(reached_count)?).checked_mul(20)? {
            return None;
        }
        let mut chunks = ids.chunks_exact(20).map(git2::Oid::from_bytes);
        let hidden = chunks
            .by_ref()
            .take(tips)
            .collect::<Result<BTreeSet<_>, _>>()
            .ok()?;
        let reached = chunks.collect::<Result<HashSet<_>, _>>().ok()?;
        // Every tip reaches itself, so a set without one of its own tips is not one this
        // build wrote.
        hidden
            .iter()
            .all(|tip| reached.contains(tip))
            .then_some((hidden, reached))
    }

    fn write(path: &Path, hidden: &BTreeSet<git2::Oid>, reached: &HashSet<git2::Oid>) {
        let mut bytes =
            Vec::with_capacity(VERSION.len() + 16 + (hidden.len() + reached.len()) * 20 + 32);
        bytes.extend_from_slice(VERSION);
        bytes.extend_from_slice(&(hidden.len() as u64).to_le_bytes());
        bytes.extend_from_slice(&(reached.len() as u64).to_le_bytes());
        for id in hidden.iter().chain(reached) {
            bytes.extend_from_slice(id.as_bytes());
        }
        let digest = Sha256::digest(&bytes);
        bytes.extend_from_slice(&digest);
        let Some(parent) = path.parent() else {
            return;
        };
        let _ = crate::home::ensure_dir(parent);
        let temporary = parent.join(format!(".reach.{}", crate::ids::unique()));
        if std::fs::write(&temporary, &bytes).is_ok() && std::fs::rename(&temporary, path).is_err()
        {
            let _ = std::fs::remove_file(&temporary);
        }
    }

    /// Every commit `hidden` reaches: what was kept for exactly these tips, or the kept
    /// set carried forward over the tips added since where that is exact, or walked
    /// whole.
    pub(super) fn kept(
        view: &View,
        repo: &Path,
        borrowing: Option<&Path>,
        hidden: &BTreeSet<git2::Oid>,
    ) -> Option<HashSet<git2::Oid>> {
        let path = path(repo, borrowing);
        if let Some((before, mut reached)) = path.as_deref().and_then(read) {
            if before == *hidden {
                return Some(reached);
            }
            let added = hidden.difference(&before).copied();
            if let Some((new, met)) = walk(view, added, &reached) {
                // A tip taken away is still reached only where the added tips met it; any
                // other may have been all that reached some commits, which the kept set
                // would then hold wrongly.
                if before.difference(hidden).all(|gone| met.contains(gone)) {
                    reached.extend(new);
                    if reached.len() <= REACHED_LIMIT {
                        if let Some(path) = &path {
                            write(path, hidden, &reached);
                        }
                        return Some(reached);
                    }
                    return None;
                }
            }
        }
        let (reached, _) = walk(view, hidden.iter().copied(), &HashSet::new())?;
        if let Some(path) = &path {
            write(path, hidden, &reached);
        }
        Some(reached)
    }
}

/// Forget every commit and header read within the read that is ending.
pub(crate) fn clear() {
    graph::clear();
    KINDS.with(|kinds| kinds.borrow_mut().clear());
    VERIFIED.with(|verified| verified.borrow_mut().clear());
}

/// One argument shape, with its object ids already parsed.
enum Shape<'a> {
    /// `merge-base A B`.
    MergeBase(git2::Oid, git2::Oid),
    /// `merge-base --is-ancestor A B`.
    IsAncestor(git2::Oid, git2::Oid),
    /// `rev-list --count A --not B… --`.
    Count(git2::Oid, Vec<git2::Oid>),
    /// `rev-list --reverse A..B --`.
    Listed(git2::Oid, git2::Oid),
    /// `log --reverse --format=%H%x00%B%x00%x1e A..B --`.
    Messages(git2::Oid, git2::Oid),
    /// `log --first-parent -n65 --format=%H%x00%T X --`.
    FirstParents(git2::Oid),
    /// `log -1 --format=%ct X --`.
    CommittedAt(git2::Oid),
    /// `log -1 --format=%B X --`.
    Message(git2::Oid),
    /// `rev-parse --verify X^{tree}`, `rev-parse --verify X^{commit}`,
    /// `rev-parse --verify X^1^{commit}`, or `rev-parse X^{tree} Y^{tree}`.
    Peeled(Vec<Peel>),
    /// `cat-file -e X`.
    Exists(git2::Oid),
    /// `cat-file -e X^{commit}`.
    IsCommit(git2::Oid),
    /// `diff --name-only --no-renames -z A B -- [:(literal)PATH…]`.
    Names(git2::Oid, git2::Oid, Vec<&'a [u8]>),
    /// `diff --quiet A B -- [:(literal)PATH…]`.
    Differs(git2::Oid, git2::Oid, Vec<&'a [u8]>),
}

/// One `rev-parse` revision: an object and what it is peeled to.
enum Peel {
    Tree(git2::Oid),
    Commit(git2::Oid),
    FirstParent(git2::Oid),
}

fn oid(name: &str) -> Option<git2::Oid> {
    // SHA-1 only: a context with another object format is refused before this, and
    // an id of any other length is not one this reads.
    let id = ObjectId::parse(name)?;
    (id.as_str().len() == 40)
        .then(|| git2::Oid::from_str(id.as_str()).ok())
        .flatten()
}

fn range(spec: &str) -> Option<(git2::Oid, git2::Oid)> {
    let (from, to) = spec.split_once("..")?;
    Some((oid(from)?, oid(to)?))
}

/// The paths a `:(literal)` pathspec list names, where every one of them is a plain
/// relative path: anything git could read as magic, a pattern, or an encoding it
/// might rewrite is left to git.
fn literal_paths<'a>(specs: &[&'a str]) -> Option<Vec<&'a [u8]>> {
    specs
        .iter()
        .map(|spec| {
            let path = spec.strip_prefix(":(literal)")?;
            let plain = !path.is_empty()
                && path.is_ascii()
                && !path.starts_with('/')
                && !path.ends_with('/')
                && !path.bytes().any(|byte| byte.is_ascii_control())
                && path
                    .split('/')
                    .all(|part| !part.is_empty() && part != "." && part != "..");
            plain.then_some(path.as_bytes())
        })
        .collect()
}

impl<'a> Shape<'a> {
    /// Every object the arguments name.
    fn named(&self) -> Vec<git2::Oid> {
        match self {
            Self::Count(a, hidden) => std::iter::once(*a).chain(hidden.iter().copied()).collect(),
            Self::MergeBase(a, b)
            | Self::IsAncestor(a, b)
            | Self::Listed(a, b)
            | Self::Messages(a, b)
            | Self::Names(a, b, _)
            | Self::Differs(a, b, _) => vec![*a, *b],
            Self::FirstParents(x)
            | Self::CommittedAt(x)
            | Self::Message(x)
            | Self::Exists(x)
            | Self::IsCommit(x) => vec![*x],
            Self::Peeled(revisions) => revisions
                .iter()
                .map(|revision| match revision {
                    Peel::Tree(id) | Peel::Commit(id) | Peel::FirstParent(id) => *id,
                })
                .collect(),
        }
    }

    fn of(args: &[&'a str]) -> Option<Self> {
        Some(match args {
            ["merge-base", a, b] => Self::MergeBase(oid(a)?, oid(b)?),
            ["merge-base", "--is-ancestor", a, b] => Self::IsAncestor(oid(a)?, oid(b)?),
            ["rev-list", "--count", a, "--not", hidden @ .., "--"] if !hidden.is_empty() => {
                Self::Count(
                    oid(a)?,
                    hidden.iter().map(|id| oid(id)).collect::<Option<_>>()?,
                )
            }
            ["rev-list", "--reverse", spec, "--"] => {
                let (from, to) = range(spec)?;
                Self::Listed(from, to)
            }
            ["log", "--reverse", "--format=%H%x00%B%x00%x1e", spec, "--"] => {
                let (from, to) = range(spec)?;
                Self::Messages(from, to)
            }
            ["log", "--first-parent", "-n65", "--format=%H%x00%T", x, "--"] => {
                Self::FirstParents(oid(x)?)
            }
            ["log", "-1", "--format=%ct", x, "--"] => Self::CommittedAt(oid(x)?),
            ["log", "-1", "--format=%B", x, "--"] => Self::Message(oid(x)?),
            ["rev-parse", "--verify", revision] => Self::Peeled(vec![peel(revision)?]),
            ["rev-parse", first, second]
                if first.ends_with("^{tree}") && second.ends_with("^{tree}") =>
            {
                Self::Peeled(vec![peel(first)?, peel(second)?])
            }
            ["cat-file", "-e", x] => match x.strip_suffix("^{commit}") {
                Some(x) => Self::IsCommit(oid(x)?),
                None => Self::Exists(oid(x)?),
            },
            ["diff", "--name-only", "--no-renames", "-z", a, b, "--", paths @ ..] => {
                Self::Names(oid(a)?, oid(b)?, literal_paths(paths)?)
            }
            ["diff", "--quiet", a, b, "--", paths @ ..] => {
                Self::Differs(oid(a)?, oid(b)?, literal_paths(paths)?)
            }
            _ => return None,
        })
    }

    fn answer(&self, repository: &git2::Repository) -> Option<Output> {
        match self {
            Self::MergeBase(..) => {
                // A declined graph walk goes to git: libgit2 can stop before a
                // missing ancestor that the executable's walk would report.
                None
            }
            Self::IsAncestor(a, b) => {
                let (a, b) = (commit(repository, *a)?.id(), commit(repository, *b)?.id());
                let ancestor = a == b || repository.graph_descendant_of(b, a).ok()?;
                Some(exited(if ancestor { 0 } else { 1 }, String::new()))
            }
            Self::Count(a, hidden) => {
                let mut walk = repository.revwalk().ok()?;
                walk.push(commit(repository, *a)?.id()).ok()?;
                for id in hidden {
                    walk.hide(commit(repository, *id)?.id()).ok()?;
                }
                let mut count = 0_usize;
                for listed in walk {
                    listed.ok()?;
                    count += 1;
                }
                printed(format!("{count}\n"))
            }
            Self::Listed(from, to) => {
                let chain = linear_range(repository, *from, *to)?;
                printed(
                    chain
                        .iter()
                        .rev()
                        .map(|commit| format!("{}\n", commit.id()))
                        .collect(),
                )
            }
            Self::Messages(from, to) => {
                let chain = linear_range(repository, *from, *to)?;
                let mut out = Vec::new();
                for commit in chain.iter().rev() {
                    out.extend_from_slice(commit.id().to_string().as_bytes());
                    out.push(0);
                    out.extend_from_slice(body(commit)?);
                    out.extend_from_slice(b"\0\x1e\n");
                }
                printed_text(out)
            }
            Self::FirstParents(x) => {
                let mut current = commit(repository, *x)?;
                let mut out = String::new();
                for _ in 0..65 {
                    out.push_str(&format!("{}\0{}\n", current.id(), current.tree_id()));
                    if current.parent_count() == 0 {
                        break;
                    }
                    current = current.parent(0).ok()?;
                }
                printed(out)
            }
            Self::CommittedAt(x) => printed(format!(
                "{}\n",
                commit(repository, *x)?.committer().when().seconds()
            )),
            Self::Message(x) => {
                let commit = commit(repository, *x)?;
                let mut out = body(&commit)?.to_vec();
                out.push(b'\n');
                printed_text(out)
            }
            Self::Peeled(revisions) => {
                let mut out = String::new();
                for revision in revisions {
                    let peeled = match revision {
                        Peel::Tree(id) => tree_of(repository, *id)?,
                        Peel::Commit(id) => commit(repository, *id)?.id(),
                        // A commit with no parent is git's refusal to word, not this.
                        Peel::FirstParent(id) => commit(repository, *id)?.parent_id(0).ok()?,
                    };
                    out.push_str(&format!("{peeled}\n"));
                }
                printed(out)
            }
            Self::Exists(x) => {
                repository.odb().ok()?.read_header(*x).ok()?;
                Some(exited(0, String::new()))
            }
            Self::IsCommit(x) => {
                commit(repository, *x)?;
                Some(exited(0, String::new()))
            }
            Self::Names(a, b, paths) => {
                let mut out = Vec::new();
                for path in changed(repository, *a, *b, paths)? {
                    out.extend_from_slice(&path);
                    out.push(0);
                }
                printed_text(out)
            }
            Self::Differs(a, b, paths) => {
                let differs = !changed(repository, *a, *b, paths)?.is_empty();
                Some(exited(if differs { 1 } else { 0 }, String::new()))
            }
        }
    }
}

impl Shape<'_> {
    /// The answer made over the commit graph read once per read, where this shape is
    /// a walk: the merge base, ancestry, counts, ranges and first parents a decision
    /// asks of one identity's checkouts again and again. Anything else, and any walk
    /// that cannot be made here, is answered by [`Shape::answer`].
    fn walked(&self, view: &graph::View) -> Option<Output> {
        match self {
            Self::MergeBase(a, b) => printed(format!("{}\n", view.merge_base(*a, *b)?)),
            Self::IsAncestor(a, b) => {
                let ancestor = view.is_ancestor(*a, *b)?;
                Some(exited(if ancestor { 0 } else { 1 }, String::new()))
            }
            Self::Count(a, hidden) => printed(format!("{}\n", view.count(*a, hidden)?)),
            Self::Listed(from, to) => printed(
                view.linear_range(*from, *to)?
                    .iter()
                    .rev()
                    .map(|id| format!("{id}\n"))
                    .collect(),
            ),
            Self::Messages(from, to) => {
                let mut out = Vec::new();
                for id in view.linear_range(*from, *to)?.iter().rev() {
                    out.extend_from_slice(id.to_string().as_bytes());
                    out.push(0);
                    view.with_commit(*id, |commit| {
                        out.extend_from_slice(body(commit)?);
                        Some(())
                    })?;
                    out.extend_from_slice(b"\0\x1e\n");
                }
                printed_text(out)
            }
            Self::FirstParents(x) => {
                let mut current = (*x, view.commit(*x)?);
                let mut out = String::new();
                for _ in 0..65 {
                    out.push_str(&format!("{}\0{}\n", current.0, current.1.tree));
                    let Some(parent) = current.1.parents.first().copied() else {
                        break;
                    };
                    current = (parent, view.commit(parent)?);
                }
                printed(out)
            }
            Self::CommittedAt(x) => printed(format!("{}\n", view.commit(*x)?.time)),
            Self::Peeled(revisions) => {
                let mut out = String::new();
                for revision in revisions {
                    let peeled = match revision {
                        Peel::Tree(id) => view.commit(*id)?.tree,
                        Peel::Commit(id) => {
                            view.commit(*id)?;
                            *id
                        }
                        Peel::FirstParent(id) => *view.commit(*id)?.parents.first()?,
                    };
                    out.push_str(&format!("{peeled}\n"));
                }
                printed(out)
            }
            Self::IsCommit(x) => {
                view.commit(*x)?;
                Some(exited(0, String::new()))
            }
            Self::Message(_) | Self::Exists(_) | Self::Names(..) | Self::Differs(..) => None,
        }
    }
}

/// The commit graph of one read, made once for every checkout of an identity.
///
/// A commit is its content, so what it says — its parents, its tree, its committer
/// time — is the same in every repository holding it; what differs between
/// repositories is only *whether* they hold it. So each commit is remembered with
/// the store it was read from, and lent only to repositories that read that store:
/// one read from the checkout's store every clone borrows answers for all of them,
/// and one read from a clone's own store answers for that clone alone. Every commit a
/// walk reaches is read through the repository asking, as git would read it, and a
/// commit it cannot read ends the walk so that git answers.
mod graph {
    use std::cell::RefCell;
    use std::collections::{BinaryHeap, HashMap, HashSet};
    use std::path::{Path, PathBuf};
    use std::rc::Rc;

    #[derive(Clone)]
    pub(super) struct Parsed {
        pub(super) parents: Vec<git2::Oid>,
        pub(super) tree: git2::Oid,
        pub(super) time: i64,
    }

    /// The most commits [`PARSED`] keeps: some megabytes, and more than the
    /// histories a host's warm reads walk between them.
    const PARSED_REMEMBERED: usize = 1 << 16;

    /// What every read of this process has parsed of a commit, by its id.
    ///
    /// An id names a commit's content, and its parents, tree and committer time are
    /// that content, so they are the same in every store that holds it and in every
    /// read that asks. So a later read parses none of them again — and what it still
    /// asks of the store it reads through is whether that store holds the commit now,
    /// as every read did before it, so a store that has lost one answers as it did.
    /// Nothing else about a store or a ref is kept here: refs are read afresh and the
    /// stores listed and held to their proofs on every read, as before. Emptied once it
    /// holds [`PARSED_REMEMBERED`], so it stays bounded in a long-lived process.
    static PARSED: std::sync::Mutex<Option<HashMap<git2::Oid, Parsed>>> =
        std::sync::Mutex::new(None);

    fn parsed(id: git2::Oid) -> Option<Parsed> {
        PARSED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()?
            .get(&id)
            .cloned()
    }

    fn keep_parsed(id: git2::Oid, commit: &Parsed) {
        let mut kept = PARSED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let kept = kept.get_or_insert_with(HashMap::new);
        if kept.len() >= PARSED_REMEMBERED {
            kept.clear();
        }
        kept.insert(id, commit.clone());
    }

    /// The commit `id` names as `repository` holds it: what an earlier read parsed of
    /// it where the repository holds it now, and otherwise read and parsed here.
    fn parse_in(repository: &git2::Repository, id: git2::Oid, held: bool) -> Option<Parsed> {
        if held {
            if let Some(known) = parsed(id) {
                return Some(known);
            }
        }
        let commit = super::commit_only(repository, id)?;
        let read = Parsed {
            parents: commit.parent_ids().collect(),
            tree: commit.tree_id(),
            time: commit.committer().when().seconds(),
        };
        keep_parsed(id, &read);
        Some(read)
    }

    /// Where a remembered commit was read: a store any borrower of it may use, or
    /// one repository's whole view.
    #[derive(Clone, PartialEq, Eq, Hash)]
    enum Source {
        Store(PathBuf),
        Repository(PathBuf, Option<PathBuf>),
    }

    type Ancestors = Rc<HashSet<git2::Oid>>;

    /// The longest history listed whole to exclude it from a walk.
    const ANCESTRY: usize = 4096;

    /// What this read remembers of the commits one source was read through.
    #[derive(Default)]
    struct Remembered {
        commits: RefCell<HashMap<git2::Oid, Rc<Parsed>>>,
        ancestors: RefCell<HashMap<git2::Oid, Option<Ancestors>>>,
    }

    thread_local! {
        /// Each source's memory, which a [`View`] takes hold of once when it is made,
        /// so that a walk asking for one commit after another asks by its id alone.
        static SOURCES: RefCell<HashMap<Source, Rc<Remembered>>> = RefCell::new(HashMap::new());
    }

    pub(super) fn clear() {
        SOURCES.with(|sources| sources.borrow_mut().clear());
    }

    fn remembered(source: Source) -> Rc<Remembered> {
        SOURCES.with(|sources| sources.borrow_mut().entry(source).or_default().clone())
    }

    const PARENT1: u8 = 1;
    const PARENT2: u8 = 2;
    const STALE: u8 = 4;
    const RESULT: u8 = 8;

    /// One repository, and the stores it borrows.
    pub(super) struct View {
        at: PathBuf,
        borrowing: Option<PathBuf>,
        shared: Vec<PathBuf>,
        /// What is remembered of each store in `shared`, in the same order.
        shared_remembered: Vec<Rc<Remembered>>,
        /// What is remembered of this repository's whole view.
        own: Rc<Remembered>,
    }

    impl View {
        pub(super) fn of(at: &Path, borrowing: Option<&Path>) -> Self {
            let borrowing = crate::native_refs::beyond_alternates(at, borrowing);
            let shared = crate::native_refs::borrowed(at, borrowing);
            Self {
                at: at.to_owned(),
                borrowing: borrowing.map(Path::to_owned),
                shared_remembered: shared
                    .iter()
                    .map(|store| remembered(Source::Store(store.clone())))
                    .collect(),
                own: remembered(Source::Repository(
                    at.to_owned(),
                    borrowing.map(Path::to_owned),
                )),
                shared,
            }
        }

        /// `read` asked of the commit through the store holding it, where one this
        /// repository borrows does, and otherwise through the repository itself.
        pub(super) fn with_commit<T>(
            &self,
            id: git2::Oid,
            read: impl FnOnce(&git2::Commit<'_>) -> Option<T>,
        ) -> Option<T> {
            let mut read = Some(read);
            for store in &self.shared {
                let held = crate::native_refs::with_store(store, |repository| {
                    let held = repository
                        .odb()
                        .ok()?
                        .exists_ext(id, git2::OdbLookupFlags::NO_REFRESH);
                    held.then(|| {
                        super::commit_only(repository, id).and_then(|commit| read.take()?(&commit))
                    })
                });
                if let Some(answer) = held {
                    return answer;
                }
            }
            crate::native_refs::with_objects(&self.at, self.borrowing.as_deref(), |repository| {
                read.take()?(&super::commit_only(repository, id)?)
            })
        }

        /// The commit's parents, tree and committer time.
        pub(super) fn commit(&self, id: git2::Oid) -> Option<Rc<Parsed>> {
            let remembered = self
                .shared_remembered
                .iter()
                .chain([&self.own])
                .find_map(|source| source.commits.borrow().get(&id).cloned());
            if remembered.is_some() {
                return remembered;
            }
            super::spend()?;
            for (store, remembered) in self.shared.iter().zip(&self.shared_remembered) {
                let read = crate::native_refs::with_store(store, |repository| {
                    repository
                        .odb()
                        .ok()?
                        .exists_ext(id, git2::OdbLookupFlags::NO_REFRESH)
                        .then(|| parse_in(repository, id, true))
                });
                if let Some(read) = read {
                    let parsed = Rc::new(read?);
                    remembered.commits.borrow_mut().insert(id, parsed.clone());
                    return Some(parsed);
                }
            }
            let parsed = Rc::new(crate::native_refs::with_objects(
                &self.at,
                self.borrowing.as_deref(),
                |repository| {
                    let held = repository.odb().ok()?.exists(id);
                    parse_in(repository, id, held)
                },
            )?);
            self.own.commits.borrow_mut().insert(id, parsed.clone());
            Some(parsed)
        }

        /// Git's paint down to the common ancestors of `one` and `two`: every commit
        /// reached from each side carries that side's mark, a commit carrying both is
        /// a candidate, and its ancestors are stale. Which order the walk takes
        /// changes how far it goes and never which commits end up marked.
        fn paint(
            &self,
            one: git2::Oid,
            two: git2::Oid,
        ) -> Option<(HashMap<git2::Oid, u8>, Vec<git2::Oid>)> {
            let mut flags: HashMap<git2::Oid, u8> = HashMap::new();
            let mut queue: BinaryHeap<(i64, std::cmp::Reverse<u64>, git2::Oid)> = BinaryHeap::new();
            let mut enqueued = HashSet::new();
            let mut oldest_nonstale = None;
            let mut pushed = 0_u64;
            let mut push = |queue: &mut BinaryHeap<_>,
                            enqueued: &mut HashSet<_>,
                            oldest: &mut Option<(i64, git2::Oid)>,
                            id: git2::Oid,
                            time: i64,
                            stale: bool| {
                if !enqueued.insert(id) {
                    return;
                }
                queue.push((time, std::cmp::Reverse(pushed), id));
                pushed += 1;
                if !stale && oldest.is_none_or(|(when, _)| time <= when) {
                    *oldest = Some((time, id));
                }
            };
            flags.insert(one, PARENT1);
            push(
                &mut queue,
                &mut enqueued,
                &mut oldest_nonstale,
                one,
                self.commit(one)?.time,
                false,
            );
            *flags.entry(two).or_insert(0) |= PARENT2;
            push(
                &mut queue,
                &mut enqueued,
                &mut oldest_nonstale,
                two,
                self.commit(two)?.time,
                false,
            );
            let mut results = Vec::new();
            while oldest_nonstale.is_some() {
                let Some((_, _, id)) = queue.pop() else {
                    break;
                };
                // Git's queue remembers its oldest nonstale entry even if later
                // painting makes it stale. Stopping as soon as all current flags
                // are stale can skip a missing parent Git 2.55 still reads.
                if oldest_nonstale.is_some_and(|(_, oldest)| oldest == id) {
                    oldest_nonstale = None;
                }
                enqueued.remove(&id);
                let held = flags.get(&id).copied().unwrap_or(0);
                let mut marks = held & (PARENT1 | PARENT2 | STALE);
                if marks == PARENT1 | PARENT2 {
                    if held & RESULT == 0 {
                        flags.insert(id, held | RESULT);
                        results.push(id);
                    }
                    marks |= STALE;
                }
                for parent in self.commit(id)?.parents.clone() {
                    let carried = flags.get(&parent).copied().unwrap_or(0);
                    if carried & marks == marks {
                        continue;
                    }
                    let time = self.commit(parent)?.time;
                    flags.insert(parent, carried | marks);
                    push(
                        &mut queue,
                        &mut enqueued,
                        &mut oldest_nonstale,
                        parent,
                        time,
                        marks & STALE != 0,
                    );
                }
            }
            Some((flags, results))
        }

        /// The one best common ancestor, where there is exactly one.
        ///
        /// Each best common ancestor is reached from both sides along commits nothing
        /// common lies below, so it is marked and never stale; and every other common
        /// commit lies below it. So where one unstale candidate remains, it is the only
        /// best one, whatever order the walk took — and where more remain, git's own
        /// reduction answers.
        pub(super) fn merge_base(&self, a: git2::Oid, b: git2::Oid) -> Option<git2::Oid> {
            if a == b {
                self.commit(a)?;
                return Some(a);
            }
            let (flags, results) = self.paint(a, b)?;
            match results
                .into_iter()
                .filter(|id| flags.get(id).is_some_and(|flag| flag & STALE == 0))
                .collect::<Vec<_>>()
                .as_slice()
            {
                [only] => Some(*only),
                _ => None,
            }
        }

        /// Whether `ancestor` is reached from `descendant`, which is the side's mark
        /// the paint leaves on it: the commits between the two are below nothing common,
        /// so the walk cannot stop before it gets there.
        pub(super) fn is_ancestor(
            &self,
            ancestor: git2::Oid,
            descendant: git2::Oid,
        ) -> Option<bool> {
            if ancestor == descendant {
                self.commit(ancestor)?;
                return Some(true);
            }
            let (flags, _) = self.paint(ancestor, descendant)?;
            Some(flags.get(&ancestor).is_some_and(|flag| flag & PARENT2 != 0))
        }

        /// Every ancestor of `id`, itself included.
        ///
        /// Only a history of at most [`ANCESTRY`] commits is listed here — the whole of
        /// one is what an exclusion takes — and a longer one is left to libgit2's own
        /// walk, which stops where the exclusions meet; which it is is remembered.
        fn ancestors(&self, id: git2::Oid) -> Option<Ancestors> {
            if let Some(known) = self.own.ancestors.borrow().get(&id).cloned() {
                return known;
            }
            let mut seen = HashSet::from([id]);
            let mut pending = vec![id];
            let listed = loop {
                let Some(next) = pending.pop() else {
                    break Some(Rc::new(seen));
                };
                let Some(parsed) = self.commit(next) else {
                    break None;
                };
                for parent in parsed.parents.iter().copied() {
                    if seen.insert(parent) {
                        pending.push(parent);
                    }
                }
                if seen.len() > ANCESTRY {
                    break None;
                }
            };
            self.own.ancestors.borrow_mut().insert(id, listed.clone());
            listed
        }

        /// The commits reachable from `to` and from none of `from`.
        fn only(&self, to: git2::Oid, from: &[git2::Oid]) -> Option<HashSet<git2::Oid>> {
            let excluded = from
                .iter()
                .map(|id| self.ancestors(*id))
                .collect::<Option<Vec<_>>>()?;
            let mut members = HashSet::new();
            let mut pending = vec![to];
            while let Some(next) = pending.pop() {
                if excluded.iter().any(|set| set.contains(&next)) || !members.insert(next) {
                    continue;
                }
                pending.extend(self.commit(next)?.parents.iter().copied());
            }
            Some(members)
        }

        /// `rev-list --count a --not hidden…`.
        pub(super) fn count(&self, a: git2::Oid, hidden: &[git2::Oid]) -> Option<usize> {
            self.commit(a)?;
            Some(self.only(a, hidden)?.len())
        }

        /// `from..to` newest first, where every commit in it has at most one parent:
        /// the one order git's date walk can take over a single line of history.
        pub(super) fn linear_range(
            &self,
            from: git2::Oid,
            to: git2::Oid,
        ) -> Option<Vec<git2::Oid>> {
            self.commit(from)?;
            let members = self.only(to, &[from])?;
            let mut chain = Vec::with_capacity(members.len());
            let mut next = Some(to);
            while let Some(id) = next.filter(|id| members.contains(id)) {
                let parsed = self.commit(id)?;
                if parsed.parents.len() > 1 || chain.len() >= members.len() {
                    return None;
                }
                chain.push(id);
                next = parsed.parents.first().copied();
            }
            (chain.len() == members.len()).then_some(chain)
        }
    }
}

fn peel(revision: &str) -> Option<Peel> {
    if let Some(id) = revision.strip_suffix("^1^{commit}") {
        return Some(Peel::FirstParent(oid(id)?));
    }
    if let Some(id) = revision.strip_suffix("^{commit}") {
        return Some(Peel::Commit(oid(id)?));
    }
    Some(Peel::Tree(oid(revision.strip_suffix("^{tree}")?)?))
}

/// The commit an id names, peeling an annotated tag the way git's revision parser
/// does; anything that is not one is git's to refuse.
fn commit(repository: &git2::Repository, id: git2::Oid) -> Option<git2::Commit<'_>> {
    // Asked of the header first, so that what is read whole is a commit or a tag and
    // never a blob: no blob is read in process.
    match kind(repository, id)? {
        git2::ObjectType::Commit => repository.find_commit(id).ok(),
        git2::ObjectType::Tag => commit(repository, repository.find_tag(id).ok()?.target_id()),
        _ => None,
    }
}

/// What `%B` prints: every byte of the message after the header, as stored — where
/// the commit declares no encoding git would convert it from, and carries no byte
/// git's string handling would stop at.
fn body<'c>(commit: &'c git2::Commit<'_>) -> Option<&'c [u8]> {
    if !matches!(commit.message_encoding(), Ok(None)) {
        return None;
    }
    let raw = commit.message_raw_bytes();
    (!raw.is_empty() && !raw.contains(&0)).then_some(raw)
}

/// `from..to` newest first, where every commit in it has at most one parent.
///
/// Git's order over a range is a walk by commit date, and it is only certain to be
/// this one where the range is a single line of history: each commit's parent is
/// then the only commit the walk can reach next. A range with a merge in it, or one
/// whose commits do not form that line, is answered by git.
fn linear_range(
    repository: &git2::Repository,
    from: git2::Oid,
    to: git2::Oid,
) -> Option<Vec<git2::Commit<'_>>> {
    let (from, to) = (commit(repository, from)?.id(), commit(repository, to)?.id());
    let mut walk = repository.revwalk().ok()?;
    walk.push(to).ok()?;
    walk.hide(from).ok()?;
    let mut members = BTreeSet::new();
    for listed in walk {
        members.insert(listed.ok()?);
    }
    let mut chain = Vec::with_capacity(members.len());
    let mut next = Some(to);
    while let Some(id) = next.filter(|id| members.contains(id)) {
        let current = repository.find_commit(id).ok()?;
        if current.parent_count() > 1 {
            return None;
        }
        next = current.parent_id(0).ok();
        chain.push(current);
    }
    (chain.len() == members.len()).then_some(chain)
}

/// The paths two trees differ at, in git's order, narrowed to the literal paths
/// given: a path is named where it is one of them or lies beneath one.
///
/// Compared entry by entry, which is what a tree-to-tree diff without renames is:
/// an entry whose id and mode both match is the same, a tree is descended into, and
/// every other difference names its path — a file that became a tree, and a tree that
/// became a file, name the file and every path under the tree. Only trees are read,
/// never a blob, which is what lets a store be read here once its trees and commits
/// are proved whole.
fn changed(
    repository: &git2::Repository,
    a: git2::Oid,
    b: git2::Oid,
    paths: &[&[u8]],
) -> Option<BTreeSet<Vec<u8>>> {
    let (a, b) = (tree_of(repository, a)?, tree_of(repository, b)?);
    let mut names = BTreeSet::new();
    differ(repository, Some(a), Some(b), &mut Vec::new(), &mut names)?;
    names.retain(|path: &Vec<u8>| {
        paths.is_empty()
            || paths.iter().any(|spec| {
                path.as_slice() == *spec
                    || (path.starts_with(spec) && path.get(spec.len()) == Some(&b'/'))
            })
    });
    Some(names)
}

/// A tree entry's mode for a tree.
const TREE: i32 = 0o040_000;

/// One tree's entries by name: each id and mode.
type Entries = BTreeMap<Vec<u8>, (git2::Oid, i32)>;

/// What one tree holds, read whole, each entry's mode as `mode` tells it.
fn entries(
    repository: &git2::Repository,
    id: git2::Oid,
    mode: fn(&git2::TreeEntry<'_>) -> i32,
) -> Option<Entries> {
    spend()?;
    let tree = repository.find_tree(id).ok()?;
    Some(
        tree.iter()
            .map(|entry| (entry.name_bytes().to_vec(), (entry.id(), mode(&entry))))
            .collect(),
    )
}

/// Every path under `prefix` at which the trees `old` and `new` differ.
fn differ(
    repository: &git2::Repository,
    old: Option<git2::Oid>,
    new: Option<git2::Oid>,
    prefix: &mut Vec<u8>,
    names: &mut BTreeSet<Vec<u8>>,
) -> Option<()> {
    if old == new {
        return Some(());
    }
    let entries = |id: Option<git2::Oid>| {
        id.map_or_else(
            || Some(Entries::new()),
            |id| entries(repository, id, |entry| entry.filemode()),
        )
    };
    let (before, after) = (entries(old)?, entries(new)?);
    let mut named: BTreeSet<&Vec<u8>> = before.keys().collect();
    named.extend(after.keys());
    let tree = |entry: Option<&(git2::Oid, i32)>| {
        entry.and_then(|(id, mode)| (*mode == TREE).then_some(*id))
    };
    let file = |entry: Option<&(git2::Oid, i32)>| entry.is_some_and(|(_, mode)| *mode != TREE);
    for name in named {
        let (was, is) = (before.get(name), after.get(name));
        if was == is {
            continue;
        }
        let length = prefix.len();
        prefix.extend_from_slice(name);
        if file(was) || file(is) {
            names.insert(prefix.clone());
        }
        if tree(was).is_some() || tree(is).is_some() {
            prefix.push(b'/');
            differ(repository, tree(was), tree(is), prefix, names)?;
        }
        prefix.truncate(length);
    }
    Some(())
}

/// What an object is, read from its header alone.
///
/// Read once per handle within a read: an object's header is part of the content its
/// id names, so it says the same every time it is asked — and libgit2, which keeps
/// every object it parsed, keeps no header it read, so a commit asked about by every
/// tier of every branch was its file opened and inflated again each time.
fn kind(repository: &git2::Repository, id: git2::Oid) -> Option<git2::ObjectType> {
    let remembering = crate::recovery_cache::enabled();
    let handle = (git2::Binding::raw(repository) as usize, id);
    if remembering {
        if let Some(known) = KINDS.with(|kinds| kinds.borrow().get(&handle).copied()) {
            return Some(known);
        }
    }
    let read = repository.odb().ok()?.read_header(id).ok()?.1;
    if remembering {
        KINDS.with(|kinds| kinds.borrow_mut().insert(handle, read));
    }
    Some(read)
}

/// The commit `id` names where it is one, asked of its header before it is read
/// whole, so that no blob is ever read in process.
fn commit_only(repository: &git2::Repository, id: git2::Oid) -> Option<git2::Commit<'_>> {
    (kind(repository, id)? == git2::ObjectType::Commit)
        .then(|| repository.find_commit(id).ok())
        .flatten()
}

/// The tree a commit, a tree or a tag of one names, reading no blob.
fn tree_of(repository: &git2::Repository, id: git2::Oid) -> Option<git2::Oid> {
    match kind(repository, id)? {
        git2::ObjectType::Tree => Some(id),
        git2::ObjectType::Commit => Some(repository.find_commit(id).ok()?.tree_id()),
        git2::ObjectType::Tag => tree_of(repository, repository.find_tag(id).ok()?.target_id()),
        _ => None,
    }
}

fn exited(status: i32, stdout: String) -> Output {
    Output {
        status,
        ended: Ended::Code(status),
        stdout,
        stderr: String::new(),
        read_failures: Vec::new(),
    }
}

fn printed(stdout: String) -> Option<Output> {
    Some(exited(0, stdout))
}

/// The answer as text; where it is not text there is no answer here, and git is
/// asked instead, so a caller meets exactly what git's own bytes make of it.
fn printed_text(stdout: Vec<u8>) -> Option<Output> {
    String::from_utf8(stdout)
        .ok()
        .map(|stdout| exited(0, stdout))
}
