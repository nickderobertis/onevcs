//! A permalink to exactly the bytes a file in a worktree holds, or why there is none.
//!
//! A worker is handed a repository's file — a `SKILL.md` — at a commit that keeps
//! moving, so what it was given is lost the moment the file changes. A link pinned to a
//! commit the host carries keeps that evidence readable for as long as the host keeps
//! the commit. The rule is the contract's (`docs/contract.md`, the file-link amendment):
//! the newest commit on HEAD's first-parent line that the identity's GitHub origin
//! carries, linked only where its blob at the file's path is the file's bytes now.
//!
//! **What proves a commit is on GitHub is the refs fetched from GitHub, and nothing
//! else.** A session works in a `--shared` clone of its execution checkout, and that
//! clone's `refs/remotes/origin/*` begin as the checkout's *local* branches — work
//! nobody pushed — even though its `origin` URL is then pointed at the real origin. So
//! a session's worktree is resolved through its session record, and the proof is read
//! from the `refs/remotes/origin/*` of the checkouts it names, which a fetch from the
//! origin wrote. Any other repository is resolved the way a registered one is, and its
//! proof is the remote-tracking refs of the repository whose own `origin` is the
//! identity's. A tip the worktree cannot read is no proof: the clone borrows its
//! execution checkout's objects, so every tip that checkout names is readable.
//!
//! **Nothing here can fail its caller.** Every way an answer is not reached is an
//! [`UnlinkedReason`], because the caller is a dispatch that must neither fail nor wait
//! on a link. And nothing here asks a host: no `gh`, no fetch.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::git::{self, Plain};
use crate::store;

/// What [`file_link`] answers: a web page showing exactly the file's bytes, or why
/// there is none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
// llmlint: ignore-block[invalid_states_unrepresentable] the shape is the one agreed with the
// engine, which journals it and restates it (`docs/contract.md`'s file-link amendment):
// plain strings on the wire, constructed by `file_link` alone and read back from a
// journal this crate does not validate. Domain types here would be a shared-interface
// change neither consumer asked for.
pub enum FileLink {
    /// A web page that shows exactly the bytes `file` held when it was asked.
    Linked {
        /// `https://github.com/<owner>/<name>/blob/<commit>/<path>`, each path segment
        /// percent-encoded.
        url: String,
        /// The commit linked: 40 lowercase hexadecimal characters.
        commit: String,
        /// Repository-relative, `/`-separated, symlinks resolved to the real file.
        path: String,
    },
    /// No such page exists, and why.
    Unlinked {
        /// Why no page shows these bytes.
        reason: UnlinkedReason,
        /// The repository-relative path, where the answer got far enough to know it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
    },
}
// llmlint: ignore-end[invalid_states_unrepresentable]

/// Why [`file_link`] answered no link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum UnlinkedReason {
    /// The file, symlinks resolved, is not inside the worktree's repository.
    OutsideRepository,
    /// The worktree's identity is a local path, or a host this build builds no web link
    /// for.
    NoWebHost,
    /// No commit the GitHub origin carries holds these bytes at this path.
    NotOnHost,
    /// The file, or git, could not be read.
    Unreadable,
}

/// How many `origin` remotes are followed from the worktree to the repository whose
/// own origin is the identity's: a session clone's origin is its execution checkout,
/// one hop. The bound only stops a cycle of local remotes.
const ORIGIN_HOPS: usize = 8;

/// A permalink to the bytes `file` holds now, at a commit the worktree's GitHub origin
/// carries, or the reason no such link exists.
///
/// `file` may be relative, in which case it is read relative to `worktree`. Never an
/// error and never a host call: see the module's head.
pub fn file_link(worktree: &Path, file: &Path) -> FileLink {
    match link(worktree, file) {
        Ok(linked) => linked,
        Err(Unlinked(reason, path)) => FileLink::Unlinked { reason, path },
    }
}

