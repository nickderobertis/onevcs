//! Read any local git repository's history, and open a throwaway checkout of it.
//!
//! Everything here takes a path to a repository and nothing else: no registration,
//! no `ONEVCS_HOME`. It reads (and a [`Snapshot`] writes) only what it is pointed at,
//! so it answers for a repository this host never registered, on a host with no
//! onevcs state at all, and leaves the state root exactly as it found it.
//!
//! One function is the exception to "reads only": [`fetch_changes`] asks `repo`'s
//! `origin` host and writes into `repo` — objects, and refs under
//! `refs/onevcs/changes/` alone. Every other function here asks no host and writes
//! nothing into the repository it is pointed at.
//!
//! ```text
//! pub mod history {
//!     /// One commit as the repository holds it.
//!     pub struct Commit {
//!         pub id: Sha,            // the full commit id
//!         pub parents: Vec<Sha>,  // in order; empty for a root commit, two or more for a merge
//!         pub summary: String,    // the subject line
//!     }
//!
//!     /// One path's change between two trees, with git's default rename detection.
//!     pub enum Change {
//!         Added { path: PathBuf },
//!         Deleted { path: PathBuf },
//!         Modified { path: PathBuf },
//!         Renamed { from: PathBuf, to: PathBuf },  // modified or not
//!         TypeChanged { path: PathBuf },           // e.g. a file became a symlink
//!     }
//!
//!     pub fn commit(repo: &Path, rev: &str) -> Result<Option<Commit>>;
//!     pub fn is_ancestor(repo: &Path, ancestor: &Sha, descendant: &Sha) -> Result<bool>;
//!     pub fn is_shallow(repo: &Path) -> Result<bool>;
//!     pub fn changes(repo: &Path, from: Option<&Sha>, to: &Sha) -> Result<Vec<Change>>;
//!     pub fn patch(repo: &Path, from: Option<&Sha>, to: &Sha) -> Result<Vec<u8>>;
//!     pub fn log(repo: &Path, from: Option<&Sha>, to: &Sha, first_parent: bool) -> Result<Vec<Commit>>;
//!     pub fn commit_facts(repo: &Path, from: Option<&Sha>, to: &Sha, first_parent: bool) -> Result<Vec<CommitFacts>>;
//!
//!     pub enum HeadRef { Branch(String), Detached }
//!     #[non_exhaustive]
//!     pub struct CheckoutState {
//!         pub identity: Option<String>,  // the normalized origin; None with no origin
//!         pub head: Sha,
//!         pub head_ref: HeadRef,
//!         pub clean: bool,               // nothing modified, staged or untracked
//!     }
//!     pub fn checkout_state(repo: &Path) -> Result<CheckoutState>;
//!
//!     pub fn worktree_root(start: &Path) -> Result<Option<PathBuf>>;
//!     pub struct WorktreeFile {
//!         pub path: PathBuf,          // relative to the root, `/`-separated as git spells it
//!         pub kind: WorktreeFileKind,
//!     }
//!     pub enum WorktreeFileKind { File, Symlink }  // a symlink is never followed, a symlinked directory included
//!     pub fn worktree_files(repo: &Path) -> Result<Vec<WorktreeFile>>;
//!     pub fn shallow_remedy(repo: &Path) -> Result<Option<String>>;
//!
//!     pub struct ChangeNumber(pub NonZeroU64);
//!     pub fn change_head(repo: &Path, change: ChangeNumber) -> Result<Option<Sha>>;
//!     pub fn fetch_changes(repo: &Path, changes: &[ChangeNumber]) -> Result<Vec<FetchedChange>>;
//!     pub struct FetchedChange { pub change: ChangeNumber, pub outcome: ChangeFetch }
//!     #[non_exhaustive]
//!     pub enum ChangeFetch {
//!         Available { head: Sha },
//!         NoOrigin,
//!         UnsupportedHost { identity: String },
//!         NotOnHost,
//!         Denied { detail: String },
//!         Unreachable { detail: String },
//!     }
//!
//!     pub struct Snapshot { /* private */ }
//!     impl Snapshot {
//!         pub fn open(repo: &Path, at: Option<&Sha>) -> Result<Snapshot>;
//!         pub fn path(&self) -> &Path;
//!         pub fn record(&mut self, message: &str) -> Result<Sha>;
//!         pub fn restore_paths(&mut self, source: &Sha, paths: &[PathBuf]) -> Result<()>;
//!         pub fn close(self) -> Result<()>;
//!     }
//! }
//! ```
//!
//! # What a commit is, here
//!
//! A commit's parents are read off the commit object itself, never through the
//! shallow boundary's grafts: a shallow clone's oldest commit still names the parent
//! it lacks, which is exactly what a caller asking "is this the immediate parent"
//! needs to see. Replacement refs are not applied for the same reason — the answer is
//! the commit as the repository holds it.
//!
//! # How a snapshot leaves its repository alone
//!
//! A [`Snapshot`] is not a worktree of `repo` — adding one writes `repo`'s worktree
//! list. It is a repository of its own in a new temporary directory, whose object
//! store *borrows* `repo`'s through git's alternates file. Every object a snapshot
//! writes (a recorded commit, a staged blob) lands in the snapshot's own store, and
//! nothing in `repo` — refs, config, index, working tree, worktree list, stash or
//! objects — is opened for writing.

use std::ffi::{OsStr, OsString};
use std::num::NonZeroU64;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{invalid, Error, Result};
use crate::git::{self, Plain};
use crate::host::Sha;
use crate::host_query::{CommitFacts, CommitSha, Timestamp};

/// One commit as the repository holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    /// The full commit id.
    pub id: Sha,
    /// Its parents in order: empty for a root commit, two or more for a merge.
    pub parents: Vec<Sha>,
    /// The subject line.
    pub summary: String,
}

/// One path's change between two trees, with git's default rename detection.
///
/// Paths are repository-relative, with `/` separators on every platform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// A path the second tree has and the first does not.
    Added {
        /// The added path.
        path: PathBuf,
    },
    /// A path the first tree has and the second does not.
    Deleted {
        /// The deleted path.
        path: PathBuf,
    },
    /// A path both trees have, with different content or mode.
    Modified {
        /// The modified path.
        path: PathBuf,
    },
    /// A path moved, modified or not.
    Renamed {
        /// Where it was.
        from: PathBuf,
        /// Where it is.
        to: PathBuf,
    },
    /// A path whose kind changed, e.g. a file became a symlink.
    TypeChanged {
        /// The path whose kind changed.
        path: PathBuf,
    },
}

/// Environment every read here runs under: replacement refs are not applied, and git
/// never stops to ask a terminal for anything.
fn read_env() -> Vec<(String, String)> {
    vec![
        ("GIT_NO_REPLACE_OBJECTS".to_owned(), "1".to_owned()),
        ("GIT_TERMINAL_PROMPT".to_owned(), "0".to_owned()),
    ]
}

fn run(repo: &Path, args: &[&str]) -> Result<Plain> {
    git::plain(args, repo, &read_env(), None)
}

/// [`run`] for a failure told apart by git's words, which a host's locale translates.
fn run_untranslated(repo: &Path, args: &[&str]) -> Result<Plain> {
    let mut env = read_env();
    env.push(("LC_ALL".to_owned(), "C".to_owned()));
    git::plain(args, repo, &env, None)
}

fn run_given(repo: &Path, args: &[&str], input: &[u8]) -> Result<Plain> {
    git::plain(args, repo, &read_env(), Some(input))
}

/// A git command that has to succeed, its failure named as a fault.
fn checked(repo: &Path, args: &[&str]) -> Result<Plain> {
    let output = run(repo, args)?;
    if output.status == 0 {
        Ok(output)
    } else {
        Err(failed(repo, args, &output))
    }
}

fn failed<A: AsRef<OsStr>>(repo: &Path, args: &[A], output: &Plain) -> Error {
    let spelled: Vec<_> = args
        .iter()
        .map(|arg| arg.as_ref().to_string_lossy())
        .collect();
    invalid(format!(
        "git {} failed in {} (exit {}): {}",
        spelled.join(" "),
        repo.display(),
        output.status,
        if output.stderr.is_empty() {
            "<no output>"
        } else {
            &output.stderr
        }
    ))
}

fn trimmed(output: &Plain) -> String {
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// Refuse a `repo` that is not inside a git repository, naming it — the one fault a
/// read that otherwise answers "no such commit" must not hide.
fn require_repository(repo: &Path) -> Result<()> {
    let output = run(repo, &["rev-parse", "--git-dir"])?;
    if output.status == 0 {
        Ok(())
    } else {
        Err(invalid(format!(
            "{} is not a git repository: {}",
            repo.display(),
            output.stderr
        )))
    }
}

/// Whether a caller's id is something git can only read as an object name: hex, of
/// an abbreviation's length or longer. Anything else could be read as an option or a
/// revision expression, so it is refused at this boundary rather than handed on.
fn object_name(sha: &Sha) -> Result<&str> {
    let value = sha.0.as_str();
    if (4..=64).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(value)
    } else {
        Err(invalid(format!(
            "{value:?} is not a commit id: expected 4 to 64 hexadecimal digits"
        )))
    }
}

/// The full id of the commit `rev` names, or `None` where it names none present.
fn resolve(repo: &Path, rev: &str) -> Result<Option<String>> {
    resolve_under(repo, rev, &read_env())
}

fn resolve_under(repo: &Path, rev: &str, env: &[(String, String)]) -> Result<Option<String>> {
    if rev.is_empty() || rev.starts_with('-') {
        return Ok(None);
    }
    let peeled = format!("{rev}^{{commit}}");
    let args = ["rev-parse", "--verify", "--quiet", &peeled];
    let output = git::plain(&args, repo, env, None)?;
    Ok((output.status == 0)
        .then(|| trimmed(&output))
        .filter(|id| !id.is_empty()))
}

/// The full id of a commit the caller named by id, which must be present.
fn present(repo: &Path, sha: &Sha) -> Result<String> {
    present_under(repo, sha, &read_env())
}

fn present_under(repo: &Path, sha: &Sha, env: &[(String, String)]) -> Result<String> {
    let name = object_name(sha)?;
    resolve_under(repo, name, env)?.ok_or_else(|| {
        invalid(format!(
            "{name} names no commit present in {}",
            repo.display()
        ))
    })
}

