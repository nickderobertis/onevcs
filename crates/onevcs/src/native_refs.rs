//! Scoped, in-process ref reads for ordinary SHA-1 files-backend repositories.
//!
//! Noncanonical raw values and unsupported Git contexts delegate to the executable.
//! Ref values never persist: each recovery query builds a fresh snapshot.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

struct Snapshot {
    repository: git2::Repository,
    tips: BTreeMap<String, git2::Oid>,
    symbolic: BTreeMap<String, String>,
    worktrees: Vec<(PathBuf, Option<String>)>,
    objects: PathBuf,
    #[cfg(unix)]
    directory: PathBuf,
    #[cfg(unix)]
    common: PathBuf,
    /// Each [`remote_digest`] this snapshot answered, by remote and the head left out.
    remote_digests: RefCell<HashMap<(String, String), String>>,
}
/// A repository, and the store it is lent where it is lent one.
type Lending = (PathBuf, Option<PathBuf>);
thread_local! {
    static TURNS: RefCell<HashMap<PathBuf, crate::checkout_reads::Turn>> = RefCell::new(HashMap::new());
    static OBJECT_REPOSITORIES: RefCell<HashMap<(PathBuf, Option<PathBuf>), git2::Repository>> = RefCell::new(HashMap::new());
    static SNAPSHOTS: RefCell<HashMap<PathBuf,Option<Snapshot>>> = RefCell::new(HashMap::new());
    /// One object store read on its own, by its path, for every repository that
    /// borrows it.
    static STORES: RefCell<HashMap<PathBuf, Option<git2::Repository>>> = RefCell::new(HashMap::new());
    /// The stores a repository borrows, as its alternates name them.
    static BORROWED: RefCell<HashMap<Lending, Vec<PathBuf>>> = RefCell::new(HashMap::new());
    /// Each snapshot's configuration as it read it, frozen: every read of it is of
    /// that one reading, rather than a fresh look at every file it came from.
    static CONFIGURATIONS: RefCell<HashMap<PathBuf, git2::Config>> = RefCell::new(HashMap::new());
    /// Every path resolved within one read, and what it resolved to.
    static CANONICAL: RefCell<HashMap<PathBuf, Option<PathBuf>>> = RefCell::new(HashMap::new());
}
pub(crate) fn clear() {
    #[cfg(test)]
    clear_race::before_clear();
    // Closed here, inside the read that opened them, so what a read costs its caller
    // is all of it: nothing it opened outlives it or waits for anything later.
    crate::native_objects::clear();
    CONFIGURATIONS.with(|configurations| configurations.borrow_mut().clear());
    SNAPSHOTS.with(|snapshots| snapshots.borrow_mut().clear());
    OBJECT_REPOSITORIES.with(|repositories| repositories.borrow_mut().clear());
    STORES.with(|stores| stores.borrow_mut().clear());
    BORROWED.with(|borrowed| borrowed.borrow_mut().clear());
    CANONICAL.with(|canonical| canonical.borrow_mut().clear());
    TURNS.with(|turns| turns.borrow_mut().clear());
}
/// `std::fs::canonicalize`, resolved once per path within a read.
///
/// A read asks the same repositories' paths, and the long prefix they share, to be
/// resolved again and again, and each resolution reads every component's link. So a
/// path is resolved from its parent's resolution: a last component that is a link is
/// resolved whole as before, and one that is not is the parent's resolution with
/// that name — which is what resolving it whole answers. A relative path, or one
/// naming `.` or `..`, is resolved whole every time, and outside a read nothing is
/// remembered.
pub(crate) fn canonical(path: &Path) -> Option<PathBuf> {
    use std::path::Component;
    if !crate::recovery_cache::enabled()
        || !path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, Component::CurDir | Component::ParentDir))
    {
        return std::fs::canonicalize(path).ok();
    }
    if let Some(known) = CANONICAL.with(|canonical| canonical.borrow().get(path).cloned()) {
        return known;
    }
    let resolved = match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => canonical(parent).and_then(|parent| {
            let candidate = parent.join(name);
            match std::fs::symlink_metadata(&candidate) {
                Ok(meta) if meta.file_type().is_symlink() => std::fs::canonicalize(&candidate).ok(),
                Ok(_) => Some(candidate),
                Err(_) => None,
            }
        }),
        _ => std::fs::canonicalize(path).ok(),
    };
    CANONICAL.with(|canonical| {
        canonical
            .borrow_mut()
            .insert(path.to_owned(), resolved.clone())
    });
    resolved
}
// Native repository handles must close before their read turns: on Windows an
// open object store can itself keep a disposable clone from being removed.
fn keep_turn(path: &Path) -> Option<Option<crate::checkout_reads::Turn>> {
    let turn = crate::checkout_reads::checkout(path).ok()?;
    if crate::recovery_cache::enabled() {
        if let Some(turn) = &turn {
            TURNS.with(|turns| {
                turns
                    .borrow_mut()
                    .entry(path.to_owned())
                    .or_insert_with(|| turn.clone());
            });
        }
    }
    Some(turn)
}

fn read<T>(repo: &Path, choose: impl FnOnce(&Snapshot) -> Option<T>) -> Option<T> {
    if !crate::recovery_cache::enabled() {
        return None;
    }
    let _turn = keep_turn(repo)?;
    SNAPSHOTS.with(|snapshots| {
        let mut snapshots = snapshots.borrow_mut();
        let snapshot = snapshots
            .entry(repo.to_owned())
            .or_insert_with(|| settled_snapshot(repo).and_then(|built| kept(repo, built)))
            .as_ref()?;
        choose(snapshot)
    })
}
pub(crate) fn is_repo(repo: &Path) -> Option<bool> {
    read(repo, |_| Some(true))
}
pub(crate) fn objects_dir(repo: &Path) -> Option<PathBuf> {
    read(repo, |snapshot| Some(snapshot.objects.clone()))
}
#[cfg(unix)]
pub(crate) fn layout(repo: &Path) -> Option<(PathBuf, PathBuf)> {
    read(repo, |snapshot| {
        Some((snapshot.directory.clone(), snapshot.common.clone()))
    })
}
// The configuration readers below share one rule: an entry's value is read only once
// `has_value()` says it has one. A bare `key` line is valid git, and git2 panics
// reading the value of an entry that has none.
#[cfg(unix)]
pub(crate) fn configuration(repo: &Path) -> Option<String> {
    read(repo, |snapshot| {
        let _ = snapshot;
        frozen(repo, rendered)
    })
}

/// A configuration as [`configuration`] renders it, or `None` where it includes another
/// file.
#[cfg(unix)]
fn rendered(configuration: &git2::Config) -> Option<String> {
    let mut output = String::new();
    let mut entries = configuration.entries(None).ok()?;
    while let Some(entry) = entries.next() {
        let entry = entry.ok()?;
        let name = entry.name().ok()?;
        if name.starts_with("include.") || name.starts_with("includeif.") {
            return None;
        }
        // A valueless entry is rendered as `git config --null --list` renders
        // one: its name alone, with no newline, so the two renderings agree and
        // the entry still moves the fingerprint.
        if entry.has_value() {
            output.push_str(&format!(
                "native:{:?}\0{name}\n{}\0",
                entry.level(),
                entry.value().ok()?
            ));
        } else {
            output.push_str(&format!("native:{:?}\0{name}\0", entry.level()));
        }
    }
    Some(output)
}

