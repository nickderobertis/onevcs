//! Replacing the head a branch has on its origin with a rewritten commit, under a lease.
//!
//! The rewriting is the caller's; this decides only whether the result may take the
//! branch's place, and records that it did. A base branch is out of reach, and the lease
//! is what keeps newer work on the branch from being written over.
//!
//! The push is made from a clone cut for it, with the rewritten commit checked out,
//! because that is how a publication runs the repository's `pre-push` hook: a hook that
//! builds or lints the tree it stands in must stand in the tree being pushed, never in
//! whatever an operator's checkout happens to hold.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::boundary::TermScope;
use crate::error::{Error, Result};
use crate::event::EventKind;
use crate::git::{self, ObjectId, RemoteTip};
use crate::host::Sha;
use crate::providers::Providers;
use crate::registry::Registry;
use crate::store::{self, Resolution};
use crate::stream::Stream;
use crate::workspace::{self, object};
use crate::{home, ids, merge_path, policy, publish};

/// The remote a replacement pushes to, which is the only one it knows.
const ORIGIN: &str = "origin";

/// Which branch to replace, and with what.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplaceBranchRequest {
    // llmlint: ignore-block[invalid_states_unrepresentable] these are what a caller typed,
    // spelled by `docs/contract.md` as `PreserveRequest`'s are, and `run` is the boundary
    // that refuses each by name: the repository through `store::resolve`, the branch by
    // git's ref-name grammar, and both commits as complete object ids.
    /// The repository: an identity key, a registered alias, an origin URL, or a path.
    pub repo: String,
    /// The branch whose head on the origin is replaced.
    pub branch: String,
    /// The head the caller expects the origin to hold, as a complete commit id: the lease.
    pub expected_head: String,
    /// The rewritten commit to put there, as a complete commit id.
    pub rewritten: String,
    // llmlint: ignore-end[invalid_states_unrepresentable]
    /// Which private repositories the public boundary check derives its terms from,
    /// should the origin be public. Unset is every registered private one.
    #[serde(default, skip_serializing_if = "TermScope::is_registry")]
    pub term_scope: TermScope,
}

/// What replacing one branch did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplacedBranch {
    // llmlint: ignore-block[invalid_states_unrepresentable] an answer `run` alone makes,
    // each value already held to what it is, spelled by `docs/contract.md` as
    // `Preserved`'s fields are.
    /// The identity the branch belongs to.
    pub identity: String,
    /// The branch.
    pub branch: String,
    /// The origin URL it was replaced on.
    pub remote: String,
    // llmlint: ignore-end[invalid_states_unrepresentable]
    /// The head the origin had, which was the expected one.
    pub old_head: Sha,
    /// The rewritten commit the origin has now.
    pub new_head: Sha,
}

/// The whole of the verb: the command is a rendering of what this answers.
pub fn run(
    providers: &Providers<'_>,
    registry: &Registry,
    request: &ReplaceBranchRequest,
) -> Result<ReplacedBranch> {
    let branch = request.branch.as_str();
    if !git::is_valid_branch_name(branch) {
        return Err(refused(format!("{branch:?} is not a valid branch name")));
    }
    let expected = commit_id("expected head", &request.expected_head)?;
    let named = commit_id("rewritten commit", &request.rewritten)?;
    let resolution = store::resolve(registry, &request.repo)?;
    let publication = &resolution.publication;
    if !git::has_remote(publication, ORIGIN) {
        return Err(refused(format!(
            "{} has no `origin` to replace a branch on",
            publication.display()
        )));
    }
    let base = refuse_a_base(&resolution, branch)?;

    // Held until the push is over: a run clone on the list may be the only repository
    // with the commit, and the clone below borrows its objects.
    let searched = workspace::checkouts_held(registry, &resolution)?;
    let (source, rewritten) = locate(&searched.checkouts, &named).ok_or_else(|| {
        refused(format!(
            "the rewritten commit {named} does not exist in any checkout or session of {}",
            resolution.key
        ))
    })?;
    if rewritten == expected {
        return Err(refused(format!(
            "the rewritten commit is the expected head {expected} itself, so there is nothing \
             to replace"
        )));
    }

    // Asked before the hook runs, which may be the repository's whole gate. The push
    // carries the same lease, so what moves meanwhile is still refused.
    hold_the_lease(publication, branch, &expected)?;

    // The destination and the hook are the publication checkout's, whose origin the base
    // was asked of. `source` only lends objects: a second checkout or a session may have
    // another origin, or no hook.
    let remote = git::remote_url(publication, ORIGIN)?;
    let scratch = Scratch::cut()?;
    let clone = scratch.0.join("clone");
    let worktree = scratch.0.join("worktree");
    git::clone_borrowing(source, publication, &clone, &remote, &base)?;
    git::fetch(&clone, ORIGIN)?;
    git::worktree_add_publication(&clone, &worktree, rewritten.as_str())?;

    let compared = format!("{ORIGIN}/{base}");
    crate::boundary::evidence::guard_publication(
        providers.hosting,
        &resolution.key,
        &crate::boundary::screen::Outgoing {
            repo: &clone,
            base: Some(&compared),
            tip: rewritten.as_str(),
            branch: Some(branch),
            title: None,
            body: None,
        },
        &request.term_scope,
    )?;

    // Opened first, so a state root that cannot keep the record refuses the replacement
    // rather than failing one the origin already took.
    let mut stream = open_stream(&resolution, branch)?;
    let pushed = push(&worktree, branch, &expected, &rewritten, &base)?;
    if !pushed.accepted() {
        // A stale lease is told from every other refusal by where the origin has the
        // branch, never by what git or the hook wrote.
        hold_the_lease(publication, branch, &expected)?;
        return Err(publish::rejected(
            &format!("the push replacing {branch:?}"),
            &pushed,
            &publish::Kept::as_artifact(pushed.output()),
            Some(&scratch.0),
        ));
    }

    let replaced = ReplacedBranch {
        identity: resolution.key.clone(),
        branch: branch.to_owned(),
        remote,
        old_head: Sha(expected.to_string()),
        new_head: Sha(rewritten.to_string()),
    };
    stream.emit(EventKind::BranchReplaced, object(json!(replaced)));
    Ok(replaced)
}