/// Read a raw commit object: its parents from the headers, its subject as git's `%s`
/// spells it — the first paragraph, its lines joined by a space.
fn parse_commit(id: String, raw: &[u8]) -> Commit {
    let text = String::from_utf8_lossy(raw);
    let (headers, message) = text.split_once("\n\n").unwrap_or((&text, ""));
    let parents = headers
        .lines()
        .filter_map(|line| line.strip_prefix("parent "))
        .map(|parent| Sha(parent.trim().to_owned()))
        .collect();
    Commit {
        id: Sha(id),
        parents,
        summary: subject(message),
    }
}

/// A commit message's subject as git's `%s` spells it — the first paragraph, its lines
/// joined by a space — which a host's answer about the same commit is held to as well.
pub(crate) fn subject(message: &str) -> String {
    message
        .lines()
        .skip_while(|line| line.trim().is_empty())
        .take_while(|line| !line.trim().is_empty())
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Resolve any revision (`HEAD`, a branch, a full or abbreviated id) in `repo`.
///
/// `Ok(None)` when it names no commit present in this repository (an id that was
/// rewritten away, or one a shallow clone never fetched); `Err` only for a fault
/// such as `repo` not being a git repository.
pub fn commit(repo: &Path, rev: &str) -> Result<Option<Commit>> {
    require_repository(repo)?;
    let Some(id) = resolve(repo, rev)? else {
        return Ok(None);
    };
    let raw = checked(repo, &["cat-file", "commit", &id])?;
    Ok(Some(parse_commit(id, &raw.stdout)))
}

/// Whether `ancestor` is reachable from `descendant` (a commit is its own ancestor).
pub fn is_ancestor(repo: &Path, ancestor: &Sha, descendant: &Sha) -> Result<bool> {
    require_repository(repo)?;
    let ancestor = present(repo, ancestor)?;
    let descendant = present(repo, descendant)?;
    let args = ["merge-base", "--is-ancestor", &ancestor, &descendant];
    let output = run(repo, &args)?;
    match output.status {
        0 => Ok(true),
        1 => Ok(false),
        _ => Err(failed(repo, &args, &output)),
    }
}

/// Whether `repo` is a shallow clone, so history it lacks may simply be unfetched.
pub fn is_shallow(repo: &Path) -> Result<bool> {
    require_repository(repo)?;
    let output = checked(repo, &["rev-parse", "--is-shallow-repository"])?;
    match trimmed(&output).as_str() {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err(invalid(format!(
            "git rev-parse --is-shallow-repository answered {other:?} in {}",
            repo.display()
        ))),
    }
}

/// Where a checkout's `HEAD` stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeadRef {
    /// `HEAD` names this branch: its short name, e.g. `main` or `feature/x`.
    // llmlint: ignore[invalid_states_unrepresentable] git's own answer for the branch it has checked out, never a caller's input, and a branch is a `String` on every other public type of this crate (`Session::branch`, `SessionRecord::branch`).
    Branch(String),
    /// `HEAD` names a commit and no branch.
    Detached,
}

/// What a checkout stands on, read off the checkout alone: no registry and no state
/// root.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct CheckoutState {
    /// The repository identity its `origin` normalizes to — `github.com/owner/name`
    /// for a hosted origin in any spelling, the origin's path for a local one — which
    /// is the key registering this checkout would record it under. `None` where it has
    /// no `origin`.
    // llmlint: ignore[invalid_states_unrepresentable] made here by `store::normalize` and never taken from a caller, and an identity is a `String` on every other public type of this crate (`Registration::identity`, `SessionRecord::identity`).
    pub identity: Option<String>,
    /// The commit `HEAD` resolves to.
    pub head: Sha,
    /// The branch `HEAD` names, or that it is detached.
    pub head_ref: HeadRef,
    /// Whether the worktree holds nothing uncommitted: no modified, staged, deleted or
    /// untracked path, by the rule every onevcs verb that refuses a dirty worktree
    /// applies.
    pub clean: bool,
}

/// The state `repo`'s checkout stands in: its identity, head commit, head ref and
/// whether its worktree is clean.
///
/// Each answer is reached the way the rest of onevcs reaches it — the identity by
/// normalizing the URL git fetches `origin` from, the branch and cleanliness by the
/// questions every verb asks of a worktree — so this read and those verbs agree. A
/// checkout whose `HEAD` names no commit yet (an unborn branch) is refused as
/// `Invalid`, as is an `origin` whose URL is blank, and `repo` not being a git
/// checkout.
pub fn checkout_state(repo: &Path) -> Result<CheckoutState> {
    require_repository(repo)?;
    let head = resolve(repo, "HEAD")?
        .ok_or_else(|| invalid(format!("{} has no commit checked out", repo.display())))?;
    let branch = trimmed(&checked(repo, &git::CURRENT_BRANCH)?);
    let head_ref = if branch == git::DETACHED {
        HeadRef::Detached
    } else {
        HeadRef::Branch(branch)
    };
    let mut env = read_env();
    env.extend(git::status_env());
    let status = git::plain(&git::DIRTY_STATUS, repo, &env, None)?;
    if status.status != 0 {
        return Err(failed(repo, &git::DIRTY_STATUS, &status));
    }
    let clean = !git::lists_changes(&String::from_utf8_lossy(&status.stdout));
    let identity = match configured_origin(repo)? {
        None => None,
        Some(_) => {
            let fetched = trimmed(&checked(repo, &git::remote_url_question(ORIGIN))?);
            Some(crate::store::normalize(&git::usable_remote(ORIGIN, fetched)?).key)
        }
    };
    Ok(CheckoutState {
        identity,
        head: Sha(head),
        head_ref,
        clean,
    })
}

/// The remote a checkout's identity is read from.
const ORIGIN: &str = "origin";

/// `remote.origin.url` as `repo`'s configuration spells it, or `None` where it sets
/// none: a repository with no origin.
fn configured_origin(repo: &Path) -> Result<Option<String>> {
    let args = ["config", "--get", "remote.origin.url"];
    let output = run(repo, &args)?;
    match output.status {
        0 => Ok(Some(trimmed(&output))),
        // git's answer for a key that is not set: a repository with no origin.
        1 => Ok(None),
        // Anything else is a configuration git could not read, which is the read's refusal.
        _ => Err(failed(repo, &args, &output)),
    }
}

/// The empty tree's id in `repo`'s object format, computed rather than spelled, so a
/// SHA-256 repository is answered as well as a SHA-1 one. Nothing is written.
fn empty_tree(repo: &Path) -> Result<String> {
    let args = ["hash-object", "-t", "tree", "--stdin"];
    let output = run_given(repo, &args, b"")?;
    if output.status == 0 {
        Ok(trimmed(&output))
    } else {
        Err(failed(repo, &args, &output))
    }
}

/// A path git printed, as the bytes it printed: `/`-separated, and not necessarily
/// UTF-8 on a platform whose paths need not be.
fn path_of(bytes: &[u8]) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
    }
    #[cfg(not(unix))]
    {
        PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
    }
}

/// The comparison [`changes`] and [`patch`] share. The limit is git's own default for how
/// many files it compares to find edited renames.
const DIFF_TREE: [&str; 5] = ["diff-tree", "-r", "-M", "-l1000", "--no-ext-diff"];

/// Changes from `from`'s tree to `to`'s tree; `from: None` means the empty tree.
///
/// Paths are repository-relative, with `/` separators on every platform. They are the
/// paths [`patch`] names: no attribute, and no configuration of a rename limit or of
/// submodules to ignore, moves either.
pub fn changes(repo: &Path, from: Option<&Sha>, to: &Sha) -> Result<Vec<Change>> {
    require_repository(repo)?;
    let from = from.map(|from| present(repo, from)).transpose()?;
    let to = present(repo, to)?;
    let listing = ["-z", "--name-status"];
    let borrowed = || BorrowedObjects::of(repo)?.diff_tree(&listing, from.as_deref(), &to);
    let output = match borrowed() {
        Ok(output) => output,
        // Read in `repo` itself, git fetches what a partial clone lacks, and answers for a
        // store that cannot be borrowed, which `patch` refuses.
        Err(_) => {
            let empty = empty_tree(repo)?;
            let from = from.as_deref().unwrap_or(&empty);
            let args = [&DIFF_TREE[..], &listing, &[from, &to]].concat();
            let read = checked(repo, &args)?;
            borrowed().unwrap_or(read.stdout)
        }
    };
    parse_changes(&output)
}

/// The unified diff from `from`'s tree to `to`'s tree; `from: None` means the empty tree.
///
/// It compares the trees [`changes`] does, with the same rename detection, and refuses a
/// missing revision as it does. The bytes are git's own, with `a/` and `b/` prefixes, no
/// colour and full object ids, whatever git configuration or attributes this host, the
/// person or the repository has. A binary file is named as differing, without its
/// content, and equal trees give no bytes. No host is asked: an object a partial clone
/// lacks is an `Err`.
pub fn patch(repo: &Path, from: Option<&Sha>, to: &Sha) -> Result<Vec<u8>> {
    require_repository(repo)?;
    // A partial clone fetches a commit it lacks from its host on the first look, unless
    // every protocol is refused.
    let mut offline = read_env();
    offline.push(("GIT_ALLOW_PROTOCOL".to_owned(), String::new()));
    let from = from
        .map(|from| present_under(repo, from, &offline))
        .transpose()?;
    let to = present_under(repo, to, &offline)?;
    BorrowedObjects::of(repo)?.diff_tree(&["-p", "--full-index"], from.as_deref(), &to)
}

/// A temporary bare repository holding nothing but a loan of `repo`'s objects.
///
/// A diff run in `repo` itself answers to its configuration, `info/attributes` and
/// whichever `.gitattributes` is checked out, some of which no option overrides
/// (`diff.<driver>.xfuncname`), and fetches what a partial clone lacks.
struct BorrowedObjects<'a> {
    repo: &'a Path,
    dir: tempfile::TempDir,
}