/// An answer that is not a link, carried out of [`link`] by `?`.
struct Unlinked(UnlinkedReason, Option<String>);

impl Unlinked {
    fn unreadable() -> Self {
        Self(UnlinkedReason::Unreadable, None)
    }
}

/// The repository on GitHub a worktree's identity names, and the repositories whose
/// `refs/remotes/origin/*` were fetched from it.
struct WebOrigin {
    owner: String,
    name: String,
    fetched_into: Vec<PathBuf>,
}

fn link(worktree: &Path, file: &Path) -> Result<FileLink, Unlinked> {
    let toplevel = toplevel(worktree)?;
    let real = std::fs::canonicalize(worktree.join(file)).map_err(|_| Unlinked::unreadable())?;
    let path = relative(&toplevel, &real)?;
    let known = |reason| Unlinked(reason, Some(path.clone()));

    let origin = web_origin(&toplevel)
        .map_err(|()| known(UnlinkedReason::Unreadable))?
        .ok_or_else(|| known(UnlinkedReason::NoWebHost))?;
    let bytes = std::fs::read(&real).map_err(|_| known(UnlinkedReason::Unreadable))?;
    let blob = hash(&toplevel, &bytes).ok_or_else(|| known(UnlinkedReason::Unreadable))?;
    let commit = newest_carried(&toplevel, &origin.fetched_into)
        .map_err(|()| known(UnlinkedReason::Unreadable))?
        .ok_or_else(|| known(UnlinkedReason::NotOnHost))?;
    let held = regular_blob_at(&toplevel, &commit, &path)
        .map_err(|()| known(UnlinkedReason::Unreadable))?;
    if held.as_deref() != Some(blob.as_str()) {
        return Err(known(UnlinkedReason::NotOnHost));
    }
    let url = format!(
        "https://github.com/{}/{}/blob/{commit}/{}",
        encode(&origin.owner),
        encode(&origin.name),
        path.split('/').map(encode).collect::<Vec<_>>().join("/"),
    );
    Ok(FileLink::Linked { url, commit, path })
}

/// The read every git command here runs under: no replacement objects, no prompt.
fn read_env() -> Vec<(String, String)> {
    vec![
        ("GIT_NO_REPLACE_OBJECTS".to_owned(), "1".to_owned()),
        ("GIT_TERMINAL_PROMPT".to_owned(), "0".to_owned()),
    ]
}

/// git's standard output where it exited zero, and nothing otherwise.
fn git_ok(repo: &Path, args: &[&str], input: Option<&[u8]>) -> Option<Plain> {
    git::plain(args, repo, &read_env(), input)
        .ok()
        .filter(|output| output.status == 0)
}