/// A worktree's git directory and common directory, and its configuration rendered as
/// [`configuration`] renders it, read without a snapshot of its refs: for a question
/// about the worktree's files, which no ref answers.
#[cfg(unix)]
pub(crate) fn worktree_setting(worktree: &Path) -> Option<((PathBuf, PathBuf), String)> {
    let repo = git2::Repository::open(worktree).ok()?;
    if repo.is_bare() || canonical(repo.workdir()?)? != canonical(worktree)? {
        return None;
    }
    let layout = (canonical(repo.path())?, canonical(repo.commondir())?);
    let configuration = rendered(&repo.config().ok()?.snapshot().ok()?)?;
    Some((layout, configuration))
}
/// `read` asked of the configuration a repository's snapshot froze.
fn frozen<T>(repo: &Path, read: impl FnOnce(&git2::Config) -> Option<T>) -> Option<T> {
    CONFIGURATIONS.with(|configurations| read(configurations.borrow().get(repo)?))
}
pub(crate) fn remote_url(repo: &Path, remote: &str) -> Option<String> {
    read(repo, |snapshot| {
        let _ = snapshot;
        frozen(repo, |configuration| {
            let mut entries = configuration.entries(None).ok()?;
            let key = format!("remote.{remote}.url");
            let mut url = None;
            while let Some(entry) = entries.next() {
                let entry = entry.ok()?;
                let name = entry.name().ok()?;
                if name.starts_with("include.")
                    || name.starts_with("includeif.")
                    || name.starts_with("url.")
                {
                    return None;
                }
                if name == key {
                    if url.is_some() {
                        return None;
                    }
                    // A valueless URL is answered as the empty one it is, which
                    // `git::remote_url` refuses as unusable and `git::has_remote` still
                    // reads as a remote that is configured.
                    url = Some(if entry.has_value() {
                        entry.value().ok()?.trim().to_owned()
                    } else {
                        String::new()
                    });
                }
            }
            url
        })
    })
}
/// The value a repository's own configuration file gives `key` — `Some(None)` where it
/// sets none — read without a process and outside any read, or `None` where the file
/// could answer differently than `git config --local --get` does.
///
/// Every session operation asks a lender this, so each asking was a process. It reads
/// the one file that command reads and declines what could make the two disagree: a
/// file that does not parse, an include (which that command does not follow), a key
/// set twice, and a key with no value. `key` is a section
/// and a variable with no subsection, as the retention keys are, so it is matched
/// without regard to case as git matches both.
pub(crate) fn local_value(repo: &Path, key: &str) -> Option<Option<String>> {
    let repository = git2::Repository::open(repo).ok()?;
    let file = git2::Config::open(&repository.commondir().join("config")).ok()?;
    let mut entries = file.entries(None).ok()?;
    let mut value = None;
    while let Some(entry) = entries.next() {
        let entry = entry.ok()?;
        let name = entry.name().ok()?;
        // Opened alone, the file's includes are still read, and `--local` reads none.
        if name.starts_with("include.") || name.starts_with("includeif.") {
            return None;
        }
        if name.eq_ignore_ascii_case(key) {
            // Asked first: git2 panics reading the value of a key that has none.
            if value.is_some() || !entry.has_value() {
                return None;
            }
            value = Some(entry.value().ok()?.trim().to_owned());
        }
    }
    Some(value)
}
pub(crate) fn symbolic(repo: &Path, name: &str) -> Option<Option<String>> {
    read(repo, |snapshot| Some(snapshot.symbolic.get(name).cloned()))
}
pub(crate) fn tip(repo: &Path, name: &str) -> Option<Option<String>> {
    tip_with_objects(repo, name, None)
}
pub(crate) fn tip_with_objects(
    repo: &Path,
    name: &str,
    borrowing: Option<&Path>,
) -> Option<Option<String>> {
    if borrowing.is_some_and(|path| {
        !path.is_absolute()
            || path
                .to_str()
                .is_none_or(|path| path.contains([':', '"', '\n']))
    }) {
        return None;
    }
    if crate::git::ObjectId::parse(name).is_some() || !crate::git::plainly_a_ref_name(name) {
        return None;
    }
    // Git also resolves pseudorefs directly under .git, including merge state.
    // Their values are mutable and are not part of the refs snapshot.
    if name == "@" {
        return None;
    }
    if name != "HEAD" && !name.starts_with("refs/") {
        match std::fs::symlink_metadata(repo.join(".git").join(name)) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            _ => return None,
        }
    }
    let oid = read(repo, |snapshot| {
        Some(
            [
                name.to_owned(),
                format!("refs/{name}"),
                format!("refs/tags/{name}"),
                format!("refs/heads/{name}"),
                format!("refs/remotes/{name}"),
                format!("refs/remotes/{name}/HEAD"),
            ]
            .iter()
            .find_map(|candidate| snapshot.tips.get(candidate).copied()),
        )
    })?;
    Some(oid.and_then(|oid| {
        with_objects(repo, borrowing, |repository| {
            repository
                .find_object(oid, None)
                .ok()?
                .peel_to_commit()
                .ok()
                .map(|commit| commit.id().to_string())
        })
    }))
}

/// The branch `git ls-remote --symref <remote> HEAD` reports the remote's HEAD
/// names, read from the remote's own refs where the remote is a bare repository on
/// this filesystem — or `None`, for git to answer.
///
/// A checkout with no `<remote>/HEAD` asks its remote on every read of its default
/// branch, and for a remote on this host that is two processes (`ls-remote` and the
/// `upload-pack` it starts) to read one file. The remote's HEAD is read afresh on
/// every asking, so a HEAD moved there is what the next read reports. Only the plain
/// case is answered: a URL that is a path, with no protocol policy, upload-pack or
/// helper this checkout names for it; a bare repository there with no `.git` beside
/// it, whose configuration (and this user's) sets nothing about what it advertises;
/// and a HEAD naming a branch that exists and is not itself symbolic. Anything else —
/// a dangling HEAD among it, which git versions advertise differently — is git's.
pub(crate) fn advertised_head(repo: &Path, remote: &str) -> Option<String> {
    let remote = local_remote(repo, remote)?;
    let head = remote.find_reference("HEAD").ok()?;
    let target = head.symbolic_target().ok().flatten()?;
    let branch = target.strip_prefix("refs/heads/")?;
    let reference = remote.find_reference(target).ok()?;
    (reference.kind() == Some(git2::ReferenceType::Direct)).then(|| branch.to_owned())
}

/// The commit `git ls-remote <remote> refs/heads/<branch>` would advertise, read from
/// the remote's own refs under exactly the conditions [`advertised_head`] reads its
/// HEAD under: `Some(None)` for a branch the remote does not have, and `None` for git
/// to answer. A branch whose ref is symbolic is git's too.
pub(crate) fn advertised_tip(repo: &Path, remote: &str, branch: &str) -> Option<Option<String>> {
    advertised_tips(repo, remote)?.tip(branch)
}

/// One local remote opened once, for asking where several of its branches stand.
pub(crate) struct AdvertisedTips(git2::Repository);

impl AdvertisedTips {
    /// [`advertised_tip`] of one branch: `None` for git to answer, and `Some(None)` for
    /// a branch this remote does not have.
    pub(crate) fn tip(&self, branch: &str) -> Option<Option<String>> {
        let reference = match self.0.find_reference(&format!("refs/heads/{branch}")) {
            Ok(reference) => reference,
            Err(missing) if missing.code() == git2::ErrorCode::NotFound => return Some(None),
            Err(_) => return None,
        };
        (reference.kind() == Some(git2::ReferenceType::Direct))
            .then(|| reference.target().map(|id| id.to_string()))
    }
}

/// The remote [`AdvertisedTips`] asks, under the conditions [`advertised_head`] reads one.
pub(crate) fn advertised_tips(repo: &Path, remote: &str) -> Option<AdvertisedTips> {
    local_remote(repo, remote).map(AdvertisedTips)
}

/// Whether `remote`'s URL is a path on this filesystem, so asking it reaches no network.
pub(crate) fn remote_on_this_filesystem(repo: &Path, remote: &str) -> bool {
    remote_url(repo, remote).is_some_and(|url| {
        !url.contains("://")
            && !url.contains("::")
            && (Path::new(&url).is_absolute() || !url.contains(':'))
    })
}

/// The bare repository on this filesystem `remote` names, opened, where what it
/// advertises is nothing but its own refs — or `None`, for git to answer.
fn local_remote(repo: &Path, remote: &str) -> Option<git2::Repository> {
    let rerouted = frozen_after_read(repo, |configuration| {
        let mut entries = configuration.entries(None).ok()?;
        let own = format!("remote.{}.", remote.to_ascii_lowercase());
        while let Some(entry) = entries.next() {
            let name = entry.ok()?.name().ok()?.to_ascii_lowercase();
            if name.starts_with("protocol.")
                || name == format!("{own}uploadpack")
                || name == format!("{own}vcs")
            {
                return Some(true);
            }
        }
        Some(false)
    })?;
    let url = remote_url(repo, remote)?;
    let path = Path::new(&url);
    if rerouted
        || url.contains("://")
        || url.contains("::")
        || (!path.is_absolute() && url.contains(':'))
    {
        return None;
    }
    // git reads `<path>/.git` before `<path>` itself.
    let directory = repo.join(path);
    if std::fs::symlink_metadata(directory.join(".git")).is_ok() {
        return None;
    }
    let remote = git2::Repository::open_bare(&directory).ok()?;
    let configuration = remote.config().ok()?.snapshot().ok()?;
    let mut entries = configuration.entries(None).ok()?;
    while let Some(entry) = entries.next() {
        let name = entry.ok()?.name().ok()?.to_ascii_lowercase();
        if name.starts_with("uploadpack.") || name.starts_with("transfer.") {
            return None;
        }
    }
    drop(entries);
    drop(configuration);
    Some(remote)
}

/// [`frozen`], for a repository whose snapshot this read has taken.
fn frozen_after_read<T>(repo: &Path, ask: impl FnOnce(&git2::Config) -> Option<T>) -> Option<T> {
    read(repo, |_| Some(()))?;
    frozen(repo, ask)
}