impl BorrowedObjects<'_> {
    fn of(repo: &Path) -> Result<BorrowedObjects<'_>> {
        let objects = git_owned(repo, "objects")?;
        let format = match ObjectFormat::of(repo)? {
            ObjectFormat::Sha1 => "\trepositoryformatversion = 0\n",
            ObjectFormat::Sha256 => {
                "\trepositoryformatversion = 1\n[extensions]\n\tobjectFormat = sha256\n"
            }
        };
        let dir = tempfile::Builder::new()
            .prefix("onevcs-diff-")
            .tempdir()
            .map_err(|error| invalid(format!("cannot create a diff directory: {error}")))?;
        let at = dir.path();
        for name in ["refs", "info"] {
            let made = at.join(name);
            std::fs::create_dir(&made).map_err(crate::error::at("create", &made))?;
        }
        borrow_objects(&objects, &at.join("objects"))?;
        for (name, content) in [
            ("HEAD", "ref: refs/heads/none\n".to_owned()),
            ("config", format!("[core]\n\tbare = true\n{format}")),
            // This file outranks every other git reads attributes from, the person's and
            // the system's included, and `diff` is the one attribute a diff answers to.
            ("info/attributes", "* !diff\n".to_owned()),
            ("no-config", String::new()),
        ] {
            let file = at.join(name);
            std::fs::write(&file, content).map_err(crate::error::at("write", &file))?;
        }
        Ok(BorrowedObjects { repo, dir })
    }

    fn diff_tree(&self, options: &[&str], from: Option<&str>, to: &str) -> Result<Vec<u8>> {
        let mut env = read_env();
        for (name, value) in [
            ("GIT_CONFIG_GLOBAL", "no-config"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_CONFIG_COUNT", "0"),
            ("GIT_CONFIG_PARAMETERS", ""),
            ("GIT_DIFF_OPTS", ""),
        ] {
            env.push((name.to_owned(), value.to_owned()));
        }
        let args = ["--git-dir=.", "hash-object", "-t", "tree", "--stdin"];
        let empty = trimmed(&self.git(&args, &env, Some(b""))?);
        // Git refuses an inherited value naming a tree this repository lacks, and an empty
        // one.
        env.push(("GIT_ATTR_SOURCE".to_owned(), empty.clone()));
        let trees = [from.unwrap_or(&empty), to];
        let args = [&["--git-dir=."], &DIFF_TREE[..], options, &trees].concat();
        Ok(self.git(&args, &env, None)?.stdout)
    }

    fn git(&self, args: &[&str], env: &[(String, String)], input: Option<&[u8]>) -> Result<Plain> {
        let output = git::plain(args, self.dir.path(), env, input)?;
        if output.status == 0 {
            Ok(output)
        } else {
            Err(failed(self.repo, args, &output))
        }
    }
}

/// Read `diff-tree -z --name-status`: a status, then one path, or two for a rename.
fn parse_changes(listing: &[u8]) -> Result<Vec<Change>> {
    let mut fields = listing
        .split(|byte| *byte == 0)
        .filter(|field| !field.is_empty());
    let mut changes = Vec::new();
    while let Some(status) = fields.next() {
        let mut path = || {
            fields
                .next()
                .map(path_of)
                .ok_or_else(|| invalid("git diff-tree listed a status with no path"))
        };
        let change = match status.first() {
            Some(b'A') => Change::Added { path: path()? },
            Some(b'D') => Change::Deleted { path: path()? },
            Some(b'M') => Change::Modified { path: path()? },
            Some(b'T') => Change::TypeChanged { path: path()? },
            Some(b'R') => {
                let from = path()?;
                let to = path()?;
                Change::Renamed { from, to }
            }
            _ => {
                return Err(invalid(format!(
                    "git diff-tree listed a status this build does not read: {:?}",
                    String::from_utf8_lossy(status)
                )))
            }
        };
        changes.push(change);
    }
    Ok(changes)
}

/// The commits reachable from `to` and not from `from` (`from..to`; `None` means all
/// of `to`'s history), newest first, following only first parents when `first_parent`.
pub fn log(repo: &Path, from: Option<&Sha>, to: &Sha, first_parent: bool) -> Result<Vec<Commit>> {
    listed(repo, from, to, first_parent, |id, raw| {
        Ok(parse_commit(id, raw))
    })
}

/// [`log`]'s commits as a host reports them: each one's parents, subject, author's
/// name, commit time and page on the host its origin names. No request is made: the
/// link is spelled from the origin URL, and is `None` where the origin names no host
/// onevcs knows, or there is no origin. The author's e-mail address is never read.
pub fn commit_facts(
    repo: &Path,
    from: Option<&Sha>,
    to: &Sha,
    first_parent: bool,
) -> Result<Vec<CommitFacts>> {
    let page = commit_page(repo)?;
    listed(repo, from, to, first_parent, |id, raw| {
        parse_facts(id, raw, page.as_deref())
    })
}

/// `https://github.com/OWNER/NAME/commit/`, where `repo`'s origin is a GitHub
/// repository; `None` for any other origin, and for none.
fn commit_page(repo: &Path) -> Result<Option<String>> {
    // `slug` answers only for a `github.com/OWNER/NAME` identity, so a GitLab origin, a
    // local path and anything else onevcs has no host for link nowhere.
    Ok(configured_origin(repo)?.and_then(|origin| {
        crate::gh::slug(&crate::store::normalize(&origin).key)
            .map(|slug| format!("https://{}/{slug}/commit/", crate::gh::HOST))
    }))
}

/// Read the commits `from..to` lists, newest first, each object handed to `read`.
fn listed<T>(
    repo: &Path,
    from: Option<&Sha>,
    to: &Sha,
    first_parent: bool,
    read: impl FnMut(String, &[u8]) -> Result<T>,
) -> Result<Vec<T>> {
    require_repository(repo)?;
    let to = present(repo, to)?;
    let excluded = from
        .map(|from| present(repo, from).map(|from| format!("^{from}")))
        .transpose()?;
    let mut args = vec!["rev-list"];
    if first_parent {
        args.push("--first-parent");
    }
    args.push(&to);
    if let Some(excluded) = &excluded {
        args.push(excluded);
    }
    let listed = checked(repo, &args)?;
    let ids: Vec<String> = String::from_utf8_lossy(&listed.stdout)
        .lines()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    // Every commit's object in one process, over standard input: a history is a list
    // that grows without bound, and no argument vector carries one.
    let input = ids.iter().map(|id| format!("{id}\n")).collect::<String>();
    let batch = ["cat-file", "--batch"];
    let output = run_given(repo, &batch, input.as_bytes())?;
    if output.status != 0 {
        return Err(failed(repo, &batch, &output));
    }
    parse_batch(&output.stdout, ids, read)
}

/// A raw commit object as [`CommitFacts`]: its parents and subject as [`parse_commit`]
/// reads them, the author's name without the address beside it, and the committer's
/// time in UTC, as GitHub writes one.
fn parse_facts(id: String, raw: &[u8], page: Option<&str>) -> Result<CommitFacts> {
    let commit = parse_commit(id, raw);
    let text = String::from_utf8_lossy(raw);
    let headers = text.split_once("\n\n").map_or(text.as_ref(), |(h, _)| h);
    let header = |name: &str| {
        headers
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .ok_or_else(|| invalid(format!("commit {} has no {name}header", commit.id.0)))
    };
    // `Name <address> seconds offset`, with one `<` and one `>`, in that order: git
    // writes no other identity, and the name is everything before the `<`. Anything else
    // is refused, because a name read out of it could carry the address beside it.
    let author = header("author ")?;
    let author = author
        .split_once('<')
        .and_then(|(name, rest)| {
            let (_, when) = rest.split_once('>')?;
            let well_formed = !name.contains('>')
                && !rest.contains('<')
                && !when.contains('>')
                && when
                    .split_whitespace()
                    .next()
                    .is_some_and(|seconds| seconds.parse::<i64>().is_ok());
            well_formed.then(|| name.trim().to_owned())
        })
        .ok_or_else(|| {
            invalid(format!(
                "commit {}'s author is not `name <address> time zone`",
                commit.id.0
            ))
        })?;
    let committer = header("committer ")?;
    let seconds = committer
        .rsplit_once('>')
        .and_then(|(_, when)| when.split_whitespace().next())
        .and_then(|seconds| seconds.parse::<i64>().ok())
        .ok_or_else(|| invalid(format!("commit {} has no committer time", commit.id.0)))?;
    let committed_at = time::OffsetDateTime::from_unix_timestamp(seconds)
        .ok()
        .and_then(|at| {
            at.format(&time::format_description::well_known::Rfc3339)
                .ok()
        })
        .and_then(|at| at.parse::<Timestamp>().ok())
        .ok_or_else(|| {
            invalid(format!(
                "commit {} has a committer time no timestamp names: {seconds}",
                commit.id.0
            ))
        })?;
    let sha = |id: &Sha| {
        id.0.parse::<CommitSha>().map_err(|reason| {
            invalid(format!(
                "{reason}: CommitFacts names SHA-1 commits, and this repository's are not"
            ))
        })
    };
    Ok(CommitFacts {
        url: page.map(|page| format!("{page}{}", commit.id.0)),
        sha: sha(&commit.id)?,
        parents: commit.parents.iter().map(sha).collect::<Result<_>>()?,
        summary: commit.summary,
        author,
        committed_at,
    })
}

/// Read `cat-file --batch`: per object, `<id> <type> <size>\n`, the content, `\n`.
fn parse_batch<T>(
    mut bytes: &[u8],
    ids: Vec<String>,
    mut read: impl FnMut(String, &[u8]) -> Result<T>,
) -> Result<Vec<T>> {
    let mut commits = Vec::with_capacity(ids.len());
    for id in ids {
        let end = bytes
            .iter()
            .position(|byte| *byte == b'\n')
            .ok_or_else(|| invalid("git cat-file --batch ended before every commit was read"))?;
        let header = String::from_utf8_lossy(&bytes[..end]).into_owned();
        let mut words = header.split(' ');
        let (Some(_), Some("commit"), Some(size)) = (words.next(), words.next(), words.next())
        else {
            return Err(invalid(format!(
                "git cat-file --batch answered {header:?} for commit {id}"
            )));
        };
        let size: usize = size
            .parse()
            .map_err(|_| invalid(format!("git cat-file --batch answered {header:?}")))?;
        let start = end + 1;
        let stop = start
            .checked_add(size)
            .filter(|stop| *stop < bytes.len())
            .ok_or_else(|| invalid("git cat-file --batch ended inside a commit"))?;
        if bytes[stop] != b'\n' {
            return Err(invalid(format!(
                "git cat-file --batch did not end commit {id} where its size said"
            )));
        }
        commits.push(read(id, &bytes[start..stop])?);
        bytes = &bytes[stop + 1..];
    }
    Ok(commits)
}

