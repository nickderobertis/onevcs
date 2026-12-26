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
//! from the `refs/remotes/origin/*` of the execution checkout it names, which a fetch
//! from the origin wrote. Any other repository is resolved the way a registered one is, and its
//! proof is the remote-tracking refs of the repository whose own `origin` is the
//! identity's. A tip the worktree cannot read is no proof: the clone borrows its
//! execution checkout's objects, so every tip that checkout names is readable.
//!
//! **Nothing here can fail its caller.** Every way an answer is not reached is an
//! [`UnlinkedReason`], because the caller is a dispatch that must neither fail nor wait
//! on a link. And nothing here asks a host: no `gh`, no fetch.
//!
//! [`web_link`] is the other half, for a caller that recorded a repository, a commit, a
//! path or a change number and no longer has the checkout. It proves nothing about what
//! the host carries, so it reads nothing either: the recorded words decide the answer.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{self, Result as Answered};
use crate::gh;
use crate::git::{self, Plain};
use crate::history::ChangeNumber;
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

/// Why [`file_link`] or [`web_link`] answered no link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum UnlinkedReason {
    /// The file, symlinks resolved, is not inside the worktree's repository.
    OutsideRepository,
    /// The repository is a local path, or on a host this build builds no web link for.
    NoWebHost,
    /// No commit the GitHub origin carries holds these bytes at this path.
    NotOnHost,
    /// The file, or git, could not be read.
    Unreadable,
    /// A value of the request cannot be a repository, a revision, a path or a line range.
    /// Only [`web_link`] answers it.
    Invalid,
}

/// What [`web_link`] is asked for: recorded facts about a repository, one page each.
///
/// `repository` is a normalized identity (`host/owner/name`) or any remote address git
/// accepts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
// llmlint: ignore-block[invalid_states_unrepresentable] the shape is the plan's, shared
// with the programs that send it. Its strings are whatever a caller recorded, and one that
// is malformed has to reach `web_link` to be answered `invalid` beside the others.
pub enum LinkRequest {
    /// A file as it stood at a revision.
    File {
        /// Whose file it is.
        repository: String,
        /// A commit id, or a branch or tag name.
        revision: String,
        /// Repository-relative and `/`-separated.
        path: String,
        /// The first and last line to point at: 1-based, inclusive.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines: Option<(u32, u32)>,
    },
    /// One commit.
    Commit {
        /// Whose commit it is.
        repository: String,
        /// The commit's id.
        commit: String,
    },
    /// What `head` holds that `base` does not.
    Compare {
        /// Whose revisions they are.
        repository: String,
        /// The revision compared against.
        base: String,
        /// The revision compared.
        head: String,
    },
    /// A change request.
    Change {
        /// The repository it was opened on.
        repository: String,
        /// Its number there.
        number: ChangeNumber,
    },
}
// llmlint: ignore-end[invalid_states_unrepresentable]

/// What [`web_link`] answers: the page's address, or why there is none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
// llmlint: ignore-block[invalid_states_unrepresentable] the shape is the plan's, shared
// with the programs that read it: a plain address, and the reason vocabulary `file_link`
// answers in too. Only `web_link` makes one, and it keeps both to what is said below.
pub enum LinkAnswer {
    /// The page's address.
    Linked {
        /// Holds nothing of a credential the repository's address carried.
        url: String,
    },
    /// No address was built, and why.
    Unlinked {
        /// [`UnlinkedReason::NoWebHost`] or [`UnlinkedReason::Invalid`].
        reason: UnlinkedReason,
    },
}
// llmlint: ignore-end[invalid_states_unrepresentable]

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

/// The address of the page `request` names, or the reason there is none.
///
/// Decided from the request alone: no host is asked whether the page is there, no git is
/// started, and nothing on this machine is read or written.
pub fn web_link(request: &LinkRequest) -> LinkAnswer {
    match page(request) {
        Ok(url) => LinkAnswer::Linked { url },
        Err(reason) => LinkAnswer::Unlinked { reason },
    }
}