/// `args` with every revision a ref names spelled as the commit this read's snapshot
/// resolves it to, where any is, for the reads whose answer is the same either way.
///
/// A read naming a branch is keyed by nothing that says where the branch stands, so
/// neither a proof nor an in-process answer can be made of it, and every caller that
/// asks it again starts git again. Spelled by the commit, the read is one about
/// objects alone: a later read whose refs have not moved spells it the same and is
/// answered without a process, and one whose refs have moved spells a different
/// commit. Only reads that peel what they name to a commit (or its tree) and print no
/// name are spelled again — a log, a count, an ancestry, a merge base, a diff of two
/// revisions, and an existence or `--verify` of a peeled commit; a pathspec, an option
/// and its value, a name this snapshot does not resolve, and every other command are
/// left as they were asked.
// llmlint: ignore[changed_behavior_has_e2e] the public reads reach this with branch
// names, which `tests/e2e/repeated_reads.rs` drives. What it leaves alone — a bare tag
// or name under `--verify`, a reflog walk, a symmetric range, a name-printing format, a
// fork point, an option's value, a pathspec — reaches git exactly as asked, and most of
// those shapes are ones no public read sends, so no journey reaches them;
// `tests::a_read_naming_a_ref_is_spelled_by_its_commit_only_where_git_answers_the_same`
// holds each to real git's own answer instead.
pub(crate) fn pinned(
    args: &[&str],
    cwd: Option<&Path>,
    env: &[(String, String)],
) -> Option<Vec<String>> {
    if !crate::recovery_cache::enabled() {
        return None;
    }
    let cwd = cwd?;
    let borrowing = lent(env)?;
    let (command, rest) = args.split_first()?;
    // The suffixes a revision may carry, and whether it must carry one: an existence
    // or a `--verify` of a bare name answers about the object the ref holds, which for
    // an annotated tag is not the commit it peels to.
    let (suffixes, peeled): (&[&str], bool) = match (*command, rest.first().copied()) {
        ("cat-file", Some("-e")) => (&["^{commit}"], true),
        ("rev-parse", Some("--verify")) => (&["^{commit}", "^{tree}"], true),
        ("merge-base" | "diff" | "log" | "rev-list", _) => (&[], false),
        _ => return None,
    };
    // What reads a ref's history or prints a ref's name answers by the name itself.
    if rest.iter().any(|arg| {
        matches!(
            *arg,
            "-g" | "--walk-reflogs" | "--fork-point" | "--source" | "--all" | "--branches"
        ) || arg.starts_with("--decorate")
            || ((arg.starts_with("--format") || arg.starts_with("--pretty"))
                && ["%d", "%D", "%S", "%g"]
                    .iter()
                    .any(|code| arg.contains(code)))
    }) {
        return None;
    }
    let pin = |name: &str| -> Option<String> {
        if name.is_empty() || crate::git::ObjectId::parse(name).is_some() {
            return None;
        }
        tip_with_objects(cwd, name, borrowing).flatten()
    };
    let revision = |arg: &str| -> Option<String> {
        if let Some((from, to)) = arg.split_once("..") {
            if from.is_empty() || to.is_empty() || to.starts_with('.') {
                return None;
            }
            let (pinned_from, pinned_to) = (pin(from), pin(to));
            if pinned_from.is_none() && pinned_to.is_none() {
                return None;
            }
            return Some(format!(
                "{}..{}",
                pinned_from.as_deref().unwrap_or(from),
                pinned_to.as_deref().unwrap_or(to)
            ));
        }
        let (name, suffix) = suffixes
            .iter()
            .find_map(|suffix| Some((arg.strip_suffix(suffix)?, *suffix)))
            .or((!peeled).then_some((arg, "")))?;
        Some(format!("{}{suffix}", pin(name)?))
    };
    let mut spelled = vec![(*command).to_owned()];
    let mut changed = false;
    let mut value = false;
    let mut paths = false;
    for arg in rest {
        if paths || value || arg.starts_with('-') || arg.starts_with(':') {
            paths |= *arg == "--";
            value = *arg == "-n";
            spelled.push((*arg).to_owned());
            continue;
        }
        match revision(arg) {
            Some(pinned) => {
                changed = true;
                spelled.push(pinned);
            }
            None => spelled.push((*arg).to_owned()),
        }
    }
    changed.then_some(spelled)
}

pub(crate) fn raw_tip(repo: &Path, name: &str) -> Option<Option<String>> {
    read(repo, |snapshot| {
        Some(snapshot.tips.get(name).map(git2::Oid::to_string))
    })
}
pub(crate) fn heads(repo: &Path) -> Option<Vec<(String, String)>> {
    read(repo, |snapshot| {
        let mut heads = Vec::new();
        for (reference, tip) in &snapshot.tips {
            let Some(branch) = reference.strip_prefix("refs/heads/") else {
                continue;
            };
            // Git chooses a longer abbreviation where a tag/remote/pseudoref
            // collides. Delegate those formatting cases rather than change names.
            if branch == "HEAD"
                || [
                    format!("refs/{branch}"),
                    format!("refs/tags/{branch}"),
                    format!("refs/remotes/{branch}"),
                    format!("refs/remotes/{branch}/HEAD"),
                ]
                .iter()
                .any(|name| snapshot.tips.contains_key(name))
            {
                return None;
            }
            heads.push((branch.to_owned(), tip.to_string()));
        }
        Some(heads)
    })
}
pub(crate) fn remote_heads(repo: &Path, remote: &str) -> Option<BTreeMap<String, String>> {
    let prefix = format!("refs/remotes/{remote}/");
    read(repo, |snapshot| {
        Some(
            snapshot
                .tips
                .iter()
                .filter_map(|(name, tip)| {
                    let name = name.strip_prefix(&prefix)?;
                    (name != "HEAD").then(|| (name.to_owned(), tip.to_string()))
                })
                .collect(),
        )
    })
}
/// A digest of `remote`'s heads other than `HEAD` and `except`: each name and its tip in
/// name order, as [`remote_heads`] lists them. Asked once per branch a read records, of
/// one snapshot, so the snapshot keeps each answer it gives.
pub(crate) fn remote_digest(repo: &Path, remote: &str, except: &str) -> Option<String> {
    use sha2::{Digest, Sha256};
    read(repo, |snapshot| {
        let key = (remote.to_owned(), except.to_owned());
        if let Some(digest) = snapshot.remote_digests.borrow().get(&key) {
            return Some(digest.clone());
        }
        let prefix = format!("refs/remotes/{remote}/");
        let mut hasher = Sha256::new();
        let mut hex = [0_u8; 40];
        for (name, tip) in snapshot.tips.range(prefix.clone()..) {
            let Some(name) = name.strip_prefix(&prefix) else {
                break;
            };
            if name == "HEAD" || name == except {
                continue;
            }
            for (at, byte) in tip.as_bytes().iter().enumerate() {
                hex[at * 2] = b"0123456789abcdef"[usize::from(byte >> 4)];
                hex[at * 2 + 1] = b"0123456789abcdef"[usize::from(byte & 0x0f)];
            }
            hasher.update(name.as_bytes());
            hasher.update([0]);
            hasher.update(&hex[..tip.as_bytes().len() * 2]);
            hasher.update([0]);
        }
        let digest = format!("{:x}", hasher.finalize());
        snapshot
            .remote_digests
            .borrow_mut()
            .insert(key, digest.clone());
        Some(digest)
    })
}
pub(crate) fn worktrees(repo: &Path) -> Option<Vec<(PathBuf, Option<String>)>> {
    read(repo, |snapshot| Some(snapshot.worktrees.clone()))
}
pub(crate) fn remote_tips(repo: &Path, remote: &str) -> Option<BTreeSet<String>> {
    let prefix = format!("refs/remotes/{remote}/");
    read(repo, |snapshot| {
        Some(
            snapshot
                .tips
                .iter()
                .filter(|(name, _)| name.starts_with(&prefix))
                .map(|(_, tip)| tip.to_string())
                .collect(),
        )
    })
}
/// Open each object context once within a read, keeping borrowed stores separate.
/// Every cached proof still hashes its directly named objects within each read.
pub(crate) fn with_objects<T>(
    at: &Path,
    borrowing: Option<&Path>,
    choose: impl FnOnce(&git2::Repository) -> Option<T>,
) -> Option<T> {
    let _turn = keep_turn(at)?;
    let borrowing = beyond_alternates(at, borrowing);
    let mut choose = Some(choose);
    if borrowing.is_none() {
        if let Some(answer) = read(at, |snapshot| Some(choose.take()?(&snapshot.repository))) {
            return answer;
        }
    }
    let choose = choose?;
    OBJECT_REPOSITORIES.with(|repositories| {
        let mut repositories = repositories.borrow_mut();
        let key = (at.to_owned(), borrowing.map(Path::to_owned));
        if !repositories.contains_key(&key) {
            let repository = git2::Repository::open(at).ok()?;
            if let Some(path) = borrowing {
                repository
                    .odb()
                    .ok()?
                    .add_disk_alternate(path.to_str()?)
                    .ok()?;
            }
            repositories.insert(key.clone(), repository);
        }
        choose(repositories.get(&key)?)
    })
}
/// [`with_objects`], asked first of a store the repository borrows where every
/// object `named` is in it.
///
/// A repository reads every object of the stores it borrows, so a walk from objects a
/// borrowed store holds reaches the same objects there as in the repository — the
/// parents a commit names are part of its content — and answers the same; and every
/// clone of one identity borrows the same checkout's store, which read once for all of
/// them is read once rather than once per clone. A store that cannot answer — it
/// lacks a named object, or the walk meets one it does not hold — leaves the question
/// to the repository itself.
pub(crate) fn with_objects_holding<T>(
    at: &Path,
    borrowing: Option<&Path>,
    named: &[git2::Oid],
    choose: impl Fn(&git2::Repository) -> Option<T>,
) -> Option<T> {
    let _turn = keep_turn(at)?;
    for store in borrowed(at, borrowing) {
        let answer = with_store(&store, |repository| {
            let odb = repository.odb().ok()?;
            named
                .iter()
                .all(|id| odb.exists_ext(*id, git2::OdbLookupFlags::NO_REFRESH))
                .then(|| choose(repository))
                .flatten()
        });
        if answer.is_some() {
            return answer;
        }
    }
    with_objects(at, borrowing, choose)
}
/// One store's objects, and only its own and its alternates', read through a
/// repository opened on nothing else, once within a read.
pub(crate) fn with_store<T>(
    store: &Path,
    choose: impl FnOnce(&git2::Repository) -> Option<T>,
) -> Option<T> {
    let _turn = keep_turn(store)?;
    STORES.with(|stores| {
        let mut stores = stores.borrow_mut();
        let repository = stores
            .entry(store.to_owned())
            .or_insert_with(|| {
                let odb = git2::Odb::new().ok()?;
                odb.add_disk_alternate(store.to_str()?).ok()?;
                git2::Repository::from_odb(odb).ok()
            })
            .as_ref()?;
        choose(repository)
    })
}
/// The store `at` is lent, where it is not one `at` already reads through its own
/// alternates: lending a repository a store it borrows already changes no object it
/// can read, so it is read through the same repository rather than a second one.
pub(crate) fn beyond_alternates<'a>(at: &Path, borrowing: Option<&'a Path>) -> Option<&'a Path> {
    borrowing.filter(|lent| {
        let lent_canonical = canonical(lent);
        !borrowed(at, None).iter().any(|alternate| {
            alternate == lent
                || (lent_canonical.is_some() && canonical(alternate) == lent_canonical)
        })
    })
}
/// The stores `at` reads besides its own, by absolute path: its alternates, and the
/// one it is lent.
pub(crate) fn borrowed(at: &Path, borrowing: Option<&Path>) -> Vec<PathBuf> {
    let key = (at.to_owned(), borrowing.map(Path::to_owned));
    if let Some(known) = BORROWED.with(|borrowed| borrowed.borrow().get(&key).cloned()) {
        return known;
    }
    let mut stores: Vec<PathBuf> = objects_dir(at)
        .and_then(|objects| std::fs::read_to_string(objects.join("info/alternates")).ok())
        .map(|raw| {
            raw.lines()
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .collect()
        })
        .unwrap_or_default();
    if let Some(lent) = borrowing {
        if !stores.iter().any(|store| store == lent) {
            stores.push(lent.to_owned());
        }
    }
    BORROWED.with(|borrowed| borrowed.borrow_mut().insert(key, stores.clone()));
    stores
}
fn with_object_repository<T>(
    at: &Path,
    env: &[(String, String)],
    named: &[git2::Oid],
    choose: impl Fn(&git2::Repository) -> Option<T>,
) -> Option<T> {
    read(at, |_| Some(()))?;
    with_objects_holding(at, lent(env)?, named, choose)
}
/// The one store an environment lends, where it lends nothing else: `Some(None)` for
/// none, `None` for an environment this does not read.
fn lent(env: &[(String, String)]) -> Option<Option<&Path>> {
    match env {
        [] => Some(None),
        [(name, path)]
            if name == "GIT_ALTERNATE_OBJECT_DIRECTORIES"
                && Path::new(path).is_absolute()
                && !path.contains([':', '"', '\n']) =>
        {
            Some(Some(Path::new(path)))
        }
        _ => None,
    }
}
pub(crate) fn has_commit(at: &Path, env: &[(String, String)], name: &str) -> Option<bool> {
    crate::git::ObjectId::parse(name)?;
    let named = [git2::Oid::from_str(name).ok()?];
    with_object_repository(at, env, &named, |repository| {
        let oid = git2::Oid::from_str(name).ok()?;
        let present = repository
            .find_object(oid, None)
            .and_then(|object| object.peel_to_commit())
            .is_ok();
        Some(present)
    })
}
pub(crate) fn is_ancestor(
    at: &Path,
    env: &[(String, String)],
    ancestor: &str,
    descendant: &str,
) -> Option<bool> {
    crate::git::ObjectId::parse(ancestor)?;
    crate::git::ObjectId::parse(descendant)?;
    read(at, |_| Some(()))?;
    let named = [
        git2::Oid::from_str(ancestor).ok()?,
        git2::Oid::from_str(descendant).ok()?,
    ];
    if let Some(answer) = lent(env)
        .filter(|borrowing| crate::recovery_cache::readable_in_process(at, *borrowing))
        .and_then(|borrowing| crate::native_objects::is_ancestor(at, borrowing, named[0], named[1]))
    {
        return Some(answer);
    }
    with_object_repository(at, env, &named, |repository| {
        let ancestor = repository
            .find_object(git2::Oid::from_str(ancestor).ok()?, None)
            .ok()?
            .peel_to_commit()
            .ok()?
            .id();
        let descendant = repository
            .find_object(git2::Oid::from_str(descendant).ok()?, None)
            .ok()?
            .peel_to_commit()
            .ok()?
            .id();
        if ancestor == descendant {
            Some(true)
        } else {
            repository.graph_descendant_of(descendant, ancestor).ok()
        }
    })
}