/// Who a snapshot's own commits are made by: they exist inside the snapshot alone,
/// and a host with no git identity configured can still record one.
const SNAPSHOT_IDENTITY: &[(&str, &str)] = &[
    ("GIT_AUTHOR_NAME", "onevcs snapshot"),
    ("GIT_AUTHOR_EMAIL", "snapshot@onevcs.invalid"),
    ("GIT_COMMITTER_NAME", "onevcs snapshot"),
    ("GIT_COMMITTER_EMAIL", "snapshot@onevcs.invalid"),
];

/// A throwaway checkout, in a new temporary directory outside `repo`.
///
/// It shares `repo`'s objects without writing to `repo`: opening, using and closing
/// one changes none of `repo`'s refs, config, index, working tree, worktree list,
/// stash or objects. Dropping a `Snapshot` removes its directory, as [`close`]
/// does.
///
/// [`close`]: Snapshot::close
#[derive(Debug)]
pub struct Snapshot {
    /// The temporary directory this snapshot owns, holding the working tree.
    root: PathBuf,
    /// The working tree's root, with the snapshot's own `.git` inside it.
    tree: PathBuf,
    /// Whether the directory is already gone, so a drop after `close` does nothing.
    removed: bool,
}

impl Snapshot {
    /// Open a snapshot of `repo`.
    ///
    /// `Some(at)`: HEAD is `at`, detached, with index and working tree matching it.
    /// `None`: an empty base. HEAD is unborn, and the index and working tree are
    /// empty; the first [`record`](Snapshot::record) then makes a commit with no
    /// parent.
    pub fn open(repo: &Path, at: Option<&Sha>) -> Result<Snapshot> {
        require_repository(repo)?;
        let at = at.map(|at| present(repo, at)).transpose()?;
        let objects = git_owned(repo, "objects")?;
        let shallow = git_owned(repo, "shallow")?;
        let format = ObjectFormat::of(repo)?;

        let root = tempfile::Builder::new()
            .prefix("onevcs-snapshot-")
            .tempdir()
            .map_err(|error| invalid(format!("cannot create a snapshot directory: {error}")))?
            .keep();
        let mut snapshot = Snapshot {
            tree: root.join("tree"),
            root,
            removed: false,
        };
        // Built inside the value, so a failure part way removes what it made.
        snapshot.build(&objects, &shallow, format, at.as_deref())?;
        Ok(snapshot)
    }

    fn build(
        &mut self,
        objects: &Path,
        shallow: &Path,
        format: ObjectFormat,
        at: Option<&str>,
    ) -> Result<()> {
        let templates = self.root.join("templates");
        for directory in [&self.tree, &templates] {
            std::fs::create_dir_all(directory).map_err(crate::error::at("create", directory))?;
        }
        let template = format!("--template={}", git::git_path(&templates).display());
        let object_format = format!("--object-format={}", format.as_str());
        let mut init = vec!["init", "--quiet", template.as_str()];
        if format == ObjectFormat::Sha256 {
            init.push(&object_format);
        }
        self.git(&init)?;
        let _ = std::fs::remove_dir_all(&templates);

        let dot_git = self.tree.join(".git");
        borrow_objects(objects, &dot_git.join("objects"))?;
        if shallow.is_file() {
            let copied = dot_git.join("shallow");
            std::fs::copy(shallow, &copied).map_err(crate::error::at("copy", shallow))?;
        }

        let symlinks = if self.can_hold_symlinks() {
            "true"
        } else {
            "false"
        };
        let hooks = dot_git.join("no-hooks");
        let hooks = git::git_path(&hooks)
            .display()
            .to_string()
            .replace('\\', "/");
        for (key, value) in [
            // The commit's own bytes, whatever line-ending conversion this host's
            // global configuration asks of an ordinary checkout.
            ("core.autocrlf", "false"),
            ("core.symlinks", symlinks),
            ("core.hooksPath", hooks.as_str()),
            ("commit.gpgSign", "false"),
        ] {
            self.git(&["config", key, value])?;
        }

        if let Some(at) = at {
            self.git(&["update-ref", "--no-deref", "HEAD", at])?;
            self.git(&["read-tree", "--reset", "-u", "HEAD"])?;
        }
        Ok(())
    }

    /// Whether symlinks can be made here: always on Unix, and on Windows only where
    /// this process holds the privilege, which is also when git may write one.
    fn can_hold_symlinks(&self) -> bool {
        let probe = self.root.join("symlink-probe");
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink("target", &probe).is_ok();
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file("target", &probe).is_ok();
        #[cfg(not(any(unix, windows)))]
        let made = false;
        let _ = std::fs::remove_file(&probe);
        made
    }

    fn git<A: AsRef<OsStr>>(&self, args: &[A]) -> Result<Plain> {
        self.git_with(args, &[])
    }

    fn git_with<A: AsRef<OsStr>>(&self, args: &[A], env: &[(&str, &str)]) -> Result<Plain> {
        let mut environment = read_env();
        environment.extend(env.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())));
        let output = git::plain(args, &self.tree, &environment, None)?;
        if output.status == 0 {
            Ok(output)
        } else {
            Err(failed(&self.tree, args, &output))
        }
    }

    /// The working tree's root.
    pub fn path(&self) -> &Path {
        &self.tree
    }

    /// Record the working tree as it stands, additions and deletions included, as a
    /// new commit on the snapshot's HEAD (a parentless one on an unborn HEAD). It
    /// exists only inside the snapshot.
    pub fn record(&mut self, message: &str) -> Result<Sha> {
        self.git(&["add", "--all"])?;
        let tree = trimmed(&self.git(&["write-tree"])?);
        let head = git::plain(
            &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
            &self.tree,
            &read_env(),
            None,
        )?;
        let parent = (head.status == 0).then(|| trimmed(&head));
        let mut args = vec!["commit-tree", "--no-gpg-sign", tree.as_str()];
        if let Some(parent) = &parent {
            args.extend(["-p", parent.as_str()]);
        }
        args.extend(["-m", message]);
        let made = trimmed(&self.git_with(&args, SNAPSHOT_IDENTITY)?);
        self.git(&["update-ref", "--no-deref", "HEAD", &made])?;
        Ok(Sha(made))
    }

    /// Make each path match `source`'s tree in both the working tree and the index:
    /// written and staged as there, symlinks kept as symlinks, and deleted from both
    /// where `source` lacks it.
    ///
    /// Staged, not recorded: an added path is in the index, so an ordinary
    /// `git diff HEAD` (or `git diff --cached` on an unborn HEAD) run in the snapshot
    /// reports its whole patch, and a rename is detectable.
    pub fn restore_paths(&mut self, source: &Sha, paths: &[PathBuf]) -> Result<()> {
        let source = present(&self.tree, source)?;
        for path in paths {
            let parts = repository_path(path)?;
            let spelled = joined(&parts);
            let literal = prefixed(":(literal)", &spelled);
            // Whatever stands there now goes first, from both, so a directory is
            // left holding exactly what the source's holds.
            self.git(&[
                OsStr::new("rm"),
                OsStr::new("-r"),
                OsStr::new("-q"),
                OsStr::new("--cached"),
                OsStr::new("--ignore-unmatch"),
                OsStr::new("--"),
                &literal,
            ])?;
            remove_entry(&self.tree, &parts)?;
            let named = prefixed(&format!("{source}:"), &spelled);
            let exists = git::plain(
                &[OsStr::new("cat-file"), OsStr::new("-e"), &named],
                &self.tree,
                &read_env(),
                None,
            )?;
            if exists.status == 0 {
                self.git(&[
                    OsStr::new("checkout"),
                    OsStr::new(&source),
                    OsStr::new("--"),
                    &literal,
                ])?;
            }
        }
        Ok(())
    }

    /// Remove the snapshot's directory. Dropping a `Snapshot` removes it too.
    ///
    /// A removal that fails is reported, and the drop that follows tries once more.
    pub fn close(mut self) -> Result<()> {
        remove_tree(&self.root)?;
        self.removed = true;
        Ok(())
    }
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        if !self.removed {
            let _ = remove_tree(&self.root);
        }
    }
}

/// The one path git printed, bytes and spaces alike, less the line's own end.
fn printed_path(output: &Plain) -> &[u8] {
    let printed = output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout);
    printed.strip_suffix(b"\r").unwrap_or(printed)
}

/// A path git owns for `repo`, resolved by git and made absolute against `repo`.
fn git_owned(repo: &Path, name: &str) -> Result<PathBuf> {
    let output = checked(repo, &["rev-parse", "--git-path", name])?;
    let printed = printed_path(&output);
    if printed.is_empty() {
        return Err(invalid(format!(
            "git named no {name} directory for {}",
            repo.display()
        )));
    }
    let path = path_of(printed);
    Ok(if path.is_absolute() {
        path
    } else {
        repo.join(path)
    })
}

/// The hash a repository names its objects with, which a repository
/// borrowing its store must name them with too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ObjectFormat {
    Sha1,
    Sha256,
}

impl ObjectFormat {
    fn of(repo: &Path) -> Result<ObjectFormat> {
        let output = checked(repo, &["rev-parse", "--show-object-format"])?;
        match trimmed(&output).as_str() {
            "sha1" => Ok(ObjectFormat::Sha1),
            "sha256" => Ok(ObjectFormat::Sha256),
            other => Err(invalid(format!(
                "{} names its objects with {other:?}, which this build cannot borrow",
                repo.display()
            ))),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            ObjectFormat::Sha1 => "sha1",
            ObjectFormat::Sha256 => "sha256",
        }
    }
}