/// Refuse a base branch, and answer the identity's registered base.
///
/// Two questions, because they part when a repository's default branch is renamed: the
/// base this host's checkout recorded, and the one the origin names now. An origin that
/// will not say refuses the verb rather than leaving its default branch unguarded, and so
/// does one without the registered base, which is what the boundary check and the hook
/// compare the rewritten commit with.
fn refuse_a_base(resolution: &Resolution, branch: &str) -> Result<String> {
    let registered = git::default_branch(&resolution.publication, ORIGIN)?;
    if branch == registered {
        return Err(refused(format!(
            "{branch:?} is the registered base of {}, and a base branch is never replaced",
            resolution.key
        )));
    }
    let now = git::bases_now(&resolution.publication, ORIGIN, &registered)?;
    match now.default {
        Some(default) if *default == *branch => Err(refused(format!(
            "{branch:?} is the default branch of the origin of {}, and a base branch is never \
             replaced",
            resolution.key
        ))),
        Some(_) if now.has_registered => Ok(registered),
        Some(default) => Err(refused(format!(
            "the registered base of {}, {registered:?}, is missing from its origin, whose \
             default branch is {default:?}. Run `git fetch origin` and then `git remote \
             set-head origin {default}` in {}, then run this again",
            resolution.key,
            resolution.publication.display()
        ))),
        None => Err(refused(format!(
            "the origin of {} names no default branch, so {branch:?} cannot be told from it. \
             Point the origin's `HEAD` at a branch it has, then run this again",
            resolution.key
        ))),
    }
}

/// The first repository holding the commit `named` names, and that commit — which is not
/// `named` itself where that is an annotated tag's id.
fn locate<'a>(checkouts: &'a [PathBuf], named: &ObjectId) -> Option<(&'a Path, ObjectId)> {
    checkouts.iter().find_map(|checkout| {
        git::has_commit(checkout.as_path(), &Sha(named.to_string()))
            .then(|| git::pinned_commit(checkout, named.as_str()))
            .flatten()
            .map(|commit| (checkout.as_path(), commit))
    })
}

/// Refuse where the origin has the branch anywhere but at `expected`.
///
/// An origin that would not say answers nothing here, and the push's own lease decides.
fn hold_the_lease(publication: &Path, branch: &str, expected: &ObjectId) -> Result<()> {
    let stands = match git::remote_tip(publication, ORIGIN, branch, &[])? {
        RemoteTip::At(tip) if tip == *expected => return Ok(()),
        RemoteTip::Unknown => return Ok(()),
        RemoteTip::At(tip) => format!("has it at {tip}"),
        RemoteTip::Absent => "has no such branch".to_owned(),
    };
    Err(Error::SyncConflict {
        reason: format!(
            "the lease on {branch:?} failed: it was expected at {expected}, and the origin \
             {stands}. Nothing was replaced. Fetch the branch, rewrite what the origin has now, \
             and run this again expecting that head"
        ),
    })
}

/// Push the rewritten commit over exactly the expected head, through the `pre-push` hook.
fn push(
    worktree: &Path,
    branch: &str,
    expected: &ObjectId,
    rewritten: &ObjectId,
    base: &str,
) -> Result<git::Pushed> {
    let pushing = git::push_replacing(
        worktree,
        &format!("{rewritten}:refs/heads/{branch}"),
        ORIGIN,
        Some(expected.as_str()),
        &merge_path::comparison_env(ORIGIN, base),
        &|| false,
    )?;
    match pushing {
        git::Pushing::Ran(pushed) => Ok(pushed),
        // llmlint: ignore[changed_behavior_has_e2e] unreachable: the push is handed a stop
        // that never fires, so no journey can produce it; the type still has to be answered.
        git::Pushing::Stopped { .. } => Err(refused(format!(
            "the push replacing {branch:?} was stopped; read the branch on the origin before \
             running this again"
        ))),
    }
}

/// The branch's own session stream where a session record names the branch, and otherwise
/// `replace-branch-<slug>`, as a preservation is recorded.
fn open_stream(resolution: &Resolution, branch: &str) -> Result<Stream> {
    let token = workspace::all()?
        .into_iter()
        .find(|record| record.identity == resolution.key && *record.branch == *branch)
        .map(|record| record.token.to_string())
        .unwrap_or_else(|| format!("replace-branch-{}", policy::branch_slug(branch)));
    let mut stream = Stream::open(&token)?;
    stream.label("identity", &resolution.key);
    Ok(stream)
}

/// A complete commit id as the caller typed it, in git's own lower-case spelling.
fn commit_id(what: &str, typed: &str) -> Result<ObjectId> {
    ObjectId::parse(&typed.to_ascii_lowercase()).ok_or_else(|| {
        refused(format!(
            "the {what} {typed:?} is not a complete commit id; `git rev-parse` prints one"
        ))
    })
}

fn refused(why: String) -> Error {
    Error::Invalid {
        reason: format!("{why}. Nothing was pushed"),
    }
}

/// The directory one replacement is pushed from, removed however the verb ends.
struct Scratch(PathBuf);

impl Scratch {
    fn cut() -> Result<Self> {
        let directory = home::workspaces_dir()?
            .join("replacements")
            .join(ids::unique());
        home::ensure_dir(&directory)?;
        Ok(Self(directory))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