/// A snapshot built here or on another thread, kept as this thread's with its
/// repository's configuration frozen beside it, or `None` where that configuration
/// changes what a ref name means or where refs are kept.
fn kept(repo: &Path, snapshot: Snapshot) -> Option<Snapshot> {
    let configuration = snapshot.repository.config().ok()?.snapshot().ok()?;
    for key in [
        "core.worktree",
        "core.warnAmbiguousRefs",
        "extensions.refStorage",
        "extensions.objectFormat",
    ] {
        match configuration.get_entry(key) {
            Err(error) if error.code() == git2::ErrorCode::NotFound => (),
            _ => return None,
        }
    }
    CONFIGURATIONS.with(|configurations| {
        configurations
            .borrow_mut()
            .insert(repo.to_owned(), configuration)
    });
    Some(snapshot)
}

/// Snapshot several repositories at once, ahead of a read that asks them one by one: each
/// is built on a thread of its own, as [`read`] would build it, under the turn this thread
/// takes for it, and kept as this thread's, so the read's own asking finds it built.
pub(crate) fn prefetch(repos: &[PathBuf]) {
    if !crate::recovery_cache::enabled() {
        return;
    }
    let wanted: Vec<&PathBuf> = repos
        .iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|repo| SNAPSHOTS.with(|snapshots| !snapshots.borrow().contains_key(*repo)))
        // A checkout that is gone is answered without a snapshot, and without a turn.
        .filter(|repo| repo.is_dir() && keep_turn(repo).is_some())
        .collect();
    let built = crate::vcs::concurrently_on(SNAPSHOTTED, &wanted, |repo| settled_snapshot(repo));
    for (repo, built) in wanted.into_iter().zip(built) {
        let snapshot = built.and_then(|built| kept(repo, built));
        SNAPSHOTS.with(|snapshots| snapshots.borrow_mut().insert(repo.clone(), snapshot));
    }
}

/// Repositories [`prefetch`] snapshots at once.
const SNAPSHOTTED: usize = 8;

/// A snapshot of refs nothing moved while they were read.
///
/// Other sessions' fetches rewrite a checkout's refs at any moment, and a snapshot
/// whose listing and whose values disagree is refused rather than answered from; a
/// refusal of that kind is read again, a few times, so that a ref moved during the
/// read costs one more read rather than every ref read of the call going to git.
fn settled_snapshot(at: &Path) -> Option<Snapshot> {
    let mut wait = std::time::Duration::from_millis(2);
    for _ in 0..5 {
        if let Some(snapshot) = snapshot(at) {
            return Some(snapshot);
        }
        // A refusal for any other reason is final at once: only refs a writer is
        // moving now are worth reading again.
        if !refs_moving(at) {
            return None;
        }
        std::thread::sleep(wait);
        wait *= 2;
    }
    None
}