/// Have the object store at `borrower` read `objects` as well, through git's alternates.
fn borrow_objects(objects: &Path, borrower: &Path) -> Result<()> {
    let info = borrower.join("info");
    std::fs::create_dir_all(&info).map_err(crate::error::at("create", &info))?;
    let alternates = info.join("alternates");
    let borrowed = std::path::absolute(objects).map_err(crate::error::at("resolve", objects))?;
    let line = alternates_line(git::git_path(&borrowed))?;
    std::fs::write(&alternates, line).map_err(crate::error::at("write", &alternates))
}

/// The one line of an alternates file naming `store`.
///
/// git reads that file a line at a time and takes a line opening with `"` as quoted,
/// so a store whose path holds a newline or opens with a quote — or is not text this
/// process can write as git reads it — is refused rather than written as some other
/// path. Windows' separators are written as `/`, which git there reads alike.
fn alternates_line(store: &Path) -> Result<String> {
    let spelled = store
        .to_str()
        .filter(|spelled| !spelled.contains(['\n', '\r']) && !spelled.starts_with('"'));
    let Some(spelled) = spelled else {
        return Err(invalid(format!(
            "{} cannot be named in an alternates file, so its objects cannot be borrowed",
            store.display()
        )));
    };
    #[cfg(windows)]
    let spelled = spelled.replace('\\', "/");
    Ok(format!("{spelled}\n"))
}

/// A caller's path as git names it inside the repository: its components, relative,
/// inside it, whichever separator the caller's platform wrote. A component need not
/// be UTF-8, so a path [`changes`] reported is always one this takes back.
fn repository_path(path: &Path) -> Result<Vec<OsString>> {
    use std::path::Component;
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_owned()),
            Component::CurDir => {}
            _ => {
                return Err(invalid(format!(
                    "{} is not a path inside the repository: it must be relative and \
                     must not leave it",
                    path.display()
                )))
            }
        }
    }
    // Any spelling of `.git` a case-insensitive filesystem would take for it is the
    // snapshot's own repository, never a path in a tree.
    let repository_itself = |part: &OsString| {
        part.to_str()
            .is_some_and(|part| part.eq_ignore_ascii_case(".git"))
    };
    if parts.is_empty() || parts.iter().any(repository_itself) {
        return Err(invalid(format!(
            "{} names no path in the repository's tree",
            path.display()
        )));
    }
    Ok(parts)
}

/// Components joined as git spells a path: with `/`, on every platform.
fn joined(parts: &[OsString]) -> OsString {
    let mut spelled = OsString::new();
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            spelled.push("/");
        }
        spelled.push(part);
    }
    spelled
}

fn prefixed(prefix: &str, spelled: &OsStr) -> OsString {
    let mut whole = OsString::from(prefix);
    whole.push(spelled);
    whole
}

/// Remove the working-tree entry `parts` names below `tree`, whatever kind it is; an
/// absent one is already gone.
///
/// Every ancestor is looked at without following it: where one is a symlink or a
/// file, nothing at that path is inside the tree at all, and following the link would
/// delete whatever it points at — outside the snapshot, the source repository included.
fn remove_entry(tree: &Path, parts: &[OsString]) -> Result<()> {
    let mut path = tree.to_path_buf();
    for (index, part) in parts.iter().enumerate() {
        path.push(part);
        if index + 1 == parts.len() {
            break;
        }
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() => {}
            _ => return Ok(()),
        }
    }
    let path = path.as_path();
    let removed = match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => Err(error),
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path).or_else(|error| {
            // A directory symlink on Windows is removed as a directory.
            std::fs::remove_dir(path).map_err(|_| error)
        }),
    };
    removed.map_err(crate::error::at("remove", path))
}

/// Remove a snapshot's directory. Git writes its objects read-only, and Windows
/// refuses to delete a read-only file, so there a refused removal clears that and
/// retries.
fn remove_tree(root: &Path) -> Result<()> {
    match std::fs::remove_dir_all(root) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        #[cfg(windows)]
        Err(_) => {
            writable(root);
            std::fs::remove_dir_all(root).map_err(crate::error::at("remove", root))
        }
        #[cfg(not(windows))]
        Err(error) => Err(crate::error::at("remove", root)(error)),
    }
}

#[cfg(windows)]
fn writable(path: &Path) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if meta.is_dir() {
        if let Ok(entries) = std::fs::read_dir(path) {
            for entry in entries.flatten() {
                writable(&entry.path());
            }
        }
    } else if !meta.file_type().is_symlink() {
        let mut permissions = meta.permissions();
        if permissions.readonly() {
            #[expect(
                clippy::permissions_set_readonly_false,
                reason = "Windows only, where this clears the read-only attribute git puts on \
                          its objects so the throwaway directory can be removed"
            )]
            permissions.set_readonly(false);
            let _ = std::fs::set_permissions(path, permissions);
        }
    }
}

/// The root of the working tree holding `start`: `start` itself or its nearest ancestor
/// that is a git working tree (a repository's, a linked worktree's or a submodule's), as
/// an absolute path as git reports it. `Ok(None)` when `start` is inside none.
///
/// `start` may name a file or a directory, and a symlink is resolved first, so a path
/// that leads into a working tree through a link answers the root it leads to. A path
/// that does not exist is refused as `Invalid`; so is a git that fails for any reason
/// other than there being no working tree here.
pub fn worktree_root(start: &Path) -> Result<Option<PathBuf>> {
    let resolved = std::fs::canonicalize(start).map_err(crate::error::at("resolve", start))?;
    let resolved = git::git_path(&resolved).to_path_buf();
    // A file is in the working tree its directory is in.
    let directory = match resolved.parent() {
        Some(parent) if !resolved.is_dir() => parent,
        _ => &resolved,
    };
    let args = ["rev-parse", "--show-toplevel"];
    let output = run_untranslated(directory, &args)?;
    if output.status == 0 {
        return Ok(Some(path_of(printed_path(&output))));
    }
    // git's two answers for a directory no working tree holds: outside any repository,
    // and inside one with no working tree (a bare repository, or its `.git` directory).
    if output.stderr.contains("not a git repository")
        || output.stderr.contains("must be run in a work tree")
    {
        Ok(None)
    } else {
        Err(failed(directory, &args, &output))
    }
}

/// One entry of a working tree that git does not ignore.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WorktreeFile {
    /// Relative to the working tree's root, `/`-separated as git spells it.
    pub path: PathBuf,
    /// What stands at the path.
    pub kind: WorktreeFileKind,
}

/// What a [`WorktreeFile`] is. A symlink is never followed, a symlinked directory
/// included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorktreeFileKind {
    /// A regular file.
    File,
    /// A symbolic link, whatever it points at.
    Symlink,
}

/// Every file and symlink in `repo`'s working tree that git does not ignore, tracked or
/// untracked, sorted by path.
///
/// The tree is seen as git sees it: nested `.gitignore` files, `.git/info/exclude` and
/// `core.excludesFile` all apply. A tracked path deleted from the working tree is
/// absent; nothing under `.git` and nothing inside a nested repository (a submodule or
/// an untracked repository) is listed. `repo` may be any directory inside the working
/// tree; what is listed is the whole tree, relative to its root. Nothing is written,
/// the index included.
pub fn worktree_files(repo: &Path) -> Result<Vec<WorktreeFile>> {
    let root = worktree_root(repo)?
        .ok_or_else(|| invalid(format!("{} is in no git working tree", repo.display())))?;
    let listed = checked(
        &root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    )?;
    // Directories already read as real directories, so a deep tree is read once each.
    let mut directories = std::collections::HashSet::new();
    let mut files = Vec::new();
    for entry in entries(&listed.stdout) {
        // An untracked nested repository is listed as its directory, which is all git
        // says of it; a submodule is its gitlink, which stands as a directory below.
        if entry.ends_with(b"/") {
            continue;
        }
        let path = path_of(entry);
        // A tracked path whose directory was replaced by a link is deleted, whatever
        // the link leads to: git's own `--deleted` follows the link and misses it.
        if !under_directories(&root, &path, &mut directories)? {
            continue;
        }
        let kind = match std::fs::symlink_metadata(root.join(&path)) {
            Ok(meta) if meta.file_type().is_symlink() => WorktreeFileKind::Symlink,
            Ok(meta) if meta.is_file() => WorktreeFileKind::File,
            // A directory (a submodule's gitlink).
            Ok(_) => continue,
            // A tracked path deleted from the working tree.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(crate::error::at("read", &root.join(&path))(error)),
        };
        files.push(WorktreeFile { path, kind });
    }
    files.sort();
    // An unmerged path is listed once per stage.
    files.dedup();
    Ok(files)
}

/// Whether every directory above `path` inside `root` is a real directory, read without
/// following a link.
fn under_directories(
    root: &Path,
    path: &Path,
    known: &mut std::collections::HashSet<PathBuf>,
) -> Result<bool> {
    let Some(parent) = path.parent() else {
        return Ok(true);
    };
    let mut at = PathBuf::new();
    for component in parent.components() {
        at.push(component);
        if known.contains(&at) {
            continue;
        }
        match std::fs::symlink_metadata(root.join(&at)) {
            Ok(meta) if meta.is_dir() => {
                known.insert(at.clone());
            }
            Ok(_) => return Ok(false),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(crate::error::at("read", &root.join(&at))(error)),
        }
    }
    Ok(true)
}

/// The NUL-separated entries of a `-z` listing.
fn entries(listing: &[u8]) -> impl Iterator<Item = &[u8]> {
    listing
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
}

/// The advice, in words a person acts on, that brings the missing history into a
/// shallow clone (the git commands that deepen or unshallow it). `Ok(None)` when `repo`
/// is not shallow.
pub fn shallow_remedy(repo: &Path) -> Result<Option<String>> {
    if !is_shallow(repo)? {
        return Ok(None);
    }
    Ok(Some(format!(
        "{} is a shallow clone, so it lacks the history older than the commits it \
         fetched. Run `git fetch --deepen=<N>` in it to fetch N more commits of that \
         history, or `git fetch --unshallow` to fetch all of it.",
        repo.display()
    )))
}

/// A change request's number on the host of `repo`'s `origin` remote (on GitHub, a
/// pull request's number).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ChangeNumber(pub NonZeroU64);

/// What [`fetch_changes`] answered for one requested change request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedChange {
    /// The change request asked for.
    pub change: ChangeNumber,
    /// Whether its history is now here, and why not where it is not.
    pub outcome: ChangeFetch,
}