/// git's output as one trimmed line, `None` for output that is empty or not UTF-8.
fn line(output: &Plain) -> Option<String> {
    let text = std::str::from_utf8(&output.stdout).ok()?.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// The worktree's repository root, canonical so a symlinked spelling compares equal.
fn toplevel(worktree: &Path) -> Result<PathBuf, Unlinked> {
    let output = git_ok(worktree, &["rev-parse", "--show-toplevel"], None)
        .ok_or_else(Unlinked::unreadable)?;
    let root = line(&output).ok_or_else(Unlinked::unreadable)?;
    std::fs::canonicalize(root).map_err(|_| Unlinked::unreadable())
}

/// `real`'s path inside `toplevel`, `/`-separated.
fn relative(toplevel: &Path, real: &Path) -> Result<String, Unlinked> {
    let inside = real
        .strip_prefix(toplevel)
        .map_err(|_| Unlinked(UnlinkedReason::OutsideRepository, None))?;
    let segments = inside
        .components()
        .map(|component| match component {
            Component::Normal(segment) => segment.to_str(),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(Unlinked::unreadable)?;
    if segments.is_empty() {
        // The repository root itself is a directory, and no blob is one.
        return Err(Unlinked::unreadable());
    }
    Ok(segments.join("/"))
}

/// The GitHub repository the worktree's identity names. `Ok(None)` is an identity that
/// is a local path or a host other than GitHub; `Err` is a read that failed.
fn web_origin(toplevel: &Path) -> Result<Option<WebOrigin>, ()> {
    if let Some(record) = session_at(toplevel)? {
        let fetched_into = vec![record.execution_checkout, record.publication_checkout];
        return Ok(on_github(&record.identity, fetched_into));
    }
    following_origins(toplevel)
}

/// The session record whose worktree is `toplevel`. Any one serves where several name
/// it — a pool slot outlives the sessions that closed on it — because a slot is bound to
/// one identity and one lender, and a reused worktree to its identity. A record this
/// build cannot read is passed over, so one damaged record leaves every other link
/// standing; a directory it cannot list is a failed read, since the worktree may be a
/// session's whose own refs prove nothing.
fn session_at(toplevel: &Path) -> Result<Option<crate::workspace::Record>, ()> {
    let directory = crate::home::sessions_dir().map_err(|_| ())?;
    let entries = match std::fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(absent) if absent.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(()),
    };
    Ok(entries.flatten().find_map(|entry| {
        let name = entry.file_name();
        let token = name.to_str()?.strip_suffix(".json")?;
        let record = crate::workspace::existing(token).ok()??;
        (std::fs::canonicalize(&record.worktree).ok()?.as_path() == toplevel).then_some(record)
    }))
}

/// The identity of a repository no session record names, found the way a registered
/// repository is resolved: a registered checkout answers with its identity, and any
/// other repository by what its `origin` names — a hosted URL is the identity, and a
/// local path is followed to the repository it names.
fn following_origins(toplevel: &Path) -> Result<Option<WebOrigin>, ()> {
    let registry = store::load().map_err(|_| ())?;
    let mut repo = toplevel.to_path_buf();
    for _ in 0..ORIGIN_HOPS {
        if let Some(checkout) = registry.checkouts.values().find(|c| c.path == repo) {
            return Ok(on_github(&checkout.identity, vec![repo]));
        }
        let Some(url) = origin_url(&repo)? else {
            // No origin at all: the repository is its own identity, a local path.
            return Ok(None);
        };
        if store::normalize(&url).hosted.is_some() {
            return Ok(on_github(&url, vec![repo]));
        }
        let local = PathBuf::from(url.strip_prefix("file://").unwrap_or(&url));
        repo = std::fs::canonicalize(repo.join(local)).map_err(|_| ())?;
    }
    Err(())
}

/// `repo`'s `origin` URL: `Ok(None)` where none is configured, `Err` where git could
/// not say.
fn origin_url(repo: &Path) -> Result<Option<String>, ()> {
    let output = git::plain(
        &["config", "--get", "remote.origin.url"],
        repo,
        &read_env(),
        None,
    )
    .map_err(|_| ())?;
    match output.status {
        0 => line(&output).ok_or(()).map(Some),
        // `git config --get` answers 1 for a key that is not set.
        1 => Ok(None),
        _ => Err(()),
    }
}

/// `identity`'s owner and name, where it is a GitHub repository.
fn on_github(identity: &str, fetched_into: Vec<PathBuf>) -> Option<WebOrigin> {
    let hosted = store::normalize(identity).hosted?;
    (hosted.host == "github.com").then_some(WebOrigin {
        owner: hosted.owner,
        name: hosted.name,
        fetched_into,
    })
}

/// The blob id git would store `bytes` under, with no filter applied, so the
/// comparison is of the bytes exactly as read.
fn hash(repo: &Path, bytes: &[u8]) -> Option<String> {
    let output = git_ok(
        repo,
        &["hash-object", "--no-filters", "--stdin"],
        Some(bytes),
    )?;
    line(&output)
}

/// The newest commit on HEAD's first-parent line, HEAD included, that a tip of one of
/// `fetched_into`'s `refs/remotes/origin/*` reaches. `Ok(None)` where none does.
fn newest_carried(toplevel: &Path, fetched_into: &[PathBuf]) -> Result<Option<String>, ()> {
    let mut listed = String::new();
    for repo in fetched_into {
        let refs = git_ok(
            repo,
            &[
                "for-each-ref",
                "--format=%(objectname) %(objecttype)",
                "refs/remotes/origin/",
            ],
            None,
        )
        .ok_or(())?;
        for tip in std::str::from_utf8(&refs.stdout).map_err(|_| ())?.lines() {
            if let Some(commit) = tip.strip_suffix(" commit") {
                listed.push_str(commit);
                listed.push('\n');
            }
        }
    }
    // A tip the worktree cannot read is one it could not have descended from; git
    // answers `<id> commit <size>` for one it can and `<id> missing` otherwise.
    let checked = git_ok(
        toplevel,
        &["cat-file", "--batch-check"],
        Some(listed.as_bytes()),
    )
    .ok_or(())?;
    let tips: Vec<&str> = std::str::from_utf8(&checked.stdout)
        .map_err(|_| ())?
        .lines()
        .filter_map(|answer| match answer.split(' ').collect::<Vec<_>>()[..] {
            [id, "commit", _] => Some(id),
            _ => None,
        })
        .collect();
    if tips.is_empty() {
        return Ok(None);
    }
    // Every first-parent commit no tip reaches is HEAD's unpushed line; the one after
    // them is the newest the origin carries, since a reached commit's ancestors are all
    // reached. Exclusion walks every parent of a tip, never only the first.
    let stdin = format!("HEAD\n--not\n{}\n", tips.join("\n"));
    let unpushed = git_ok(
        toplevel,
        &["rev-list", "--first-parent", "--count", "--stdin"],
        Some(stdin.as_bytes()),
    )
    .and_then(|output| line(&output))
    .and_then(|count| count.parse::<usize>().ok())
    .ok_or(())?;
    let at = format!("HEAD~{unpushed}^{{commit}}");
    let Some(candidate) = git_ok(toplevel, &["rev-parse", "--verify", "--quiet", &at], None)
        .and_then(|output| line(&output))
    else {
        // HEAD's whole first-parent line is unpushed.
        return Ok(None);
    };
    if candidate.len() == 40
        && candidate
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        Ok(Some(candidate))
    } else {
        Err(())
    }
}

/// The blob id `commit` holds at `path` as a regular file, read from the entry in its
/// parent tree by exact name — never through a pattern — and `None` where it holds
/// none there, or holds a symlink or a submodule.
fn regular_blob_at(repo: &Path, commit: &str, path: &str) -> Result<Option<String>, ()> {
    let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
    let tree = format!("{commit}:{parent}");
    let Some(listing) = git_ok(repo, &["ls-tree", "-z", "--full-tree", &tree], None) else {
        // The commit holds no directory there.
        return Ok(None);
    };
    for entry in listing.stdout.split(|&b| b == 0) {
        let Some(tab) = entry.iter().position(|&b| b == b'\t') else {
            continue;
        };
        if &entry[tab + 1..] != name.as_bytes() {
            continue;
        }
        let header = std::str::from_utf8(&entry[..tab]).map_err(|_| ())?;
        let mut fields = header.split(' ');
        let (mode, kind, id) = (fields.next(), fields.next(), fields.next());
        return Ok(match (mode, kind, id) {
            (Some("100644" | "100755"), Some("blob"), Some(id)) => Some(id.to_owned()),
            _ => None,
        });
    }
    Ok(None)
}

/// Percent-encode one URL path segment: everything but RFC 3986's unreserved
/// characters, byte by byte of its UTF-8.
fn encode(segment: &str) -> String {
    segment
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}