/// Whether a writer is moving this repository's refs now: a ref or `packed-refs` lock
/// is held, or a refs directory or `packed-refs` changed within the last two seconds.
fn refs_moving(at: &Path) -> bool {
    fn common(at: &Path) -> Option<PathBuf> {
        let dot = at.join(".git");
        if dot.is_dir() {
            return Some(dot);
        }
        let raw = std::fs::read_to_string(&dot).ok()?;
        let gitdir = at.join(raw.strip_prefix("gitdir: ")?.trim_end());
        let shared = std::fs::read_to_string(gitdir.join("commondir")).ok()?;
        Some(gitdir.join(shared.trim_end()))
    }
    fn recent(meta: &std::fs::Metadata) -> bool {
        meta.modified()
            .ok()
            .and_then(|at| at.elapsed().ok())
            .is_some_and(|age| age < std::time::Duration::from_secs(2))
    }
    fn moving(path: &Path) -> bool {
        let Ok(entries) = std::fs::read_dir(path) else {
            return false;
        };
        if std::fs::metadata(path).is_ok_and(|meta| recent(&meta)) {
            return true;
        }
        entries.flatten().any(|entry| {
            entry.file_name().to_string_lossy().ends_with(".lock")
                || (entry.file_type().is_ok_and(|kind| kind.is_dir()) && moving(&entry.path()))
        })
    }
    let Some(common) = common(at) else {
        return false;
    };
    common.join("packed-refs.lock").exists()
        || std::fs::metadata(common.join("packed-refs")).is_ok_and(|meta| recent(&meta))
        || moving(&common.join("refs"))
}
/// Every ref of a checkout and every commit one names, an annotated tag's being the one it
/// peels to, or `None` where the refs, or a tag on the way to its commit, cannot be read in
/// process now. A ref at an object the store does not hold is taken to name a commit, and one
/// at a tree or a blob names none. Takes no turn, starts no git and keeps nothing on disk, so
/// it may be asked of any checkout outside a read — and so of one no read has proved safe to
/// read in process, which is why each object is proved here first.
pub(crate) fn every_ref_and_commit(repo: &Path) -> Option<std::collections::HashSet<String>> {
    let snapshot = snapshot_keeping(repo, false)?;
    let store = snapshot.repository.odb().ok()?;
    let mut directories = Vec::new();
    with_alternates(&snapshot.objects, &mut directories)?;
    let mut named = std::collections::HashSet::new();
    for (name, tip) in &snapshot.tips {
        named.insert(name.clone());
        let mut at = *tip;
        loop {
            let id = at.to_string();
            let loose = Path::new(&id[..2]).join(&id[2..]);
            if !directories
                .iter()
                .all(|objects| crate::recovery_cache::is_safe_to_read(&objects.join(&loose)))
            {
                return None;
            }
            match store.read_header(at) {
                Ok((_, git2::ObjectType::Tag)) => {
                    at = snapshot.repository.find_tag(at).ok()?.target_id();
                    continue;
                }
                Ok((_, git2::ObjectType::Commit)) => {
                    named.insert(id);
                }
                Ok(_) => {}
                Err(why) if why.code() == git2::ErrorCode::NotFound && at == *tip => {
                    named.insert(id);
                }
                Err(_) => return None,
            }
            break;
        }
    }
    Some(named)
}
/// Gather `objects` and every store it borrows from, through as many as there are, or
/// `None` where one's alternates cannot be read.
fn with_alternates(objects: &Path, found: &mut Vec<PathBuf>) -> Option<()> {
    if found.iter().any(|seen| seen == objects) {
        return Some(());
    }
    found.push(objects.to_owned());
    match std::fs::read_to_string(objects.join("info/alternates")) {
        Ok(raw) => raw
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .try_for_each(|line| {
                // Git quotes a path it could not otherwise write, which is not read here.
                (!line.starts_with('"')).then_some(())?;
                with_alternates(&objects.join(line), found)
            }),
        Err(why) => (why.kind() == std::io::ErrorKind::NotFound).then_some(()),
    }
}
fn snapshot(at: &Path) -> Option<Snapshot> {
    snapshot_keeping(at, true)
}
/// `keeping` is whether the loose refs read are kept for a later read's use.
// llmlint: ignore[invalid_states_unrepresentable] one private switch with two callers,
// both beside it.
fn snapshot_keeping(at: &Path, keeping: bool) -> Option<Snapshot> {
    if !Path::new(crate::git::git_program()).is_absolute()
        || crate::recovery_cache::has_git_overrides()
    {
        return None;
    }
    let repo = git2::Repository::open(at).ok()?;
    // libgit2 resolves symlinks in the paths it reports (macOS's /var is one), so
    // the caller's spelling of the checkout is compared resolved too.
    if repo.is_bare() || canonical(repo.workdir()?)? != canonical(at)? {
        return None;
    }
    let directory = canonical(repo.path())?;
    let common = canonical(repo.commondir())?;
    if common.file_name()?.to_str() != Some(".git") {
        return None;
    }
    if at.join(".git").is_file() {
        let raw = std::fs::read_to_string(at.join(".git")).ok()?;
        let target = raw.strip_prefix("gitdir: ")?.strip_suffix('\n')?;
        let target = Path::new(target);
        let target = if target.is_absolute() {
            target.to_owned()
        } else {
            at.join(target)
        };
        if canonical(&target)? != directory {
            return None;
        }
    } else if canonical(&at.join(".git"))? != directory {
        return None;
    }
    if ["reftable", "refs/replace", "info/grafts", "shallow"]
        .iter()
        .any(|path| common.join(path).exists())
    {
        return None;
    }
    let mut names = BTreeSet::new();
    let mut loose = BTreeMap::new();
    let mut kept = LooseRefs::load(&common);
    canonical_loose(
        &common.join("refs"),
        &common,
        &mut names,
        &mut loose,
        &mut kept,
    )?;
    if common != directory {
        canonical_loose(
            &directory.join("refs"),
            &directory,
            &mut names,
            &mut loose,
            &mut kept,
        )?;
    }
    if keeping {
        kept.save();
    }
    canonical_value(&std::fs::read(directory.join("HEAD")).ok()?)?;
    // Gathered and then merged with the loose refs in one pass rather than inserted one
    // by one: a checkout's packed refs number in the thousands, and building maps of them
    // to look each up again was most of what reading them cost.
    let mut listed: Vec<(String, git2::Oid)> = Vec::new();
    if common.join("packed-refs").exists() {
        let packed = std::fs::read_to_string(common.join("packed-refs")).ok()?;
        let mut previous = false;
        for line in packed.lines() {
            if line.starts_with('#') {
                continue;
            }
            if let Some(peeled) = line.strip_prefix('^') {
                if !previous || !canonical_oid(peeled) {
                    return None;
                }
                previous = false;
            } else {
                let (oid, name) = line.split_once(' ')?;
                if !canonical_oid(oid) || !crate::git::plainly_a_ref_name(name) {
                    return None;
                }
                listed.push((name.to_owned(), git2::Oid::from_str(oid).ok()?));
                previous = true;
            }
        }
        // Git writes the file sorted, which makes this sort a single pass; a name the file
        // holds twice is refused, as the inserts it replaces refused it.
        listed.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        if listed.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return None;
        }
    }
    if names
        .iter()
        .chain(listed.iter().map(|(name, _)| name))
        .any(|name| name.starts_with("refs/replace/"))
    {
        return None;
    }
    let (mut tips, mut symbolic) = if common == directory {
        match read_tips(&names, &loose, &listed) {
            Some(read) => read,
            None => iterated_tips(&repo, &every_name(names, &listed))?,
        }
    } else {
        iterated_tips(&repo, &every_name(names, &listed))?
    };
    let head = repo.find_reference("HEAD").ok()?;
    if let Some(target) = head.symbolic_target().ok()? {
        symbolic.insert("HEAD".into(), target.to_owned());
    }
    if let Ok(resolved) = head.resolve() {
        let oid = resolved.target()?;
        tips.insert("HEAD".into(), oid);
    }
    drop(head);
    let primary = common.parent()?.to_owned();
    let mut worktrees = vec![(primary, checked_out(&common.join("HEAD"))?)];
    for name in repo.worktrees().ok()?.iter() {
        let name = name.ok()??;
        let worktree = repo.find_worktree(name).ok()?;
        let path = worktree.path();
        path.to_str()?;
        // Read from the worktree's own metadata rather than by opening the worktree: a
        // linked worktree whose directory is gone is still one git lists, with the branch
        // its HEAD names, and refusing the whole snapshot for it sent every branch of the
        // identity back to git on every read.
        let branch = checked_out(&common.join("worktrees").join(name).join("HEAD"))?;
        worktrees.push((path.to_owned(), branch));
    }
    worktrees[1..].sort_by(|a, b| a.0.cmp(&b.0));
    Some(Snapshot {
        repository: repo,
        tips,
        symbolic,
        worktrees,
        objects: common.join("objects"),
        #[cfg(unix)]
        directory,
        #[cfg(unix)]
        common,
        remote_digests: RefCell::new(HashMap::new()),
    })
}
fn canonical_oid(value: &str) -> bool {
    value.len() == 40
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}
/// The branch a canonical `HEAD` file names, or `None` inside for one that is detached
/// or names a ref outside `refs/heads/`, as `git worktree list` reports it.
fn checked_out(head: &Path) -> Option<Option<String>> {
    let raw = std::fs::read(head).ok()?;
    canonical_value(&raw)?;
    Some(
        std::str::from_utf8(&raw)
            .ok()?
            .strip_suffix('\n')?
            .strip_prefix("ref: refs/heads/")
            .map(str::to_owned),
    )
}
fn canonical_value(raw: &[u8]) -> Option<()> {
    let value = std::str::from_utf8(raw).ok()?;
    let value = value.strip_suffix('\n')?;
    if canonical_oid(value)
        || value
            .strip_prefix("ref: ")
            .is_some_and(crate::git::plainly_a_ref_name)
    {
        Some(())
    } else {
        None
    }
}
/// Every ref and the commit it names, and the symbolic ones with what they name, as
/// libgit2 lists them — the answer [`read_tips`] gives where it can give one.
type Tips = (BTreeMap<String, git2::Oid>, BTreeMap<String, String>);

/// What one loose ref file holds, read and found canonical.
#[derive(Clone)]
enum RefValue {
    /// The commit it names.
    Direct(git2::Oid),
    /// The ref it names.
    Symbolic(String),
}

impl RefValue {
    /// A canonical value, as [`canonical_value`] accepts one.
    fn of(raw: &[u8]) -> Option<Self> {
        canonical_value(raw)?;
        let value = std::str::from_utf8(raw).ok()?.strip_suffix('\n')?;
        Some(match value.strip_prefix("ref: ") {
            Some(target) => Self::Symbolic(target.to_owned()),
            None => Self::Direct(git2::Oid::from_str(value).ok()?),
        })
    }
}