/// Whether a change request's history was made available, and why not where it was not.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChangeFetch {
    /// Its head on the host, now held locally with every commit it reaches.
    Available {
        /// The head [`change_head`] now answers.
        head: Sha,
    },
    /// `repo` has no `origin` remote.
    NoOrigin,
    /// `origin` is on a host this build cannot fetch change requests from.
    UnsupportedHost {
        /// Origin's normalized identity, as [`checkout_state`] answers it.
        // llmlint: ignore[invalid_states_unrepresentable] made here by `store::normalize` and never taken from a caller, and an identity is a `String` on every other public type of this crate (`CheckoutState::identity`, `Registration::identity`).
        identity: String,
    },
    /// The host has no change request of that number.
    NotOnHost,
    /// The host refused access with the credentials git used.
    Denied {
        /// What git reported, credential-shaped values redacted.
        // llmlint: ignore[invalid_states_unrepresentable] git's own words, carried for a person to read and never decided on: the variant is the classification.
        detail: String,
    },
    /// The host could not be reached.
    Unreachable {
        /// What git reported, credential-shaped values redacted.
        // llmlint: ignore[invalid_states_unrepresentable] git's own words, carried for a person to read and never decided on: the variant is the classification.
        detail: String,
    },
}

/// Where [`fetch_changes`] keeps a change request's head locally: a namespace onevcs
/// owns, beside its other `refs/onevcs/` refs, which no branch, remote-tracking ref or
/// tag lives under. `refs/onevcs/changes/<N>/head`.
const CHANGES_NAMESPACE: &str = "refs/onevcs/changes";

fn local_change_ref(change: ChangeNumber) -> String {
    format!("{CHANGES_NAMESPACE}/{}/head", change.0)
}

/// How GitHub spells a pull request's head: `refs/pull/<N>/head`, which it keeps after
/// the head branch is deleted and moves when the branch is force-pushed.
fn github_change_ref(change: ChangeNumber) -> String {
    format!("refs/pull/{}/head", change.0)
}

/// Bounds the argument vector, which `ls-remote` offers no `--stdin` to avoid.
const ADVERTISED_BATCH: usize = 64;

/// The head of change request `change` as `repo` already holds it, read with no network
/// access. `Ok(None)` when `repo` holds no copy of it.
///
/// The copy is the one [`fetch_changes`] last kept, in `refs/onevcs/changes/<N>/head`.
pub fn change_head(repo: &Path, change: ChangeNumber) -> Result<Option<Sha>> {
    require_repository(repo)?;
    Ok(resolve(repo, &local_change_ref(change))?.map(Sha))
}

/// Make each change request's history available in `repo`, from its `origin`: its
/// current head on the host and every commit that head reaches, kept so a later
/// [`change_head`] answers it with no network.
///
/// This is the one write this module makes into the repository it is pointed at, and
/// it writes only objects and refs under `refs/onevcs/changes/`; never a branch, a
/// remote-tracking ref, a tag, HEAD, `FETCH_HEAD`, the index, the working tree or
/// config. A shallow clone gets the commits below its boundary too and stays shallow:
/// they are held under `refs/onevcs/changes/ancestors/`, and [`commit`] and
/// [`Snapshot::open`] read them by id. GitHub is the one host it fetches from: any other
/// origin answers `UnsupportedHost`. One answer per requested change, in order; a change
/// the host cannot provide never stops the others. A failure git reports in words this
/// build cannot classify, or `repo` not being a repository, is an `Err`.
pub fn fetch_changes(repo: &Path, changes: &[ChangeNumber]) -> Result<Vec<FetchedChange>> {
    require_repository(repo)?;
    let every = |outcome: ChangeFetch| -> Vec<FetchedChange> {
        changes
            .iter()
            .map(|&change| FetchedChange {
                change,
                outcome: outcome.clone(),
            })
            .collect()
    };
    if changes.is_empty() {
        return Ok(Vec::new());
    }
    let Some(configured) = configured_origin(repo)? else {
        return Ok(every(ChangeFetch::NoOrigin));
    };
    let fetched = trimmed(&checked(repo, &git::remote_url_question(ORIGIN))?);
    let fetched = git::usable_remote(ORIGIN, fetched)?;
    // Either spelling decides: a GitHub origin git is told to fetch from elsewhere (a
    // mirror, or a stand-in) is still GitHub's, and a shorthand git rewrites to GitHub is
    // too.
    if !on_github(&configured) && !on_github(&fetched) {
        return Ok(every(ChangeFetch::UnsupportedHost {
            identity: crate::store::normalize(&fetched).key,
        }));
    }
    let mut wanted: Vec<ChangeNumber> = changes.to_vec();
    wanted.sort();
    wanted.dedup();
    let advertised = match advertised(repo, &wanted)? {
        Ok(advertised) => advertised,
        Err(outcome) => return Ok(every(outcome)),
    };
    let boundary = shallow_boundary(repo)?;
    // Each answer's fault is raised only once every change request is answered, so one
    // never leaves another's ref unchecked or the ancestors unkept.
    let mut outcomes = std::collections::BTreeMap::new();
    let mut present = Vec::new();
    for (change, head) in advertised {
        // Asked only of a shallow clone: elsewhere git's own negotiation decides what
        // is missing, and a head already held costs nothing to fetch again.
        if !boundary.is_empty() && holds_whole(repo, std::slice::from_ref(&head))? {
            checked(repo, &["update-ref", &local_change_ref(change), &head.0])?;
            outcomes.insert(change, available(repo, change));
        } else {
            present.push(change);
        }
    }
    if !present.is_empty() {
        let negotiation = negotiation(repo, &boundary)?;
        let refspecs: String = present
            .iter()
            .map(|&change| format!("{}\n", refspec(change)))
            .collect();
        let mut args = fetch_args(negotiation);
        args.push("--stdin");
        args.push(ORIGIN);
        let output = run_given(repo, &args, refspecs.as_bytes())?;
        if output.status == 0 {
            for &change in &present {
                outcomes.insert(change, available(repo, change));
            }
        } else {
            // One refspec the host stopped serving since it was listed fails the whole
            // fetch, so each is asked on its own and answered for itself.
            for &change in &present {
                outcomes.insert(change, fetch_one(repo, change, negotiation));
            }
        }
    }
    keep_ancestors(repo, &boundary)?;
    let outcomes = outcomes
        .into_iter()
        .map(|(change, answer)| Ok((change, answer?)))
        .collect::<Result<std::collections::BTreeMap<_, _>>>()?;
    Ok(changes
        .iter()
        .map(|&change| FetchedChange {
            change,
            outcome: outcomes
                .get(&change)
                .cloned()
                .unwrap_or(ChangeFetch::NotOnHost),
        })
        .collect())
}

/// Whether a remote URL is a `github.com/OWNER/NAME` repository in any spelling.
fn on_github(url: &str) -> bool {
    crate::gh::slug(&crate::store::normalize(url).key).is_some()
}

/// The fetch every change request is brought in by: its objects and its one ref, and
/// none of the side effects a plain fetch has — no tags, no `FETCH_HEAD`, no
/// remote-tracking ref moved by the configured refspecs (`--refmap=`), no pruning, no
/// submodule fetched and no housekeeping run. `--atomic`, so a fetch that fails has
/// written no ref that nothing goes on to check.
fn fetch_args(negotiation: Negotiation) -> Vec<&'static str> {
    let mut args = match negotiation {
        Negotiation::Ordinary => vec![],
        Negotiation::PastBoundary | Negotiation::Afresh => UNSHALLOWED.to_vec(),
    };
    args.extend([
        "fetch",
        "--quiet",
        "--atomic",
        "--no-tags",
        "--no-write-fetch-head",
        "--refmap=",
        "--no-prune",
        "--no-recurse-submodules",
        "--no-auto-gc",
    ]);
    if negotiation == Negotiation::Afresh {
        args.push("--refetch");
    }
    args
}

/// Run git as though the repository had no shallow boundary, which its `shallow` file
/// goes on recording untouched. A commit-graph is neither read nor written, since one
/// may describe history from the other side of that boundary.
const UNSHALLOWED: &[&str] = &[
    "-c",
    "core.commitGraph=false",
    "-c",
    "fetch.writeCommitGraph=false",
    "--shallow-file",
    "",
];

/// What a fetch may tell the host this repository already holds. The host sends nothing
/// below a commit it is told is held, so a shallow clone that names its own commits is
/// never sent the ancestors it lacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Negotiation {
    /// Not a shallow clone.
    Ordinary,
    /// A shallow clone already holding everything below its boundary.
    PastBoundary,
    /// A shallow clone that does not: nothing is claimed, and the whole history is sent.
    Afresh,
}

fn negotiation(repo: &Path, boundary: &[Sha]) -> Result<Negotiation> {
    Ok(if boundary.is_empty() {
        Negotiation::Ordinary
    } else if holds_whole(repo, boundary)? {
        Negotiation::PastBoundary
    } else {
        Negotiation::Afresh
    })
}

/// The commits `repo`'s history is cut at; none where it is not a shallow clone.
fn shallow_boundary(repo: &Path) -> Result<Vec<Sha>> {
    if !is_shallow(repo)? {
        return Ok(Vec::new());
    }
    let path = git_owned(repo, "shallow")?;
    let listed = std::fs::read_to_string(&path).map_err(crate::error::at("read", &path))?;
    listed.lines().map(commit_id).collect()
}

/// A commit id git printed or recorded, refused where it is not one.
///
/// No journey reaches the refusal: git parses a host's advertisement and its own shallow
/// record before this does, and fails on a malformed one itself, so only a fabricated git
/// could print one. A stand-in for git would cost more than it proves here;
/// `text_that_is_no_commit_id_is_refused` holds the refusal directly instead.
fn commit_id(text: &str) -> Result<Sha> {
    let id = Sha(text.trim().to_owned());
    object_name(&id)?;
    Ok(id)
}

/// Whether every commit these reach is held with its files, looking past the shallow
/// boundary: what git's own fetch asks before it trusts a commit it already holds.
fn holds_whole(repo: &Path, ids: &[Sha]) -> Result<bool> {
    let mut args = UNSHALLOWED.to_vec();
    args.extend(["rev-list", "--objects", "--quiet", "--stdin"]);
    let input = ids
        .iter()
        .map(|id| format!("{}\n", id.0))
        .collect::<String>();
    Ok(run_given(repo, &args, input.as_bytes())?.status == 0)
}