fn page(request: &LinkRequest) -> Result<String, UnlinkedReason> {
    match request {
        LinkRequest::File {
            repository,
            revision,
            path,
            lines,
        } => {
            let on = WebRepository::named(repository)?;
            require(is_revision(revision) && is_tree_path(path))?;
            let page = on.file(revision, path);
            let Some((first, last)) = *lines else {
                return Ok(page);
            };
            require(first >= 1 && first <= last)?;
            // GitHub renders some files, Markdown among them, as documents with no lines
            // to point at. `plain=1` shows any file's source, and changes no other page.
            Ok(if first == last {
                format!("{page}?plain=1#L{first}")
            } else {
                format!("{page}?plain=1#L{first}-L{last}")
            })
        }
        LinkRequest::Commit { repository, commit } => {
            let on = WebRepository::named(repository)?;
            require(is_revision(commit))?;
            Ok(on.at(&format!("commit/{}", encode_segments(commit))))
        }
        LinkRequest::Compare {
            repository,
            base,
            head,
        } => {
            let on = WebRepository::named(repository)?;
            require(is_revision(base) && is_revision(head))?;
            let (base, head) = (encode_segments(base), encode_segments(head));
            Ok(on.at(&format!("compare/{base}...{head}")))
        }
        LinkRequest::Change { repository, number } => {
            let on = WebRepository::named(repository)?;
            Ok(on.at(&format!("pull/{}", number.0)))
        }
    }
}

fn require(well_formed: bool) -> Result<(), UnlinkedReason> {
    well_formed.then_some(()).ok_or(UnlinkedReason::Invalid)
}

/// A repository on the one host this build builds web pages for, and the one place that
/// host's page addresses are spelled.
struct WebRepository {
    owner: String,
    name: String,
}

impl WebRepository {
    /// The repository `address` names, read without touching the filesystem — which is
    /// why this is not `store::normalize`, whose answer for a local path is its real one.
    fn named(address: &str) -> Result<Self, UnlinkedReason> {
        let address = address.trim();
        require(!address.is_empty() && !address.chars().any(char::is_control))?;
        let (host, path) = remote_parts(address)?;
        if !host.eq_ignore_ascii_case(gh::HOST) {
            return Err(UnlinkedReason::NoWebHost);
        }
        let path = path.strip_suffix('/').unwrap_or(path);
        let path = path.strip_suffix(".git").unwrap_or(path);
        let (owner, name) = path.split_once('/').ok_or(UnlinkedReason::Invalid)?;
        let spelled = |text: &str| {
            !matches!(text, "" | "." | "..")
                && text
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        };
        require(spelled(owner) && spelled(name))?;
        Ok(Self {
            owner: owner.to_owned(),
            name: name.to_owned(),
        })
    }

    fn at(&self, page: &str) -> String {
        format!(
            "https://{}/{}/{}/{page}",
            gh::HOST,
            encode(&self.owner),
            encode(&self.name)
        )
    }

    fn file(&self, revision: &str, path: &str) -> String {
        self.at(&format!(
            "blob/{}/{}",
            encode_segments(revision),
            encode_segments(path)
        ))
    }
}

/// The host a repository's address names and the path after it, any user name, password
/// and port left out. A local path, however git lets one be spelled, has no web host.
fn remote_parts(address: &str) -> Result<(&str, &str), UnlinkedReason> {
    if let Some((scheme, rest)) = address.split_once("://") {
        let served = ["https", "http", "ssh", "git", "git+ssh", "ssh+git"];
        if !served.iter().any(|one| scheme.eq_ignore_ascii_case(one)) {
            return Err(UnlinkedReason::NoWebHost);
        }
        let (authority, path) = rest.split_once('/').ok_or(UnlinkedReason::Invalid)?;
        // `?` and `#` end an authority, so what follows an `@` after one is no host.
        require(!authority.contains(['?', '#']))?;
        let host = without_user(authority);
        let host = match host.rsplit_once(':') {
            Some((host, port)) if port.bytes().all(|b| b.is_ascii_digit()) => host,
            _ => host,
        };
        let bracketed = host.starts_with('[') && host.ends_with(']');
        require(!host.is_empty() && (bracketed || !host.contains(':')))?;
        return Ok((host, path));
    }
    // git reads a colon before any slash as `[user@]host:path`, and anything else as a
    // path on this machine.
    let colon = address.find(':').unwrap_or(address.len());
    let slash = address.find('/').unwrap_or(address.len());
    if colon < slash {
        let host = without_user(&address[..colon]);
        let path = &address[colon + 1..];
        require(!host.is_empty())?;
        return Ok((host, path.strip_prefix('/').unwrap_or(path)));
    }
    // An identity is spelled like a relative path, and told from one by its host.
    match address.split_once('/') {
        Some((host, path)) => Ok((host, path)),
        None => Err(UnlinkedReason::NoWebHost),
    }
}

/// `authority` after its user information, which ends at the last `@`: a password may
/// hold one of its own.
fn without_user(authority: &str) -> &str {
    authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host)
}