/// The refs `names` holds, from the files that were just read and found canonical:
/// each loose ref's own value, or else its packed one — which is how a lookup finds
/// it — and a symbolic one followed to the commit the ref it names holds.
///
/// Answered only where one reading of those files answers it: a symbolic ref naming
/// a ref outside them, or naming another symbolic one, is left to libgit2, which
/// reads the files again and follows the chain however it goes on.
///
/// `names` are the loose refs `loose` holds, and `packed` the packed ones sorted by name
/// with none twice: the two are merged in name order, a loose ref standing in for a packed
/// one of its name as it does for git.
fn read_tips(
    names: &BTreeSet<String>,
    loose: &BTreeMap<String, RefValue>,
    packed: &[(String, git2::Oid)],
) -> Option<Tips> {
    let value = |name: &str| {
        loose.get(name).cloned().or_else(|| {
            packed
                .binary_search_by(|(listed, _)| listed.as_str().cmp(name))
                .ok()
                .map(|at| RefValue::Direct(packed[at].1))
        })
    };
    let mut tips = Vec::with_capacity(names.len() + packed.len());
    let mut symbolic = BTreeMap::new();
    let mut packed_only = packed.iter().peekable();
    for name in names {
        while let Some((listed, tip)) = packed_only.next_if(|(listed, _)| listed < name) {
            tips.push((listed.clone(), *tip));
        }
        packed_only.next_if(|(listed, _)| listed == name);
        let named = match value(name)? {
            RefValue::Direct(named) => named,
            RefValue::Symbolic(target) => {
                let named = match value(&target)? {
                    RefValue::Direct(named) => named,
                    RefValue::Symbolic(_) => return None,
                };
                symbolic.insert(name.clone(), target);
                named
            }
        };
        tips.push((name.clone(), named));
    }
    tips.extend(packed_only.map(|(listed, tip)| (listed.clone(), *tip)));
    // Both are ordered, so these arrive sorted and the map is built in one pass.
    Some((tips.into_iter().collect(), symbolic))
}

/// The loose refs' names and the packed ones', as one set.
fn every_name(mut names: BTreeSet<String>, packed: &[(String, git2::Oid)]) -> BTreeSet<String> {
    names.extend(packed.iter().map(|(name, _)| name.clone()));
    names
}

/// The refs as libgit2 lists them, where they are the ones `names` holds.
fn iterated_tips(repo: &git2::Repository, names: &BTreeSet<String>) -> Option<Tips> {
    let mut tips = BTreeMap::new();
    let mut symbolic = BTreeMap::new();
    for reference in repo.references().ok()? {
        let reference = reference.ok()?;
        let name = reference.name().ok()?.to_owned();
        if !crate::git::plainly_a_ref_name(&name) {
            return None;
        }
        if let Some(target) = reference.symbolic_target().ok()? {
            symbolic.insert(name.clone(), target.to_owned());
        }
        // A direct reference names its commit already; only a symbolic one is
        // followed to the reference it names.
        let oid = match reference.target() {
            Some(oid) => oid,
            None => reference.resolve().ok()?.target()?,
        };
        tips.insert(name, oid);
    }
    if tips.keys().cloned().collect::<BTreeSet<_>>() != *names {
        return None;
    }
    Some((tips, symbolic))
}

/// Every loose ref under `path`, each held to a canonical value, with that value
/// kept by name — the spelling it was read in, less its newline.
fn canonical_loose(
    path: &Path,
    directory: &Path,
    names: &mut BTreeSet<String>,
    values: &mut BTreeMap<String, RefValue>,
    kept: &mut LooseRefs,
) -> Option<()> {
    if !path.exists() {
        return Some(());
    }
    for entry in std::fs::read_dir(path).ok()? {
        let entry = entry.ok()?;
        let metadata = entry.file_type().ok()?;
        if metadata.is_dir() {
            canonical_loose(&entry.path(), directory, names, values, kept)?;
        } else if metadata.is_file() {
            let path = entry.path();
            let name = path.strip_prefix(directory).ok()?.to_str()?;
            if !crate::git::plainly_a_ref_name(name) {
                return None;
            }
            names.insert(name.to_owned());
            values.insert(name.to_owned(), RefValue::of(&kept.read(&entry)?)?);
        } else {
            return None;
        }
    }
    Some(())
}

/// What a repository's loose ref files held when last read, each kept under the stamp of
/// the file it was read from — inode identity, size, mode, and modification and change
/// times — in `$ONEVCS_HOME/cache/refs-v1/`, one file per git directory.
///
/// A read stats a loose ref rather than opening it while the file stands as it was read:
/// git writes a ref by renaming a lock file onto it, which is a new inode, and any write in
/// place moves its change time. A value is kept only where the file last changed at least
/// [`SETTLED`] before it was read, so a write in the same clock tick as a read is never
/// hidden behind an unchanged stamp. Deleting the directory loses nothing but time.
struct LooseRefs {
    #[cfg(unix)]
    path: Option<PathBuf>,
    #[cfg(unix)]
    before: HashMap<PathBuf, ([u8; 64], Vec<u8>)>,
    #[cfg(unix)]
    after: HashMap<PathBuf, ([u8; 64], Vec<u8>)>,
    #[cfg(unix)]
    settled_before: Option<std::time::Duration>,
}

/// How long before a read a ref file must last have changed for its value to be kept.
#[cfg(unix)]
const SETTLED: std::time::Duration = std::time::Duration::from_secs(1);

/// The kept file's first line: a file of any other shape keeps nothing.
#[cfg(unix)]
const LOOSE_REFS_VERSION: &str = "onevcs loose refs 1";

impl LooseRefs {
    #[cfg(unix)]
    fn load(common: &Path) -> Self {
        use sha2::{Digest, Sha256};
        use std::os::unix::ffi::OsStrExt;
        let path = crate::home::root().ok().map(|root| {
            root.join("cache/refs-v1").join(format!(
                "{:x}",
                Sha256::digest(common.as_os_str().as_bytes())
            ))
        });
        let before = path
            .as_deref()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map(|text| parse_loose_refs(&text))
            .unwrap_or_default();
        let settled_before = std::time::SystemTime::now()
            .checked_sub(SETTLED)
            .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok());
        Self {
            path,
            before,
            after: HashMap::new(),
            settled_before,
        }
    }

    #[cfg(not(unix))]
    fn load(_: &Path) -> Self {
        Self {}
    }

    /// A ref file's bytes: kept ones where its stamp is the one they were read under.
    #[cfg(unix)]
    fn read(&mut self, entry: &std::fs::DirEntry) -> Option<Vec<u8>> {
        use std::os::unix::fs::MetadataExt;
        let path = entry.path();
        let metadata = entry.metadata().ok()?;
        let fields: [u64; 8] = [
            metadata.dev(),
            metadata.ino(),
            metadata.len(),
            u64::from(metadata.mode()),
            metadata.mtime().cast_unsigned(),
            metadata.mtime_nsec().cast_unsigned(),
            metadata.ctime().cast_unsigned(),
            metadata.ctime_nsec().cast_unsigned(),
        ];
        let mut stamp = [0; 64];
        for (at, field) in fields.iter().enumerate() {
            stamp[at * 8..at * 8 + 8].copy_from_slice(&field.to_le_bytes());
        }
        if let Some((kept, value)) = self.before.get(&path) {
            if *kept == stamp {
                let value = value.clone();
                self.after.insert(path, (stamp, value.clone()));
                return Some(value);
            }
        }
        let value = std::fs::read(&path).ok()?;
        let at = |seconds: i64, nanos: i64| {
            std::time::Duration::new(
                u64::try_from(seconds).unwrap_or(u64::MAX),
                u32::try_from(nanos).unwrap_or(0),
            )
        };
        let settled = self.settled_before.is_some_and(|before| {
            at(metadata.mtime(), metadata.mtime_nsec()) < before
                && at(metadata.ctime(), metadata.ctime_nsec()) < before
        });
        if settled {
            self.after.insert(path, (stamp, value.clone()));
        }
        Some(value)
    }

    #[cfg(not(unix))]
    fn read(&mut self, entry: &std::fs::DirEntry) -> Option<Vec<u8>> {
        std::fs::read(entry.path()).ok()
    }

    /// Keep what this read found, where it differs from what was kept.
    fn save(self) {
        #[cfg(unix)]
        if self.after != self.before {
            if let Some(path) = &self.path {
                let mut text = String::from(LOOSE_REFS_VERSION);
                text.push('\n');
                for (file, (stamp, value)) in &self.after {
                    let Some(file) = file.to_str() else { continue };
                    if file.contains(['\t', '\n']) {
                        continue;
                    }
                    text.push_str(file);
                    text.push('\t');
                    text.push_str(&hex(stamp));
                    text.push('\t');
                    text.push_str(&hex(value));
                    text.push('\n');
                }
                let _ = crate::home::atomic_write(path, &text);
            }
        }
    }
}

#[cfg(unix)]
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(unix)]
fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok())
        .collect()
}