/// Keep what a shallow clone now holds below its boundary: git counts nothing there as
/// reachable, so without a ref of its own the next `git gc` could delete it. A parent
/// whose own history is incomplete is left alone, as a ref to it would be broken.
fn keep_ancestors(repo: &Path, boundary: &[Sha]) -> Result<()> {
    let mut parents = std::collections::BTreeSet::new();
    for id in boundary {
        if let Some(cut) = commit(repo, &id.0)? {
            parents.extend(cut.parents);
        }
    }
    let mut updates = String::new();
    for parent in &parents {
        if holds_whole(repo, std::slice::from_ref(parent))? {
            let parent = &parent.0;
            updates.push_str(&format!(
                "update {CHANGES_NAMESPACE}/ancestors/{parent} {parent}\n"
            ));
        }
    }
    if updates.is_empty() {
        return Ok(());
    }
    let args = ["update-ref", "--stdin"];
    let output = run_given(repo, &args, updates.as_bytes())?;
    if output.status == 0 {
        Ok(())
    } else {
        Err(failed(repo, &args, &output))
    }
}

/// Forced, so a head force-pushed on the host replaces the copy kept here.
fn refspec(change: ChangeNumber) -> String {
    format!(
        "+{}:{}",
        github_change_ref(change),
        local_change_ref(change)
    )
}

/// The one way a change request is answered `Available`, however its ref came to be
/// written. Peeled to a commit, because the host's ref may name another kind of object,
/// which is a fault and never a head: its ref is then removed.
fn available(repo: &Path, change: ChangeNumber) -> Result<ChangeFetch> {
    let kept = local_change_ref(change);
    let head = format!("{kept}^{{commit}}");
    match checked(repo, &["rev-parse", "--verify", &head]) {
        Ok(id) => Ok(ChangeFetch::Available {
            head: commit_id(&trimmed(&id))?,
        }),
        Err(fault) => {
            checked(repo, &["update-ref", "-d", &kept])?;
            Err(fault)
        }
    }
}

/// What a change request is asked with once a fetch of several has failed, since git's
/// refusal there does not say which of them it was about.
fn fetch_one(repo: &Path, change: ChangeNumber, negotiation: Negotiation) -> Result<ChangeFetch> {
    let spec = refspec(change);
    let mut args = fetch_args(negotiation);
    args.push(ORIGIN);
    args.push(&spec);
    let output = run_untranslated(repo, &args)?;
    if output.status == 0 {
        return available(repo, change);
    }
    if output.stderr.contains("couldn't find remote ref") {
        return Ok(ChangeFetch::NotOnHost);
    }
    classify(&output.stderr).ok_or_else(|| failed(repo, &args, &output))
}

/// A change request missing from the map is one the host lacks. The inner `Err` is the
/// host's refusal of the whole question, which is every change request's answer.
fn advertised(
    repo: &Path,
    wanted: &[ChangeNumber],
) -> Result<std::result::Result<std::collections::BTreeMap<ChangeNumber, Sha>, ChangeFetch>> {
    let mut found = std::collections::BTreeMap::new();
    for batch in wanted.chunks(ADVERTISED_BATCH) {
        let names: Vec<String> = batch
            .iter()
            .map(|&change| github_change_ref(change))
            .collect();
        let mut args = vec!["ls-remote", "--refs", ORIGIN];
        args.extend(names.iter().map(String::as_str));
        let output = run_untranslated(repo, &args)?;
        if output.status != 0 {
            return match classify(&output.stderr) {
                Some(outcome) => Ok(Err(outcome)),
                None => Err(failed(repo, &args, &output)),
            };
        }
        // `ls-remote` matches a pattern against a ref name's tail, so each change is
        // answered only by the line of its exact ref.
        let listing = String::from_utf8_lossy(&output.stdout);
        for (&change, name) in batch.iter().zip(&names) {
            let exact = format!("\t{name}");
            if let Some(id) = listing.lines().find_map(|line| line.strip_suffix(&exact)) {
                found.insert(change, commit_id(id)?);
            }
        }
    }
    Ok(Ok(found))
}

/// What git's words for a failed conversation with a host mean, where they mean one of
/// the two things a caller routes on.
///
/// Refusal is asked first, because git follows a refusal with the same "could not read
/// from remote repository" it prints for a host it never reached. A host that hides a
/// repository from a caller without access (GitHub answers "Repository not found") is a
/// refusal, never a missing change request. `None` is a failure that is neither.
fn classify(stderr: &str) -> Option<ChangeFetch> {
    const DENIED: &[&str] = &[
        "authentication failed",
        "repository not found",
        "permission denied",
        "terminal prompts disabled",
        "invalid username or",
        "returned error: 401",
        "returned error: 403",
        "returned error: 404",
    ];
    const UNREACHABLE: &[&str] = &[
        "could not resolve host",
        "failed to connect",
        "couldn't connect",
        "connection refused",
        "connection timed out",
        "operation timed out",
        "network is unreachable",
        "no route to host",
        "connection reset",
        "connect to host",
        "returned error: 5",
        "unable to access",
        "does not appear to be a git repository",
        "the remote end hung up unexpectedly",
    ];
    let lowered = stderr.to_lowercase();
    // `fatal: repository '<url>' not found`, git's own words for a host's 404.
    let hidden = lowered
        .lines()
        .any(|line| line.starts_with("fatal: repository '") && line.ends_with("' not found"));
    let detail = || crate::stream::redact(&without_userinfo(stderr.trim()));
    if hidden || DENIED.iter().any(|marker| lowered.contains(marker)) {
        Some(ChangeFetch::Denied { detail: detail() })
    } else if UNREACHABLE.iter().any(|marker| lowered.contains(marker)) {
        Some(ChangeFetch::Unreachable { detail: detail() })
    } else {
        None
    }
}

/// `text` with the user information of every URL in it removed — `https://<token>@host`
/// becomes `https://host` — since git prints the URL it was configured with, credential
/// and all, in some of its refusals.
fn without_userinfo(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (before, after) = rest.split_at(at + 3);
        out.push_str(before);
        let authority_end = after
            .find(|c: char| c == '/' || c == '\'' || c == '"' || c.is_whitespace())
            .unwrap_or(after.len());
        let authority = &after[..authority_end];
        let host = authority
            .rfind('@')
            .map_or(authority, |at| &authority[at + 1..]);
        out.push_str(host);
        rest = &after[authority_end..];
    }
    out.push_str(rest);
    out
}

/// [`checkout_state`] over real checkouts, each answer held to what the rest of onevcs
/// answers for the same checkout: the identity registering it records, and the branch
/// and cleanliness every verb that inspects a worktree reads.
#[cfg(test)]
mod checkout_state_agrees {
    use super::*;
    use std::process::Command;

    fn git(repo: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .args([
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "commit.gpgSign=false",
            ])
            .args(args)
            .current_dir(repo)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .output()
            .expect("git starts");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    /// A checkout with one committed file on `main`, and a state root of its own for
    /// the comparisons — which read through onevcs's registered-repository machinery —
    /// to keep what they record.
    fn checkout() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("a scratch directory");
        // Each test runs in its own process under nextest, so this is the test's alone.
        std::env::set_var("ONEVCS_HOME", dir.path().join("onevcs-home"));
        let repo = dir.path().join("checkout");
        std::fs::create_dir(&repo).expect("a checkout directory");
        git(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("tracked.txt"), "tracked\n").expect("a file");
        git(&repo, &["add", "tracked.txt"]);
        git(&repo, &["commit", "-q", "-m", "seed"]);
        (dir, repo)
    }

    /// The identity registering `repo` records, the way `onevcs register` does it.
    fn registered_identity(repo: &Path) -> String {
        crate::store::register(repo, None)
            .expect("the checkout registers")
            .key
    }

    fn assert_cleanliness_agrees(repo: &Path, clean: bool) {
        let state = checkout_state(repo).expect("the read answers");
        assert_eq!(state.clean, clean, "{}", repo.display());
        assert_eq!(
            state.clean,
            !git::is_dirty(repo).expect("onevcs's own cleanliness answers"),
            "the read and onevcs's own cleanliness disagree"
        );
    }

    #[test]
    fn every_origin_spelling_names_the_identity_registering_it_records() {
        let (dir, repo) = checkout();
        let local = dir.path().join("origin.git");
        std::fs::create_dir(&local).expect("a local origin");
        git(&local, &["init", "-q", "--bare"]);
        let local_key = std::fs::canonicalize(&local)
            .expect("the origin exists")
            .to_string_lossy()
            .trim_end_matches(".git")
            .to_owned();
        let file_url = format!("file://{}", local.display());
        let local_path = local.display().to_string();
        let hosted = "github.com/acme-corp/widget";
        let spellings: Vec<(&str, &str)> = vec![
            ("https://github.com/acme-corp/widget.git", hosted),
            ("https://github.com/acme-corp/widget", hosted),
            ("https://github.com/acme-corp/widget/", hosted),
            ("http://github.com/acme-corp/widget", hosted),
            ("https://token@github.com/acme-corp/widget.git", hosted),
            ("ssh://git@github.com/acme-corp/widget.git", hosted),
            ("ssh://git@github.com:22/acme-corp/widget.git", hosted),
            ("git@github.com:acme-corp/widget.git", hosted),
            ("git@github.com:acme-corp/widget", hosted),
            ("github.com/acme-corp/widget", hosted),
            (
                "https://gitlab.com/group/project.git",
                "gitlab.com/group/project",
            ),
            (&local_path, &local_key),
            (&file_url, &local_key),
        ];
        git(&repo, &["remote", "add", "origin", "placeholder"]);
        for (url, identity) in spellings {
            git(&repo, &["remote", "set-url", "origin", url]);
            let state = checkout_state(&repo).expect("the read answers");
            assert_eq!(state.identity.as_deref(), Some(identity), "origin {url}");
            assert_eq!(
                state.identity,
                Some(registered_identity(&repo)),
                "origin {url}: the read and registration disagree"
            );
        }

        // A URL git rewrites is the URL it fetches from, which is what registration
        // normalizes too.
        git(
            &repo,
            &["remote", "set-url", "origin", "gh:acme-corp/widget"],
        );
        git(
            &repo,
            &["config", "url.https://github.com/.insteadOf", "gh:"],
        );
        let state = checkout_state(&repo).expect("the read answers");
        assert_eq!(state.identity.as_deref(), Some(hosted));
        assert_eq!(state.identity, Some(registered_identity(&repo)));
    }