/// Whether `revision` could be a commit id or the name of a branch or tag, by git's
/// `check-ref-format` rules, asked without starting git.
fn is_revision(revision: &str) -> bool {
    let refused = |c: char| c.is_control() || " ~^:?*[\\".contains(c);
    revision != "@"
        && !revision.starts_with('-')
        && !revision.ends_with('.')
        && !revision.contains("..")
        && !revision.contains("@{")
        && !revision.contains(refused)
        && revision
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock"))
}

/// Whether a git tree could hold a file at `path`.
fn is_tree_path(path: &str) -> bool {
    !path.contains('\0') && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

/// The version of the document `onevcs link` reads and of the one it prints.
const DOCUMENT_VERSION: u32 = 1;

/// What `onevcs link` prints: one answer per request, in order.
#[derive(Serialize)]
pub(crate) struct Answers {
    schema_version: u32,
    answers: Vec<LinkAnswer>,
}

impl Answers {
    pub(crate) fn new(answers: Vec<LinkAnswer>) -> Self {
        Self {
            schema_version: DOCUMENT_VERSION,
            answers,
        }
    }
}

/// The requests of the document `onevcs link` read.
///
/// A refusal says where the document is wrong and never quotes it: serde's own message
/// repeats the value it refused, and a repository's address can hold a credential.
pub(crate) fn requests(document: &[u8]) -> Answered<Vec<LinkRequest>> {
    let document: serde_json::Value = serde_json::from_slice(document).map_err(|e| {
        error::invalid(format!(
            "standard input is not JSON: line {}, column {}",
            e.line(),
            e.column()
        ))
    })?;
    let version = document.get("schema_version").and_then(|v| v.as_u64());
    if version != Some(DOCUMENT_VERSION.into()) {
        return Err(error::invalid(format!(
            "standard input must be an object whose `schema_version` is {DOCUMENT_VERSION}, \
             the one version this build reads"
        )));
    }
    let requests = document
        .get("requests")
        .and_then(|requests| requests.as_array())
        .ok_or_else(|| error::invalid("standard input has no `requests` list"))?;
    requests
        .iter()
        .enumerate()
        .map(|(index, request)| {
            LinkRequest::deserialize(request).map_err(|_| {
                error::invalid(format!(
                    "requests[{index}] is not a link request: it needs a `repository` and a \
                     `kind`, which is `file` (with `revision`, `path` and optionally `lines`, \
                     a pair of line numbers), `commit` (with `commit`), `compare` (with `base` \
                     and `head`) or `change` (with `number`, 1 or more)"
                ))
            })
        })
        .collect()
}

/// The repository on GitHub a worktree's identity names, and the repository whose
/// `refs/remotes/origin/*` were fetched from it.
struct WebOrigin {
    repository: WebRepository,
    fetched_into: PathBuf,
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
    let url = origin.repository.file(&commit, &path);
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
        // The checkout the clone borrows objects from, so every tip it names is
        // readable from the worktree.
        return Ok(on_github(&record.identity, record.execution_checkout));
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
            return Ok(on_github(&checkout.identity, repo));
        }
        let Some(url) = origin_url(&repo)? else {
            // No origin at all: the repository is its own identity, a local path.
            return Ok(None);
        };
        if store::normalize(&url).hosted.is_some() {
            return Ok(on_github(&url, repo));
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
fn on_github(identity: &str, fetched_into: PathBuf) -> Option<WebOrigin> {
    let hosted = store::normalize(identity).hosted?;
    (hosted.host == gh::HOST).then_some(WebOrigin {
        repository: WebRepository {
            owner: hosted.owner,
            name: hosted.name,
        },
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

/// The newest commit on HEAD's first-parent line, HEAD included, that a tip of
/// `fetched_into`'s `refs/remotes/origin/*` reaches. `Ok(None)` where none does.
fn newest_carried(toplevel: &Path, fetched_into: &Path) -> Result<Option<String>, ()> {
    let refs = git_ok(
        fetched_into,
        &[
            "for-each-ref",
            "--format=%(objectname) %(objecttype)",
            "refs/remotes/origin/",
        ],
        None,
    )
    .ok_or(())?;
    let listed: String = std::str::from_utf8(&refs.stdout)
        .map_err(|_| ())?
        .lines()
        .filter_map(|tip| tip.strip_suffix(" commit"))
        .map(|tip| format!("{tip}\n"))
        .collect();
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

/// [`encode`] each `/`-separated segment of `path`, the separators kept.
fn encode_segments(path: &str) -> String {
    path.split('/').map(encode).collect::<Vec<_>>().join("/")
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