/// A kept file's entries; any line that is not one is left out, and a file of another
/// version keeps nothing.
#[cfg(unix)]
fn parse_loose_refs(text: &str) -> HashMap<PathBuf, ([u8; 64], Vec<u8>)> {
    let mut lines = text.lines();
    if lines.next() != Some(LOOSE_REFS_VERSION) {
        return HashMap::new();
    }
    lines
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let (file, stamp, value) = (fields.next()?, fields.next()?, fields.next()?);
            let stamp: [u8; 64] = unhex(stamp)?.try_into().ok()?;
            Some((PathBuf::from(file), (stamp, unhex(value)?)))
        })
        .collect()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn isolate(test: &str) -> bool {
        let variables = std::env::vars_os()
            .filter(|(name, _)| name.to_string_lossy().starts_with("GIT_"))
            .collect::<Vec<_>>();
        if variables.is_empty() {
            return false;
        }
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command.args([
            "--exact",
            &format!("native_refs::tests::{test}"),
            "--nocapture",
        ]);
        for (name, _) in variables {
            command.env_remove(name);
        }
        assert!(
            command.status().unwrap().success(),
            "isolated real Git differential journey"
        );
        true
    }

    #[test]
    fn noninteractive_editor_and_pager_preserve_reads_and_other_overrides_refuse() {
        const CHILD: &str = "ONEVCS_READER_ENV_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child.args([
                "--exact",
                "native_refs::tests::noninteractive_editor_and_pager_preserve_reads_and_other_overrides_refuse",
                "--nocapture",
            ]);
            for (name, _) in
                std::env::vars_os().filter(|(name, _)| name.to_string_lossy().starts_with("GIT_"))
            {
                child.env_remove(name);
            }
            child
                .env(CHILD, "1")
                .env("GIT_EDITOR", "/missing/onevcs-editor")
                .env("GIT_PAGER", "/missing/onevcs-pager");
            assert!(
                child.status().unwrap().success(),
                "isolated real Git environment journey"
            );
            return;
        }
        let home = tempfile::tempdir().unwrap();
        std::env::set_var("HOME", home.path());
        std::env::set_var("XDG_CONFIG_HOME", home.path());
        let root = fixture("sha1");
        let repo = root.path();
        let tip = git(repo, &["rev-parse", "HEAD"]);
        differential(repo, &["main"]);
        crate::recovery_cache::scope(|| {
            assert_eq!(
                is_repo(repo),
                Some(true),
                "inert editor and pager retain the native read"
            );
            assert!(
                crate::recovery_cache::query(
                    &["log", "-1", "--format=%B", &tip, "--"],
                    Some(repo),
                    &[]
                )
                .is_some(),
                "immutable proof reuse stays available"
            );
        });
        std::env::set_var("GIT_CONFIG_COUNT", "1");
        crate::recovery_cache::scope(|| {
            assert_eq!(is_repo(repo), None);
            assert!(crate::recovery_cache::query(
                &["log", "-1", "--format=%B", &tip, "--"],
                Some(repo),
                &[]
            )
            .is_none());
            assert!(
                crate::git::heads(repo).is_err(),
                "Git's malformed configuration refusal survives fallback"
            );
        });
        std::env::remove_var("GIT_CONFIG_COUNT");
        differential(repo, &["main"]);
        crate::recovery_cache::scope(|| assert_eq!(is_repo(repo), Some(true)));
    }

    fn git(repo: &Path, args: &[&str]) -> String {
        let output = std::process::Command::new(crate::git::git_program())
            .current_dir(repo)
            .args(args)
            .output()
            .expect("real Git");
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .expect("Git output")
            .trim()
            .to_owned()
    }
    #[test]
    fn borrowed_object_contexts_do_not_leak_and_clear_observes_removal() {
        if isolate("borrowed_object_contexts_do_not_leak_and_clear_observes_removal") {
            return;
        }
        let source = fixture("sha1");
        let destination = fixture("sha1");
        let oid = git(source.path(), &["hash-object", "-w", "--stdin"]);
        let store = source.path().join(".git/objects");
        let read = |borrowed: Option<&Path>| {
            with_objects(destination.path(), borrowed, |repo| {
                let odb = repo.odb().ok()?;
                Some(odb.exists(git2::Oid::from_str(&oid).ok()?))
            })
        };
        clear();
        assert_eq!(read(Some(&store)), Some(true));
        assert_eq!(read(None), Some(false));
        let raw = std::process::Command::new(crate::git::git_program())
            .current_dir(destination.path())
            .args(["cat-file", "-e", &oid])
            .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", &store)
            .output()
            .unwrap();
        assert!(raw.status.success());
        std::fs::remove_file(store.join(&oid[..2]).join(&oid[2..])).unwrap();
        clear();
        assert_eq!(read(Some(&store)), Some(false));
        let raw = std::process::Command::new(crate::git::git_program())
            .current_dir(destination.path())
            .args(["cat-file", "-e", &oid])
            .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", &store)
            .output()
            .unwrap();
        assert!(!raw.status.success());
    }

    #[test]
    fn a_read_naming_a_ref_is_spelled_by_its_commit_only_where_git_answers_the_same() {
        if isolate("a_read_naming_a_ref_is_spelled_by_its_commit_only_where_git_answers_the_same") {
            return;
        }
        let root = fixture("sha1");
        let repo = root.path();
        let identity = [
            "-c",
            "user.name=Reader",
            "-c",
            "user.email=reader@example.invalid",
        ];
        git(repo, &["checkout", "-q", "-b", "feature/x"]);
        git(
            repo,
            &[&identity[..], &["commit", "--allow-empty", "-m", "work"]].concat(),
        );
        git(repo, &["checkout", "-q", "main"]);
        git(
            repo,
            &[
                &identity[..],
                &["tag", "-a", "-m", "annotated", "v1", "feature/x"],
            ]
            .concat(),
        );
        // A branch named like an option's value, and one named like a pathspec.
        git(repo, &["branch", "1", "feature/x"]);
        let work = git(repo, &["rev-parse", "feature/x"]);
        let base = git(repo, &["rev-parse", "main"]);
        // What is spelled again, and how: the answer git gives must not move with it.
        let pinned: [(&[&str], &[&str]); 5] = [
            (
                &["cat-file", "-e", "feature/x^{commit}"],
                &["cat-file", "-e", &format!("{work}^{{commit}}")],
            ),
            (
                &["rev-parse", "--verify", "v1^{commit}"],
                &["rev-parse", "--verify", &format!("{work}^{{commit}}")],
            ),
            (
                &["merge-base", "--is-ancestor", "main", "feature/x"],
                &["merge-base", "--is-ancestor", &base, &work],
            ),
            (
                &[
                    "log",
                    "-n",
                    "1",
                    "--format=%H",
                    "main..feature/x",
                    "--",
                    "1",
                ],
                &[
                    "log",
                    "-n",
                    "1",
                    "--format=%H",
                    &format!("{base}..{work}"),
                    "--",
                    "1",
                ],
            ),
            (
                &["diff", "--name-only", "main", "v1"],
                &["diff", "--name-only", &base, &work],
            ),
        ];
        // What is left as asked: a bare tag names the tag object, a symmetric range and
        // a reflog walk read more than two commits, and a format printing names, a
        // fork point and every other command read by the name itself.
        let unpinned: [&[&str]; 7] = [
            &["cat-file", "-e", "v1"],
            &["rev-parse", "--verify", "v1"],
            &["log", "--format=%H", "main...feature/x"],
            &["log", "-g", "--format=%H", "feature/x"],
            &["log", "-1", "--format=%H %d", "feature/x"],
            &["merge-base", "--fork-point", "main", "feature/x"],
            &["for-each-ref", "refs/heads/feature/x"],
        ];
        let real = |args: &[&str]| {
            let output = std::process::Command::new(crate::git::git_program())
                .current_dir(repo)
                .args(args)
                .output()
                .expect("real Git");
            (
                output.status.code(),
                String::from_utf8(output.stdout).expect("Git output"),
            )
        };
        crate::recovery_cache::scope(|| {
            for (asked, spelled) in pinned {
                assert_eq!(
                    pinned_args(asked, repo).as_deref(),
                    Some(
                        spelled
                            .iter()
                            .map(|arg| (*arg).to_owned())
                            .collect::<Vec<_>>()
                            .as_slice()
                    ),
                    "{asked:?} is asked by its commits"
                );
            }
            for asked in unpinned {
                assert_eq!(
                    pinned_args(asked, repo),
                    None,
                    "{asked:?} is asked as it was"
                );
            }
            for asked in pinned.iter().map(|(asked, _)| *asked).chain(unpinned) {
                let answered = crate::git::run(asked, Some(repo)).expect("git runs");
                assert_eq!(
                    (Some(answered.status), answered.stdout),
                    real(asked),
                    "{asked:?} answers what git answers"
                );
            }
        });
        assert_eq!(
            pinned_args(pinned[0].0, repo),
            None,
            "outside a read, nothing is spelled again"
        );
    }

    fn pinned_args(args: &[&str], repo: &Path) -> Option<Vec<String>> {
        pinned(args, Some(repo), &[])
    }

    fn fixture(format: &str) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        git(
            root.path(),
            &["init", "-b", "main", &format!("--object-format={format}")],
        );
        git(
            root.path(),
            &[
                "-c",
                "user.name=Reader",
                "-c",
                "user.email=reader@example.invalid",
                "commit",
                "--allow-empty",
                "-m",
                "base",
            ],
        );
        root
    }
    fn differential(repo: &Path, names: &[&str]) {
        let baseline = crate::git::heads(repo).map_err(|error| error.to_string());
        let tips = names
            .iter()
            .map(|name| crate::git::tip(repo, name))
            .collect::<Vec<_>>();
        let locals = names
            .iter()
            .map(|name| crate::git::local_tip(repo, name))
            .collect::<Vec<_>>();
        let unpublished =
            crate::git::unpublished_branches_among(repo, |_| true, &BTreeSet::new(), |_| None)
                .map_err(|error| error.to_string());
        let present = tips.iter().flatten().cloned().collect::<Vec<_>>();
        let ancestry = present
            .iter()
            .map(|tip| {
                (
                    tip.clone(),
                    crate::git::is_ancestor(repo, &present[0], tip).map_err(|e| e.to_string()),
                )
            })
            .collect::<Vec<_>>();
        crate::recovery_cache::scope(|| {
            assert_eq!(
                crate::git::heads(repo).map_err(|error| error.to_string()),
                baseline
            );
            assert_eq!(
                crate::git::unpublished_branches_among(repo, |_| true, &BTreeSet::new(), |_| None)
                    .map_err(|error| error.to_string()),
                unpublished
            );
            for (tip, expected) in &ancestry {
                assert!(crate::git::has_commit(repo, &crate::host::Sha(tip.clone())));
                assert_eq!(
                    crate::git::is_ancestor(repo, &present[0], tip).map_err(|e| e.to_string()),
                    *expected
                );
            }
            for ((name, expected), local) in names.iter().zip(tips).zip(locals) {
                assert_eq!(
                    crate::git::local_tip(repo, name),
                    local,
                    "raw local object for {name}"
                );
                assert_eq!(
                    crate::git::tip(repo, name),
                    expected,
                    "complete value for {name}"
                );
            }
        });
    }
    #[test]
    fn linked_worktrees_read_their_head_and_shared_refs_like_git() {
        if isolate("linked_worktrees_read_their_head_and_shared_refs_like_git") {
            return;
        }
        let root = fixture("sha1");
        let repo = root.path();
        let linked = repo.join("linked");
        git(
            repo,
            &[
                "worktree",
                "add",
                "-b",
                "topic/a.b/版本",
                linked.to_str().unwrap(),
            ],
        );
        let names = ["HEAD", "main", "topic/a.b/版本"];
        differential(&linked, &names);
        let baseline = crate::git::worktrees(&linked).unwrap();
        let objects = crate::git::objects_dir(&linked).unwrap();
        crate::recovery_cache::scope(|| {
            assert!(
                heads(&linked).is_some(),
                "ordinary linked layouts retain the native path"
            );
            assert_eq!(crate::git::worktrees(&linked).unwrap(), baseline);
            // The native answer is resolved; Git's keeps whatever spelling reached it.
            assert_eq!(
                std::fs::canonicalize(crate::git::objects_dir(&linked).unwrap()).unwrap(),
                std::fs::canonicalize(&objects).unwrap()
            );
        });
        git(repo, &["pack-refs", "--all"]);
        differential(&linked, &names);
        std::fs::write(
            repo.join(".git/shallow"),
            format!("{}\n", git(repo, &["rev-parse", "main"])),
        )
        .unwrap();
        differential(&linked, &names);
        std::fs::remove_file(repo.join(".git/shallow")).unwrap();
        differential(&linked, &names);
    }

    /// A remote whose `url` line has no value: git lists the key, and refuses to use
    /// the remote. Inside a read the native reader answers it, so the remote is
    /// present and its URL is refused as unusable, naming the remote, rather than
    /// git2 panicking on the absent value. A valued remote beside it reads as before.
    #[test]
    fn a_valueless_remote_url_is_a_present_remote_whose_url_is_refused() {
        if isolate("a_valueless_remote_url_is_a_present_remote_whose_url_is_refused") {
            return;
        }
        let root = fixture("sha1");
        let repo = root.path();
        git(repo, &["remote", "add", "valued", "/srv/valued.git"]);
        let mut config = std::fs::read_to_string(repo.join(".git/config")).unwrap();
        config.push_str("\n[remote \"bare\"]\n\turl\n");
        std::fs::write(repo.join(".git/config"), config).unwrap();
        crate::recovery_cache::scope(|| {
            assert!(
                is_repo(repo).is_some(),
                "the premise: the read is answered in process"
            );
            assert!(crate::git::has_remote(repo, "bare"), "git lists the remote");
            match crate::git::remote_url(repo, "bare") {
                Err(crate::Error::Invalid { reason }) => assert_eq!(
                    reason, "git remote \"bare\" returned an unusable URL",
                    "the refusal names the remote"
                ),
                other => panic!("a valueless URL is refused as unusable: {other:?}"),
            }
            assert_eq!(
                crate::git::remote_url(repo, "valued").unwrap(),
                "/srv/valued.git"
            );
            assert!(crate::git::has_remote(repo, "valued"));
            assert!(!crate::git::has_remote(repo, "absent"));
        });
    }

    #[test]
    fn complete_ref_values_and_names_match_git_including_fallbacks() {
        if isolate("complete_ref_values_and_names_match_git_including_fallbacks") {
            return;
        }
        let root = fixture("sha1");
        let repo = root.path();
        let tip = git(repo, &["rev-parse", "HEAD"]);
        let names = [
            "main",
            "topic/版本",
            "topic/punct!#$%&()+;=",
            "topic/a.b/c.d",
            "topic/non\u{a0}breaking",
        ];
        for name in &names[1..] {
            git(repo, &["branch", name]);
        }
        differential(repo, &names);
        crate::recovery_cache::scope(|| {
            assert!(
                heads(repo).is_some(),
                "valid unrelated names retain the fast path"
            )
        });
        git(repo, &["pack-refs", "--all"]);
        git(
            repo,
            &[
                "-c",
                "user.name=Reader",
                "-c",
                "user.email=reader@example.invalid",
                "commit",
                "--allow-empty",
                "-m",
                "new loose tip",
            ],
        );
        differential(repo, &names);
        crate::recovery_cache::scope(|| {
            assert!(
                heads(repo).is_some(),
                "loose refs override packed ones in process"
            )
        });
        let raw = repo.join(".git/refs/heads/raw");
        for value in [
            format!("{tip}\n"),
            format!("{tip} \n"),
            format!("\t{tip}\n"),
            format!("{tip}\u{a0}\n"),
            format!("{}\n", tip.to_uppercase()),
            format!("{}\n", "a".repeat(64)),
            "ref: refs/heads/main\n".into(),
            "ref: refs/heads/absent\n".into(),
            "not-an-object\n".into(),
        ] {
            std::fs::write(&raw, value).unwrap();
            differential(repo, &["main", "raw"]);
        }
        std::fs::remove_file(&raw).unwrap();
        differential(repo, &names);
        crate::recovery_cache::scope(|| assert!(heads(repo).is_some(), "repair is observed"));
        git(
            repo,
            &[
                "-c",
                "user.name=Reader",
                "-c",
                "user.email=reader@example.invalid",
                "tag",
                "-a",
                "annotated",
                "-m",
                "tag object",
            ],
        );
        crate::recovery_cache::scope(|| {
            assert!(
                heads(repo).is_some(),
                "unrelated annotated tags retain the fast path"
            )
        });
        let tag = git(repo, &["rev-parse", "refs/tags/annotated"]);
        std::fs::write(&raw, format!("{tag}\n")).unwrap();
        differential(repo, &["raw", "annotated", "HEAD", "@"]);
        let blob = git(repo, &["hash-object", "-w", "--stdin"]);
        std::fs::write(&raw, format!("{blob}\n")).unwrap();
        differential(repo, &["raw"]);
        std::fs::remove_file(&raw).unwrap();
        let old = git(repo, &["rev-parse", "HEAD~1"]);
        std::fs::write(repo.join(".git/MERGE_HEAD"), format!("{old}\n")).unwrap();
        differential(repo, &["MERGE_HEAD", "@", "HEAD"]);
        std::fs::remove_file(repo.join(".git/MERGE_HEAD")).unwrap();
        differential(repo, &["MERGE_HEAD"]);
        git(repo, &["tag", "main"]);
        differential(repo, &["main", "HEAD"]);
    }
    #[test]
    fn sha256_repository_delegates_without_truncating_values() {
        if isolate("sha256_repository_delegates_without_truncating_values") {
            return;
        }
        let root = fixture("sha256");
        assert_eq!(git(root.path(), &["rev-parse", "HEAD"]).len(), 64);
        differential(root.path(), &["main", "HEAD"]);
        crate::recovery_cache::scope(|| assert!(heads(root.path()).is_none()));
    }
}