    #[test]
    fn no_origin_is_no_identity_and_a_blank_one_is_refused() {
        let (_dir, repo) = checkout();
        git(
            &repo,
            &[
                "remote",
                "add",
                "upstream",
                "https://github.com/acme-corp/up",
            ],
        );
        let state = checkout_state(&repo).expect("the read answers");
        assert_eq!(state.identity, None);
        assert!(!git::has_remote(&repo, "origin"));
        assert!(
            crate::store::register(&repo, None).is_err(),
            "registration has no identity to record either"
        );

        git(&repo, &["config", "remote.origin.url", " "]);
        let refused = checkout_state(&repo).expect_err("a blank origin is no identity");
        assert!(refused.to_string().contains("unusable URL"), "{refused}");
    }

    #[test]
    fn a_branch_is_named_and_a_detached_head_is_detached() {
        let (_dir, repo) = checkout();
        git(&repo, &["checkout", "-q", "-b", "feature/x"]);
        let head = git(&repo, &["rev-parse", "HEAD"]);
        let state = checkout_state(&repo).expect("the read answers");
        assert_eq!(state.head, Sha(head.clone()));
        assert_eq!(state.head_ref, HeadRef::Branch("feature/x".to_owned()));
        assert_eq!(git::current_branch(&repo).expect("the branch"), "feature/x");

        git(&repo, &["checkout", "-q", "--detach"]);
        let state = checkout_state(&repo).expect("the read answers");
        assert_eq!(state.head, Sha(head));
        assert_eq!(state.head_ref, HeadRef::Detached);
        assert_eq!(
            git::current_branch(&repo).expect("the branch"),
            git::DETACHED
        );
    }

    #[test]
    fn a_clean_worktree_is_clean_and_each_kind_of_change_makes_it_dirty() {
        let (_dir, repo) = checkout();
        // Ignored files are not uncommitted work, by either rule.
        std::fs::write(repo.join(".git/info/exclude"), "ignored.txt\n").expect("an exclude");
        std::fs::write(repo.join("ignored.txt"), "ignored\n").expect("an ignored file");
        assert_cleanliness_agrees(&repo, true);

        std::fs::write(repo.join("tracked.txt"), "modified\n").expect("a modification");
        assert_cleanliness_agrees(&repo, false);
        git(&repo, &["checkout", "-q", "--", "tracked.txt"]);
        assert_cleanliness_agrees(&repo, true);

        std::fs::write(repo.join("staged.txt"), "staged\n").expect("a new file");
        git(&repo, &["add", "staged.txt"]);
        assert_cleanliness_agrees(&repo, false);
        git(&repo, &["rm", "-q", "--cached", "staged.txt"]);
        // Unstaged again, it is untracked, which is dirty too.
        assert_cleanliness_agrees(&repo, false);
        std::fs::remove_file(repo.join("staged.txt")).expect("its removal");
        assert_cleanliness_agrees(&repo, true);

        std::fs::write(repo.join("untracked.txt"), "untracked\n").expect("an untracked file");
        assert_cleanliness_agrees(&repo, false);
        std::fs::remove_file(repo.join("untracked.txt")).expect("its removal");

        std::fs::remove_file(repo.join("tracked.txt")).expect("a deletion");
        assert_cleanliness_agrees(&repo, false);
    }

    #[test]
    fn an_unborn_head_and_a_directory_that_is_no_checkout_are_refused() {
        let dir = tempfile::tempdir().expect("a scratch directory");
        let refused = checkout_state(dir.path()).expect_err("not a checkout");
        assert!(
            refused.to_string().contains("is not a git repository"),
            "{refused}"
        );

        git(dir.path(), &["init", "-q", "-b", "main"]);
        let refused = checkout_state(dir.path()).expect_err("nothing is checked out");
        assert!(
            refused.to_string().contains("has no commit checked out"),
            "{refused}"
        );
    }
}

/// [`classify`] held to git's words for more ways a host refuses or cannot be reached than
/// the journeys drive. `tests/e2e/history.rs` holds one refusal of each kind through real
/// git; most of the rest need a name server, a route or an SSH host that fails to order,
/// which no offline tier can arrange portably, and each is only another spelling of the
/// same two answers. The HTTPS refusals of a bad credential, a hidden repository and no
/// credential, and the SSH refusal of a key, are as git 2.43 printed them for `github.com`,
/// with only the repository's name changed.
#[cfg(test)]
mod change_fetch_classification {
    use super::*;

    const SSH_TAIL: &str = "fatal: Could not read from remote repository.\n\n\
                            Please make sure you have the correct access rights\n\
                            and the repository exists.";

    fn kind(stderr: &str) -> &'static str {
        match classify(stderr) {
            Some(ChangeFetch::Denied { .. }) => "denied",
            Some(ChangeFetch::Unreachable { .. }) => "unreachable",
            Some(ChangeFetch::NotOnHost) => "not-on-host",
            Some(_) => "other",
            None => "unclassified",
        }
    }

    #[test]
    fn github_refusing_over_https_or_ssh_is_denied_and_never_missing_or_unreachable() {
        let refusals = [
            // HTTPS, a credential GitHub turns down.
            "remote: Invalid username or token. Password authentication is not supported \
             for Git operations.\nfatal: Authentication failed for \
             'https://github.com/acme-corp/widget.git/'"
                .to_owned(),
            // HTTPS, a repository GitHub hides from a caller without access.
            "remote: Repository not found.\nfatal: repository \
             'https://github.com/acme-corp/hidden.git/' not found"
                .to_owned(),
            // HTTPS, no credential to offer and prompts disabled.
            "fatal: could not read Username for 'https://github.com': terminal prompts \
             disabled"
                .to_owned(),
            // HTTPS, a token without access to the repository.
            "fatal: unable to access 'https://github.com/acme-corp/widget.git/': The \
             requested URL returned error: 403"
                .to_owned(),
            // HTTPS, refused by status alone.
            "fatal: unable to access 'https://github.com/acme-corp/widget.git/': The \
             requested URL returned error: 401"
                .to_owned(),
            "fatal: unable to access 'https://github.com/acme-corp/widget.git/': The \
             requested URL returned error: 404"
                .to_owned(),
            // SSH, a key GitHub does not accept.
            format!("git@github.com: Permission denied (publickey).\n{SSH_TAIL}"),
            // SSH, a repository GitHub hides.
            format!("ERROR: Repository not found.\n{SSH_TAIL}"),
        ];
        for refusal in refusals {
            assert_eq!(kind(&refusal), "denied", "{refusal}");
        }
    }

    #[test]
    fn a_host_never_reached_or_unavailable_is_unreachable() {
        let failures = [
            "fatal: unable to access 'https://github.com/acme-corp/widget.git/': Could not \
             resolve host: github.com"
                .to_owned(),
            "fatal: unable to access 'https://github.com/acme-corp/widget.git/': Failed to \
             connect to github.com port 443 after 2 ms: Couldn't connect to server"
                .to_owned(),
            "fatal: unable to access 'https://github.com/acme-corp/widget.git/': The \
             requested URL returned error: 503"
                .to_owned(),
            format!(
                "ssh: Could not resolve hostname github.com: Temporary failure in name \
                 resolution\n{SSH_TAIL}"
            ),
            format!("ssh: connect to host github.com port 22: Connection timed out\n{SSH_TAIL}"),
            format!("ssh: connect to host github.com port 22: Connection refused\n{SSH_TAIL}"),
            format!("ssh: connect to host github.com port 22: No route to host\n{SSH_TAIL}"),
            format!("ssh: connect to host github.com port 22: Network is unreachable\n{SSH_TAIL}"),
            format!(
                "kex_exchange_identification: read: Connection reset by peer\n\
                 Connection reset by 192.0.2.1 port 22\n{SSH_TAIL}"
            ),
            "fatal: unable to access 'https://github.com/acme-corp/widget.git/': Operation \
             timed out after 300000 milliseconds with 0 bytes received"
                .to_owned(),
            "fatal: the remote end hung up unexpectedly".to_owned(),
            format!(
                "fatal: '/srv/hosts/acme-corp/widget.git' does not appear to be a git \
                 repository\n{SSH_TAIL}"
            ),
        ];
        for failure in failures {
            assert_eq!(kind(&failure), "unreachable", "{failure}");
        }
    }

    #[test]
    fn words_that_are_neither_are_left_for_the_caller_to_refuse() {
        assert_eq!(
            kind("fatal: not a git repository (or any of the parent directories): .git"),
            "unclassified"
        );
        assert_eq!(
            kind("error: cannot lock ref 'refs/onevcs/changes/7/head'"),
            "unclassified"
        );
    }

    #[test]
    fn text_that_is_no_commit_id_is_refused() {
        let id = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(
            commit_id(&format!("{id}\n")).expect("a commit id").0,
            id.to_owned()
        );
        for text in ["", "no-commit", "012"] {
            let error = commit_id(text).expect_err("no commit id");
            assert!(error.to_string().contains("is not a commit id"), "{error}");
        }
    }

    #[test]
    fn a_credential_in_the_message_is_redacted_from_the_detail() {
        // git prints the URL as configured, so a credential spelled into it arrives here.
        let token = "x-access-token:s3cret-value";
        let stderr = format!(
            "fatal: unable to access 'https://{token}@github.com/acme-corp/widget.git/': \
             Could not resolve host: github.com"
        );
        let Some(ChangeFetch::Unreachable { detail }) = classify(&stderr) else {
            panic!("an unresolved host is unreachable: {stderr}");
        };
        assert!(!detail.contains("s3cret"), "{detail}");
        assert!(
            detail.contains("https://github.com/acme-corp/widget.git/"),
            "{detail}"
        );
        assert!(detail.contains("Could not resolve host"), "{detail}");
    }
}