// The public recovery call owns this cache. A test-only rendezvous lets its real
// caller pause during destruction, after traversal guards have gone out of scope.
#[cfg(test)]
pub(crate) mod clear_race {
    use std::path::PathBuf;
    use std::sync::{mpsc, Mutex};

    struct Hold {
        path: PathBuf,
        entered: mpsc::Sender<bool>,
        release: mpsc::Receiver<()>,
    }
    static HOLD: Mutex<Option<Hold>> = Mutex::new(None);

    pub(crate) fn arm(path: PathBuf, entered: mpsc::Sender<bool>, release: mpsc::Receiver<()>) {
        *HOLD.lock().unwrap() = Some(Hold {
            path,
            entered,
            release,
        });
    }

    pub(super) fn before_clear() {
        let mut held = HOLD.lock().unwrap();
        let Some(hold) = held.as_ref() else {
            return;
        };
        // Keyed by the retained turn rather than a ref snapshot: on Windows a
        // snapshot may decline (and Git be read instead) while the turn is kept.
        let checkout = crate::checkout_reads::closing_path(&hold.path)
            .ok()
            .flatten();
        if checkout.is_none()
            || !super::TURNS.with(|turns| {
                turns.borrow().keys().any(|path| {
                    crate::checkout_reads::closing_path(path).ok().flatten() == checkout
                })
            })
        {
            return;
        }
        let hold = held.take().unwrap();
        drop(held);
        hold.entered.send(true).unwrap();
        hold.release.recv().unwrap();
    }
}
