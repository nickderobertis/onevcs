//! Publishing a branch that is named rather than held by a session.
//!
//! `recover` and `publish-branch` are two verbs over one path: find the branch
//! wherever the identity left it, cut a disposable clone and a worktree from it,
//! merge the change base it is published onto, and hand the result to
//! [`publish::run`]. What separates them is the *provenance* they accept —
//! `recover` takes interrupted work and writes the attestation that clears its
//! marker, `publish-branch` takes work that is already complete — and nothing
//! else. Both are here so that neither can drift into locating, cloning, or
//! merging differently from the other.
//!
//! Every refusal this module writes names the command that resolves it. A branch
//! reached by name is reached by an operator who has already been refused
//! somewhere else, and a diagnosis with no next command is what sends them back
//! to raw `git`.

use std::path::{Path, PathBuf};

use crate::boundary::TermScope;
use crate::error::{self, Error, Result};
use crate::host::Hosting;
use crate::publish::{self, PublishOutcome, Subject};
use crate::registry::Registry;
use crate::rules::MergePolicy;
use crate::store::{self, Resolution};
use crate::stream::Stream;
use crate::workspace::{self, Ref};
use crate::{git, guidance, home, ids, lock, policy, provenance, publishing, sweep};

/// Which verb is landing the branch.
///
/// It decides the run directory the work is done in, and — because every shared
/// refusal below has to name the command an operator would run again — how that
/// command is spelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    /// `onevcs recover`: interrupted work, published with an attestation.
    Recover,
    /// `onevcs publish-branch`: work that is already complete.
    PublishBranch,
}

impl Verb {
    /// The command's own name.
    pub fn name(self) -> &'static str {
        match self {
            Verb::Recover => "recover",
            Verb::PublishBranch => "publish-branch",
        }
    }

    /// The exact invocation that runs this verb over one branch again, quoted so
    /// that running it as printed runs it over the same two arguments.
    pub fn command(self, branch: &str, repo: &Path) -> String {
        let repo = repo.to_string_lossy();
        guidance::command(["onevcs", self.name(), branch, "--repo", &repo])
    }

    /// Where under the state root this verb's disposable clones live.
    pub fn runs(self) -> &'static str {
        match self {
            Verb::Recover => "recoveries",
            Verb::PublishBranch => "publications",
        }
    }

    /// Every verb that cuts a run root under the state root.
    ///
    /// `onevcs sweep` reaps exactly the families this names, so the verbs that make
    /// those directories and the verb that reaps them cannot come to disagree about
    /// where they are.
    pub const ALL: [Verb; 2] = [Verb::Recover, Verb::PublishBranch];
}

/// One located branch, cut into a clone of its own and ready to be published.
pub struct Landing {
    /// Which verb prepared it, so a refusal after this point names that command.
    pub verb: Verb,
    /// The identity the branch belongs to.
    pub resolution: Resolution,
    /// The repository as the operator named it, which is what `--repo` gets back.
    pub repo_argument: PathBuf,
    /// The policy the identity's rules resolve to, and where each field came from.
    pub resolved: policy::Resolved,
    /// The rules file an operator would edit to change that policy — the one that
    /// was read, or the conventional path where one would go.
    pub rules_file: PathBuf,
    /// The policy this run publishes under, once `--policy` has narrowed it.
    pub effective: MergePolicy,
    /// The provenance vocabulary this host reads and writes.
    pub trailers: provenance::Trailers,
    /// The checkout the branch was read out of. It keeps the branch, so a
    /// publication that does not land is never also the thing that lost the work.
    pub source: PathBuf,
    /// The disposable clone the branch was imported into.
    pub clone: PathBuf,
    /// The tree this landing is built in.
    pub worktree: PathBuf,
    /// Where preserved merge-path logs are written.
    pub run_root: PathBuf,
    /// The branch itself.
    pub branch: Ref,
    /// What the branch is published onto and compared against: the branch below it
    /// while its stack stands, and the identity's root once that stack has landed —
    /// which is what `prepare` settled before this existed.
    pub change_base: Ref,
    /// The change base as it is actually compared: origin's copy where there is one.
    // llmlint: ignore[invalid_states_unrepresentable] deliberately not a `Ref`, which
    // is this crate's *branch name* — `branch`, `base`, and `change_base` beside it
    // are ones. This is a comparison target, and the whole point of it is that it may
    // be a remote-tracking ref instead: spelling it as a branch name is what would let
    // it be passed where a branch is expected. `vcs::base_ref` answers a `String` for
    // the same reason at every other caller.
    pub compared_change_base: String,
    /// What this run has seen the host's copy of this branch at, which is the commit
    /// a replay's push may replace and nothing else.
    ///
    /// Read out of the checkout the branch was found in and before this run fetched
    /// anything: a value taken after the fetch would be wherever the host is *now*,
    /// including a move this run never saw, and leasing on that authorizes replacing
    /// it. `None` is a host copy this run cannot vouch for, which is refused rather
    /// than pushed over.
    // llmlint: ignore[invalid_states_unrepresentable] `git::tip` answered it.
    pub observed: Option<String>,
    /// The recorded stack tip this branch's own commits are replayed from, when the
    /// change below it has already landed on the root base.
    // llmlint: ignore[invalid_states_unrepresentable] `git::tip` answered it, and this
    // module carries it to `publish::reconcile` unchanged; the crate's `Sha` wraps an
    // unvalidated `String` at the public surface and would make no state here
    // unrepresentable.
    pub stack_replay: Option<String>,
    /// This landing's two leases, and the release of its build workspace when it ends.
    ///
    /// Declared last, so it is the last field released: anything a landing cleans up
    /// when it goes is done while the branch still reads as held.
    _tenancy: Tenancy,
}

/// What a landing holds while it lives, and gives back when it ends.
///
/// Made the moment both leases are taken in [`prepare`] — before anything is cloned —
/// so a landing refused anywhere after that point ends through the same release as
/// one that published.
struct Tenancy {
    verb: Verb,
    run_root: PathBuf,
    /// The checkout the branch was read out of, which is where a branch this landing
    /// did not land is preserved.
    source: PathBuf,
    /// The occupancy lease on the run root, for as long as the landing lives.
    ///
    /// Held rather than read, which is why it is spelled the way `queue.rs` spells
    /// the same thing: what it says is "a publication is being made in here", and it
    /// says it to `onevcs sweep`, which proves a run root abandoned by taking this
    /// same identity exclusively. Handed to [`sweep::release`] when the landing ends,
    /// and released by the OS if this process dies first — so a crashed publication
    /// leaves a directory the sweep may reap rather than one nothing will ever take.
    lease: Option<lock::Guard>,
    /// The hold this publication has on its branch, which is what the branch
    /// inventory reads as `publication-running` while it lasts.
    ///
    /// Taken before the first fetch into this landing's clone and released after the
    /// release of the workspace — after the publication's last event, since every
    /// event is written while the landing is still borrowed — and by the OS if this
    /// process dies first. Declared last, so nobody reading the inventory finds the
    /// branch unheld while its workspace is being torn down.
    _publication: publishing::Lease,
}

impl Drop for Tenancy {
    /// Release the build workspace, completed, refused or failed alike.
    ///
    /// Said on stderr and never a failure of the landing: whatever the publication
    /// answered has already happened, and turning it into an error over the clean-up
    /// would send somebody to land work that is landed. A workspace kept is said with
    /// why; one released is said only where processes had to be stopped for it.
    fn drop(&mut self) {
        let Some(lease) = self.lease.take() else {
            return;
        };
        let verb = self.verb.name();
        let run_root = self.run_root.display();
        match sweep::release(&self.run_root, &self.source, lease) {
            Ok(sweep::Release::Released { stopped }) if !stopped.is_empty() => eprintln!(
                "onevcs: stopped {} still working in the workspace this {verb} built in, {run_root}, \
                 and released it",
                stopped
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
            Ok(sweep::Release::Released { .. }) => {}
            Ok(sweep::Release::Kept(why)) => eprintln!(
                "onevcs: kept the workspace this {verb} built in, {run_root}: {why}. `onevcs \
                 sweep` reclaims it once that no longer holds",
                why = why.describe(),
            ),
            Err(error) => eprintln!(
                "onevcs: warning: the workspace this {verb} built in, {run_root}, could not be \
                 released: {error}. `onevcs sweep` reports what it kept and why"
            ),
        }
    }
}

/// The tip a repository still has for a branch a preserved commit recorded.
///
/// The remote's copy first and the local branch second, which is the order every
/// other comparison here resolves a base in.
fn stack_tip(repo: &Path, base: &str) -> Option<String> {
    git::tip(repo, &format!("origin/{base}")).or_else(|| git::tip(repo, base))
}

/// Locate a branch and cut the clone and worktree a publication of it needs.
///
/// A `--policy` that widens is refused here rather than after the clone: it is
/// decidable from the rules alone, and a refusal an operator meets after a minute
/// of git reads as a failure rather than as an argument they can fix.
pub fn prepare(
    registry: &Registry,
    verb: Verb,
    repo: &Path,
    branch: &str,
    requested: Option<MergePolicy>,
) -> Result<Landing> {
    // A path this build cannot read as text is refused where every `--repo` is,
    // rather than resolved through a lossy rendering of itself.
    let resolution = store::resolve_path(registry, repo)?;
    // Held for the whole preparation, as every session operation over the checkout
    // holds it: the search below reads the checkout, and so does the clone it lends.
    let _lent = crate::workspace::lend(&resolution.publication)?;
    let (file, rules_source) = policy::load(registry)?;
    let trailers = provenance::from_rules(&file);
    if !git::is_valid_branch_name(branch) {
        return Err(Error::Invalid {
            reason: format!(
                "{branch:?} is not a valid branch name; `onevcs recoverable` lists every \
                 preserved branch by name and the checkout it is in"
            ),
        });
    }
    let normalized = store::normalize(&resolution.identity.origin);
    let resolved = policy::resolve(&file, &rules_source, &normalized, &resolution.publication)?;
    let rules_file = rules_source.file()?;
    let effective = publish::effective_policy(&resolved.policy, requested)?;
    let base = Ref::from_git(git::default_branch(&resolution.publication, "origin")?);
    refuse_unfinished_merges(
        registry,
        &resolution,
        branch,
        &format!("land it with `{}`", verb.command(branch, repo)),
    )?;
    // Held until this landing's own clone has read everything it takes from the copy.
    let located = locate(
        registry,
        &resolution,
        branch,
        &base,
        &format!("land it with `{}`", verb.command(branch, repo)),
    )?;
    let source = located.checkout.clone();

    // The retention rule, enforced where the run roots are made and before this run's
    // own is cut, so it is never a candidate. A landing is not refused over it: what
    // it reclaims is the previous runs' leftovers, and a publication lost to those is
    // the failure the rule exists to prevent.
    if let Err(error) = sweep::enforce(verb) {
        eprintln!(
            "onevcs: warning: the {family} workspaces could not be reclaimed before this \
             landing: {error}. `onevcs sweep` reports what it kept and why",
            family = verb.runs(),
        );
    }
    let run_root = home::workspaces_dir()?.join(verb.runs()).join(format!(
        "{}-{}",
        policy::branch_slug(branch),
        ids::unique()
    ));
    home::ensure_dir(&run_root)?;
    // Taken the moment the directory exists, before anything is cloned into it: a
    // sweep running beside a landing that had not taken it yet reads a directory
    // being filled as one nobody wants. Nothing else can be holding it — the name
    // carries `ids::unique()` — so a lease that will not come is a state root
    // somebody other than onevcs is writing in, and no journey can build one.
    let lease = lock::try_shared(&workspace::occupancy_identity(&run_root))?.ok_or_else(|| {
        Error::Invalid {
            reason: format!(
                "the run root {} is already occupied; nothing else should hold a run root this                  command just cut, so the state root under {} is being written to by something                  other than onevcs",
                run_root.display(),
                home::workspaces_dir()
                    .map(|dir| dir.display().to_string())
                    .unwrap_or_else(|_| "the workspaces directory".to_owned()),
            ),
        }
    })?;
    let clone = run_root.join("clone");
    let worktree = run_root.join("worktree");
    // Before anything is fetched into the clone: from here until the landing is
    // dropped, a reader of the branch inventory sees this branch as held by the
    // publication being made in `worktree`.
    let publication = publishing::Lease::take(&resolution.key, branch, &run_root, &worktree)?;
    let tenancy = Tenancy {
        verb,
        run_root: run_root.clone(),
        source: source.clone(),
        lease: Some(lease),
        _publication: publication,
    };

    // Where this run has actually *seen* the host's copy of the branch: the
    // remote-tracking ref in the checkout the branch was found in, read before
    // anything here fetches. The clone's own copy of that ref is no answer — the
    // fetch below sets it to whatever the host has now, so a lease taken from it
    // would name a commit nobody here observed and authorize replacing it. That is
    // the whole of what a lease is for.
    let observed = git::tip(&source, &format!("origin/{branch}"));

    let origin = git::remote_url(&source, "origin")
        .unwrap_or_else(|_| source.to_string_lossy().into_owned());
    // Borrowed from a registered checkout, never from the copy the branch is read out
    // of: that copy may be a run clone or a pool slot, and making one a lender would
    // mean writing its retention keys while sibling searches — and a slot's worker —
    // read it. The checkout's keys are set with no session operation reading it.
    let lender = lender_for(registry, &resolution, &source);
    crate::workspace::retain_alone(&lender)?;
    git::clone_borrowing(&lender, &source, &clone, &origin, &base)?;
    if !git::import_branch(&clone, &source, branch)? {
        return Err(error::at("read branch out of", &source)(branch));
    }
    // Publication reads committed blobs and uploads LFS objects separately. Its
    // disposable checkout needs pointers, not downloads of unchanged base media.
    git::worktree_add_publication(&clone, &worktree, branch)?;
    git::fetch(&clone, "origin")?;
    let hosted = git::tip(&clone, &format!("origin/{branch}"));

    let compared = crate::vcs::base_ref(&clone, &base);
    // A recorded base is read back out of a commit the repository carries, so it is
    // input to be checked rather than a name this process already decided.
    let recorded = match provenance::recorded_change_base(&clone, &compared, branch, &trailers)? {
        Some(recorded) => Some(Ref::try_from(recorded).map_err(|reason| Error::Invalid {
            reason: format!(
                "branch {branch:?} records the base it was stacked on as {reason}: the {} trailer \
                 on its preserved commit is not a branch, so nothing here can tell which base it \
                 belongs on. `onevcs recoverable --json` reports the value as it stands; correct \
                 that trailer on the branch in {}, then land it with `{}`",
                trailers.change_base(),
                source.display(),
                verb.command(branch, repo),
            ),
        })?),
        // No trailer: the base the session that cut the branch recorded, which is the
        // base `recoverable` and `status` judge it against and offer this command
        // under — a change drafted on a stack base belongs on that stack base, and
        // publishing it onto the root would land its parents' work as its own. Only a
        // base the clone can still name: one deleted when it landed leaves the root,
        // exactly as before there was a record to read.
        // Records that cannot be read refuse rather than answer the root.
        None => crate::vcs::recorded_base(&workspace::all()?, &resolution.key, branch)
            .filter(|recorded| *recorded != base && stack_tip(&clone, recorded).is_some()),
    };
    // A branch whose recorded stack has landed belongs on the root base, and carries
    // the change below it as commits the root has only as one squashed equivalent. So
    // the target moves to the root here, before anything is compared against it, and
    // the tip it was stacked at is what its own commits are replayed from.
    //
    // The tip comes from whatever ref still names the recorded base, and a recorded
    // base no ref resolves is refused below rather than published around: a branch
    // deleted when its own change merged leaves none — every fetch here prunes — and
    // nothing can then tell which of this branch's commits are the change below's.
    let (change_base, stack_replay) = match recorded {
        Some(recorded) if recorded != base => {
            // A recorded base nothing resolves is refused rather than handed on as a
            // name: git would meet it as an unknown revision, and the branch would be
            // reported to an operator as a failed comparison rather than as work
            // whose stack has to be restored before it can be published.
            let tip = stack_tip(&clone, &recorded).ok_or_else(|| Error::Invalid {
                reason: format!(
                    "branch {branch:?} records the base it was stacked on as {recorded:?}, and \
                     neither {source} nor its origin has that branch, so nothing can tell which \
                     of the branch's commits belong to the change below it. Restore or push \
                     {recorded:?}, or correct the {trailer} trailer on the branch in {source}, \
                     then land it with `{command}`",
                    source = source.display(),
                    trailer = trailers.change_base(),
                    command = verb.command(branch, repo),
                ),
            })?;
            if publish::root_is_known_to_carry_the_stack(&clone, branch, &base, &tip)? {
                (base.clone(), Some(tip))
            } else {
                (recorded, None)
            }
        }
        Some(recorded) => (recorded, None),
        None => (base.clone(), None),
    };
    let compared_change_base = crate::vcs::base_ref(&clone, &change_base);
    // A replay rewrites the branch, so what it pushes is no descendant of the host's
    // copy and the push may only go through against a commit this run saw there.
    // With a copy on the host and no such observation — the branch reached the host
    // from somewhere this checkout has never fetched — there is nothing to lease on,
    // and an unleased push of a rewritten branch is exactly the overwrite all of
    // this exists to prevent. Refuse here, before anything is built, and name the fetch that
    // supplies the observation.
    if stack_replay.is_some() && observed.is_none() {
        if let Some(hosted) = &hosted {
            return Err(Error::SyncConflict {
                reason: format!(
                    "{branch:?} is on the host at {hosted}, and nothing in {source} has ever seen \
                     it there — so this run has no commit it can safely replace. This publication \
                     replays the branch onto {change_base:?}, and pushing it without knowing what \
                     it replaces could overwrite work nobody here has seen. Nothing was pushed \
                     and the branch is retained. Fetch the host's copy with `{fetch}`, reconcile \
                     it with the branch, and then land it with `{command}`",
                    source = source.display(),
                    fetch = guidance::command([
                        "git",
                        "-C",
                        &source.to_string_lossy(),
                        "fetch",
                        "origin",
                        branch
                    ]),
                    command = verb.command(branch, repo),
                ),
            });
        }
    }

    Ok(Landing {
        verb,
        resolution,
        repo_argument: repo.to_path_buf(),
        resolved,
        rules_file,
        effective,
        trailers,
        source,
        clone,
        worktree,
        run_root,
        branch: Ref::from_git(branch),
        change_base,
        compared_change_base,
        observed,
        stack_replay,
        _tenancy: tenancy,
    })
}

impl Landing {
    /// Every incomplete marker the branch carries that no attestation covers.
    pub fn unattested(&self) -> Result<Vec<String>> {
        provenance::unattested(
            &self.clone,
            &self.compared_change_base,
            &self.branch,
            &self.trailers,
        )
    }

    /// Every marker prefix the branch carries that this host cannot read.
    pub fn unrecognized(&self) -> Result<Vec<crate::rules::TrailerPrefix>> {
        provenance::unrecognized(
            &self.clone,
            &self.compared_change_base,
            &self.branch,
            &self.trailers,
        )
    }

    /// What the branch has that its change base does not.
    pub fn ahead(&self) -> Result<Vec<git::CommitMessage>> {
        git::log_messages(&self.clone, &self.compared_change_base, &self.branch)
    }

    /// The invocation that runs this verb over this branch again.
    pub fn command(&self) -> String {
        self.verb.command(&self.branch, &self.repo_argument)
    }

    /// The invocation that reports which policy this repository resolves to.
    ///
    /// It takes the same argument this verb did, so an operator sent to it is sent
    /// with what they already typed rather than with a second thing to work out.
    pub fn rules_check(&self) -> String {
        let repo = self.repo_argument.to_string_lossy();
        guidance::command(["onevcs", "rules", "check", &repo])
    }

    /// The invocation that runs the *other* branch-keyed verb over it.
    pub fn command_for(&self, verb: Verb) -> String {
        verb.command(&self.branch, &self.repo_argument)
    }

    /// Why a marker written under an unconfigured prefix is refused, and what to do.
    ///
    /// One sentence for both verbs: whichever asked, the branch is interrupted work
    /// under a vocabulary this host cannot read, so the configuration to change is
    /// the same and the verb that lands it afterwards is `recover`.
    pub fn unreadable_prefix(&self, prefix: &crate::rules::TrailerPrefix) -> String {
        format!(
            "branch {:?} carries provenance under the trailer prefix {prefix:?}, which this host \
             is not configured to read. Set trailer_prefix to {prefix:?} in the rules file at {}, \
             which must declare version {} to carry that key; confirm it with `{}`, then land \
             it with `{}`. Until then nothing may publish it as though it were complete",
            self.branch,
            self.rules_file.display(),
            policy::VERSION,
            self.rules_check(),
            self.command_for(Verb::Recover),
        )
    }

    /// Refuse now if nothing on the branch could be the subject it publishes under.
    ///
    /// Asked before the branch is written to, deliberately: the answer depends only
    /// on the commits and the explicit title, and the fix for it *is* the title —
    /// so meeting the refusal after an attestation commit had already been written
    /// would leave an operator resolving it on work this verb had changed under
    /// them. Publication asks the same question again over the merged tree, through
    /// the same function, so the two cannot come to differ.
    pub fn check_subject(&self, title: Option<&Subject>) -> Result<()> {
        publish::subject_for(
            &self.clone,
            &self.compared_change_base,
            &self.branch,
            &self.branch,
            title.map(|title| &**title),
            &self.trailers,
        )
        .map(|_| ())
    }

    /// Bring the branch level with the change base before anything is verified.
    ///
    /// Through [`publish::reconcile`], so this verb and `publish` cannot come to sync
    /// a branch differently — and, for a branch that is not replayed, only where the
    /// identity's `base_merge` says so, decided and recorded through the same function
    /// a session's publication asks.
    ///
    /// A conflict here is deterministic — the same two trees conflict on every re-run
    /// — so the refusal names what would change the answer, where the branch is, and
    /// the command that lands it afterwards, rather than leaving the work to be
    /// salvaged with raw `git` and `gh`. A recorded change base that is not a branch,
    /// or that no ref resolves, never reaches this: `prepare` refuses it there, where
    /// the record is read, rather than letting the root stand in for it.
    pub fn sync_change_base(&self, stream: &mut Stream, hosting: &dyn Hosting) -> Result<()> {
        if self.stack_replay.is_none() {
            let _about = crate::usage::about(&self.resolution.key, Some(&self.branch));
            let decision = crate::base_merge::decide(
                self.resolved.base_merge.value,
                &crate::base_merge::Merging {
                    repo: &self.worktree,
                    integrated: &self.compared_change_base,
                    base: &self.change_base,
                    branch: &self.branch,
                    identity: &self.resolution.key,
                    hosting,
                    // A publication's own sync: nobody else brings the base in.
                    brought_in: crate::base_merge::BaseBroughtIn::Here,
                },
            )?;
            crate::base_merge::record(stream, &self.branch, &self.change_base, &decision);
            if !decision.merges() {
                return Ok(());
            }
        }
        let reconciled = publish::reconcile(
            &self.worktree,
            &self.compared_change_base,
            &self.branch,
            self.stack_replay.as_deref(),
        )?;
        let publish::Reconciled::Conflicted(attempted, conflict) = reconciled else {
            return Ok(());
        };
        publish::report_conflict(stream, &self.branch, &self.change_base, &conflict, None);
        let conflicting = guidance::listed(conflict.paths());
        // Which resolution the refusal names follows what was attempted, for the
        // reason the refusal exists at all: a branch whose stack parent has already
        // landed is one that merging the base conflicts with by construction, so
        // sending an operator to merge it is sending them to reproduce this.
        Err(Error::SyncConflict {
            reason: match attempted {
                publish::Reconciliation::Replay { from } => format!(
                    "{compared} conflicts with {branch:?} in {conflicting}, and re-running will \
                     conflict again: {compared} already carries what {branch:?} was stacked on, so this verb \
                     replays only its own commits onto {compared} and nothing about either has \
                     changed. The branch is retained in {source} — resolve the conflict on it \
                     there, by replaying it with `{replay}` and committing the resolution, and \
                     then land it with `{command}`, which is what publishes it",
                    compared = self.compared_change_base,
                    branch = self.branch,
                    source = self.source.display(),
                    replay = guidance::command([
                        "git",
                        "rebase",
                        "--onto",
                        &self.compared_change_base,
                        &from,
                        &self.branch,
                    ]),
                    command = self.command(),
                ),
                publish::Reconciliation::Merge => format!(
                    "{compared} conflicts with {branch:?} in {conflicting}, and re-running will \
                     conflict again: this verb merges {compared} into the branch and nothing about either has \
                     changed. The branch is retained in {source} — resolve the conflict on it \
                     there, by merging {compared} into it and committing the resolution, and then \
                     land it with `{command}`, which is what publishes it",
                    compared = self.compared_change_base,
                    branch = self.branch,
                    source = self.source.display(),
                    command = self.command(),
                ),
            },
        })
    }

    /// Verify the branch and land it under the policy this run publishes with.
    ///
    /// The source keeps the branch on failure: a publication that did not land must
    /// not also be the thing that lost the work.
    pub fn publish(
        &self,
        title: Option<Subject>,
        body: Option<String>,
        term_scope: &TermScope,
        hosting: &dyn Hosting,
        stream: &mut Stream,
    ) -> Result<PublishOutcome> {
        let context = publish::Context {
            resolution: self.resolution.clone(),
            policy: self.resolved.policy.clone(),
            effective: self.effective,
            repo: self.clone.clone(),
            worktree: self.worktree.clone(),
            branch: self.branch.clone(),
            // Resolved and acted on before this publishes: `prepare` moved a landed
            // stack to the root and `sync_change_base` replayed it, so what is left
            // is one branch this lands on and is compared against — and, where that
            // replay rewrote a branch the host already has, a push that replaces
            // exactly the commit this run found there.
            target: publish::Target::Base(self.change_base.clone()),
            push: match (&self.stack_replay, &self.observed) {
                (Some(_), Some(replaced)) => publish::Push::Replacing {
                    replaced: replaced.clone(),
                },
                _ => publish::Push::Forward,
            },
            run_root: self.run_root.clone(),
            // The source keeps the branch, so the source is where the landing this
            // publication records has to end up: the clone below it is released when
            // the landing ends.
            preserved_into: self.source.clone(),
            title,
            // Both branch-keyed verbs carry a caller's body now: a branch is landed
            // by whichever verb its provenance belongs to, and which one that was is
            // no reason for the change request to describe itself differently.
            body,
            // A branch-keyed verb has no caller to take a reason from, and landing a
            // branch somebody else drafted is exactly the call that says the reason
            // no longer holds. Publishing without one takes the draft lifecycle — the
            // same one a session's publication takes, through the same `publish::run`.
            draft: None,
            drafts: self.resolved.drafts.clone(),
            base_merge: self.resolved.base_merge.value,
            checks_wait: self.resolved.checks_wait.clone(),
            trailers: Vec::new(),
            provenance: self.trailers.clone(),
            hosting,
            cancellation: &publish::NeverCancelled,
            built: publish::Built::InWorkspace,
            term_scope: term_scope.clone(),
            adopt: None,
        };
        let mut outcome = publish::run(&context, stream);
        if matches!(outcome, Err(_) | Ok(PublishOutcome::Failed { .. })) {
            let _ = git::copy_branch(&context.repo, &self.source, &self.branch);
            // This stream is one per branch name across repositories, so what the
            // push put on origin is read off origin rather than off the stream. A
            // commit the checkout does not hold is never written.
            if let Ok(git::RemoteTip::At(remote)) =
                git::remote_tip_read(&self.source, "origin", &self.branch)
            {
                git::record_on_origin(&self.source, &self.branch, &remote);
            }
        }
        // The command that lands a pushed branch whose merge path could not be read is
        // the one `onevcs status` names for it, and that is decided by the copy just
        // handed back: a recovery's attestation is in it now, so `recover` would refuse
        // it and `publish-branch` takes it.
        match &mut outcome {
            Err(crate::Error::PushedUnverified { reason })
            | Ok(PublishOutcome::Failed {
                kind: publish::FailureKind::PushedUnverified,
                reason,
                ..
            }) => *reason = publish::relanded(&context, reason),
            _ => {}
        }
        outcome
    }
}

/// What one copy of a branch holds that the base it would be published onto does not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holds {
    /// Content the base does not have: work a publication would land.
    Work,
    /// Nothing the base does not already have. Publishing this copy would answer that
    /// there is nothing to publish, and passing it over discards nothing.
    WhatTheBaseHas,
}

/// One checkout's copy of a branch: the commit the name stands at there — a name being
/// what two copies already have in common — and what that copy holds.
struct Held {
    checkout: PathBuf,
    // llmlint: ignore[invalid_states_unrepresentable] `git::tip` answered it, as every
    // other commit this module carries did; the crate's `Sha` wraps an unvalidated
    // `String` at the public surface and would make no state here unrepresentable.
    tip: String,
    holds: Holds,
}

impl Held {
    /// One spelling for both the line that chooses and the refusal that cannot, so an
    /// operator compares the same facts either way — and a copy the base already
    /// carries says so, because it is a checkout holding the branch that nonetheless
    /// answers for none of it.
    fn describe(&self) -> String {
        format!(
            "{} at {}{}",
            self.checkout.display(),
            self.tip,
            match self.holds {
                Holds::Work => "",
                Holds::WhatTheBaseHas => " (already in the base)",
            }
        )
    }
}

/// The copy [`locate`] chose, and the search it chose it from, still held.
pub(crate) struct Located {
    /// The checkout the branch is read out of.
    pub checkout: PathBuf,
    /// Keeps every run clone the search read from being reclaimed until it is dropped.
    _search: crate::workspace::Searched,
    /// Keeps a close from excluding the chosen checkout before its caller reads it.
    _checkout: crate::checkout_reads::Pinned,
}

/// The registered checkout a publication of a branch read out of `source` borrows its
/// objects from: `source` itself where it is one, else the checkout `source` borrows
/// from, else the identity's publication checkout — whatever of the branch none of them
/// holds is fetched out of `source` into the publication's own store.
fn lender_for(registry: &Registry, resolution: &Resolution, source: &Path) -> PathBuf {
    let registered = |path: &Path| {
        registry
            .checkouts
            .values()
            .any(|checkout| checkout.identity == resolution.key && checkout.path == path)
    };
    if registered(source) {
        return source.to_path_buf();
    }
    crate::pool::lender_of(source)
        .filter(|lender| registered(lender))
        .unwrap_or_else(|| resolution.publication.clone())
}

/// Refuse a branch some worktree of its identity holds an unfinished merge into.
///
/// What a session opened over a conflicted continuation leaves until its worker
/// concludes the merge. Every checkout and run clone [`locate`] searches is asked,
/// and every worktree of each that has the branch checked out: the merge is in a
/// worktree, never in a ref, so the copy `locate` would pick carries none of it and a
/// landing read from that copy would publish the branch as if the conflict were not
/// there. `then` is what to do once the merge is concluded.
pub(crate) fn refuse_unfinished_merges(
    registry: &Registry,
    resolution: &Resolution,
    branch: &str,
    then: &str,
) -> Result<()> {
    let _reads = crate::checkout_reads::identity(&resolution.key)?;
    let search = crate::workspace::checkouts_held(registry, resolution)?;
    for checkout in &search.checkouts {
        if !git::is_repo(checkout) {
            continue;
        }
        for (worktree, on) in git::worktree_heads(checkout)? {
            if on.as_deref() == Some(branch) {
                crate::vcs::refuse_unfinished_merge(&worktree, branch, then)?;
            }
        }
    }
    Ok(())
}

/// Find the checkout a branch can be read out of, and the copy of it that is the
/// work rather than the name.
///
/// Searches [`crate::workspace::checkouts_of`] and answers with the copy carrying every
/// other — or every other but copies holding only clean base merges beyond it, which are
/// kept and passed over ([`only_clean_base_merges`]) — refusing where none does. Which copies are compared, and why it is a
/// comparison rather than a tier order, is this crate's `AGENTS.md`.
///
/// `next` is the clause the divergence refusal ends in — what to do with the branch once
/// the copies are reconciled — and it is a parameter rather than spelled from a
/// [`Verb`] because the three verbs that reach here are not all landing one: `import`
/// comes here for the source it takes when nobody passed `--from`, and what it sends an
/// operator back to is that same import.
///
/// Every run clone searched is held against reclamation while it is compared, and the
/// answer keeps holding them ([`Located`]) for a caller that goes on reading the copy
/// it chose: another session's open reclaims a closed session's clone the moment its
/// branches are on origin, and that clone is often the copy a continuation is after.
pub(crate) fn locate(
    registry: &Registry,
    resolution: &Resolution,
    branch: &str,
    base: &str,
    next: &str,
) -> Result<Located> {
    let _reads = crate::checkout_reads::identity(&resolution.key)?;
    let search = crate::workspace::checkouts_held(registry, resolution)?;
    let searched = &search.checkouts;
    let current = crate::vcs::base_commit(&resolution.publication, base);
    let mut held: Vec<Held> = Vec::new();
    for candidate in searched {
        // The branch's own commit, by its full ref name so that a tag or a
        // remote-tracking ref of the same name is not read as a copy of the branch:
        // what the copies are chosen between by is commits. A checkout that is not a
        // repository, or whose ref resolves to no commit of its own, holds no copy to
        // choose at all.
        let Some(tip) = git::is_repo(candidate)
            .then(|| git::tip(candidate, &format!("refs/heads/{branch}")))
            .flatten()
        else {
            continue;
        };
        let compared = crate::vcs::judged_against(candidate, base, current.as_ref());
        let holds = match git::trees_differ(candidate, &compared, branch)? {
            true => Holds::Work,
            false => Holds::WhatTheBaseHas,
        };
        held.push(Held {
            checkout: candidate.clone(),
            tip,
            holds,
        });
    }
    // One copy is the state this search has always answered for, and it answers the same
    // way: there was nothing to compare.
    let [first, second, ..] = held.as_slice() else {
        let Some(only) = held.first() else {
            return Err(nowhere(&resolution.key, branch, searched));
        };
        announce(branch, only, &held);
        return Ok(Located {
            checkout: only.checkout.clone(),
            _checkout: crate::checkout_reads::pin(&only.checkout)?,
            _search: search,
        });
    };
    if held.iter().all(|copy| copy.holds == Holds::WhatTheBaseHas) {
        announce(branch, first, &held);
        return Ok(Located {
            checkout: first.checkout.clone(),
            _checkout: crate::checkout_reads::pin(&first.checkout)?,
            _search: search,
        });
    }
    for copy in &held {
        if !carries_the_rest(copy, &held)? {
            continue;
        }
        announce(branch, copy, &held);
        return Ok(Located {
            checkout: copy.checkout.clone(),
            _checkout: crate::checkout_reads::pin(&copy.checkout)?,
            _search: search,
        });
    }
    // No copy carries the rest outright. One still may but for copies that hold nothing
    // beyond it except clean merges of base commits — what a continuation that merged
    // the base and then stopped leaves behind, while the work went on in another copy.
    // Those are passed over, never deleted, and kept by commit in the publication
    // checkout first, so passing one over is never the thing that lost it.
    for copy in &held {
        let Some(spent) = carries_the_rest_but_base_merges(
            copy,
            &held,
            &resolution.publication,
            branch,
            base,
            current.as_ref(),
        )?
        else {
            continue;
        };
        for other in spent {
            let kept =
                keep_passed_over(&resolution.publication, &other.checkout, branch, &other.tip)?;
            eprintln!(
                "onevcs: the copy of branch {branch:?} in {other} holds nothing beyond the copy \
                 in {chosen} but clean merges of base commits, so it is passed over rather than \
                 refused; its tip is kept at {kept} in {publication}",
                other = other.describe(),
                chosen = copy.describe(),
                publication = resolution.publication.display(),
            );
        }
        announce(branch, copy, &held);
        return Ok(Located {
            checkout: copy.checkout.clone(),
            _checkout: crate::checkout_reads::pin(&copy.checkout)?,
            _search: search,
        });
    }
    // The fetch the refusal prints has to be between copies at *different* commits:
    // copies at one commit are one copy for this purpose, and fetching between them
    // moves nothing. Such a pair exists wherever this is reached — copies all at one
    // commit each carry the rest and were chosen above — so `second` stands in for a
    // state that cannot get here.
    let differing = held
        .iter()
        .find(|copy| copy.tip != first.tip)
        .unwrap_or(second);
    // Read here rather than beside every copy's tip above: what each commit records is
    // only ever asked for by the refusal, and a landing that goes through would pay for
    // it on every copy of every branch it ever locates.
    let differ = differ(
        first,
        &git::shape_of(&first.checkout, &first.tip)?,
        differing,
        &git::shape_of(&differing.checkout, &differing.tip)?,
    );
    Err(diverged(
        branch,
        &resolution.key,
        next,
        &held,
        first,
        differing,
        &differ,
    ))
}

/// Whether one copy's tip carries every other copy's, which is what makes it the one to
/// publish.
///
/// Asked of that copy's own checkout, and of every copy including itself: equal tips
/// are the same commit, so each of them carries the rest and the first in tier order
/// wins — which is the order this module has always read a branch in.
fn carries_the_rest(copy: &Held, held: &[Held]) -> Result<bool> {
    for other in held {
        if !git::known_to_reach(&copy.checkout, &other.tip, &copy.tip)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The copies `copy` does not carry, where each of them holds nothing beyond it but
/// clean merges of base commits; `None` where any other copy holds more than that.
///
/// A copy the host already has is never one of them: origin's copy is the one a
/// publication pushes onto, and a copy that does not carry it is not the work whatever
/// the other holds. Each passed-over copy is judged in its own checkout, reading the
/// chosen copy's objects through the alternates — two run clones borrow from the
/// publication checkout and never from each other, so neither alone sees both commits.
fn carries_the_rest_but_base_merges<'h>(
    copy: &Held,
    held: &'h [Held],
    publication: &Path,
    branch: &str,
    base: &str,
    current: Option<&crate::host::Sha>,
) -> Result<Option<Vec<&'h Held>>> {
    let hosted = git::tip(publication, &format!("refs/remotes/origin/{branch}"));
    let lent = git::objects_dir(&copy.checkout)?;
    let mut spent = Vec::new();
    for other in held {
        if git::known_to_reach(&copy.checkout, &other.tip, &copy.tip)? {
            continue;
        }
        if let Some(hosted) = &hosted {
            if git::known_to_reach(publication, &other.tip, hosted)? {
                return Ok(None);
            }
        }
        // The base as the freshest view this host keeps of it, and as the passed-over
        // copy's own checkout has it: a clone that fetched after the publication
        // checkout last did merged a base commit only it has seen.
        let asked = git::Asked::borrowing(&other.checkout, Some(&lent));
        let compared = crate::vcs::judged_against(asked, base, current);
        let own = crate::vcs::base_ref(&other.checkout, base);
        if !only_clean_base_merges(asked, &other.tip, &copy.tip, &[&compared, &own])? {
            return Ok(None);
        }
        spent.push(other);
    }
    Ok(Some(spent))
}

/// Whether everything `extra` holds beyond `onto` and the base is clean merges of base
/// commits — which is what makes a copy at `extra` safe to pass over for one at `onto`.
///
/// `bases` are the views of the base to read it by, any of which a base commit may be
/// reached from. Each such commit must be a merge of exactly two parents, one of them a
/// base commit and the other `onto`'s history or another such merge, and must record
/// exactly the tree merging those two parents cleanly writes. A commit of any other
/// shape is independent work, and a merge whose tree differs from the clean merge
/// carries a resolution or an edit of its own: either keeps the copy a divergence. A
/// copy holding nothing beyond the two at all is no merge of anything, and is not one
/// either.
pub(crate) fn only_clean_base_merges<'a>(
    asked: impl Into<git::Asked<'a>>,
    extra: &str,
    onto: &str,
    bases: &[&str],
) -> Result<bool> {
    let asked = asked.into();
    for revision in [extra, onto] {
        if !git::has_commit(asked, &crate::host::Sha(revision.to_owned())) {
            return Ok(false);
        }
    }
    let mut not = vec![onto];
    not.extend_from_slice(bases);
    let commits = git::commits_with_parents(asked, extra, &not)?;
    if commits.is_empty() {
        return Ok(false);
    }
    let local: std::collections::BTreeSet<&str> =
        commits.iter().map(|(commit, _)| commit.as_str()).collect();
    let in_base = |merged: &str| -> Result<bool> {
        for base in bases {
            if git::is_ancestor(asked, merged, base)? {
                return Ok(true);
            }
        }
        Ok(false)
    };
    let merges_base = |merged: &str, side: &str| -> Result<bool> {
        Ok(in_base(merged)? && (local.contains(side) || git::is_ancestor(asked, side, onto)?))
    };
    for (commit, parents) in &commits {
        let [first, second] = parents.as_slice() else {
            return Ok(false);
        };
        if !(merges_base(second, first)? || merges_base(first, second)?) {
            return Ok(false);
        }
        if git::clean_merge_tree(asked, first, second)? != Some(git::tree_of(asked, commit)?) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The ref a passed-over copy's tip is kept under, in the publication checkout.
///
/// Named by the branch and the commit both, so a second copy passed over later is kept
/// beside the first rather than over it.
pub(crate) fn passed_over_ref(branch: &str, tip: &str) -> String {
    format!("refs/onevcs/passed-over/{branch}/{tip}")
}

/// Keep a passed-over copy's tip in the publication checkout, and answer the ref it is
/// kept under.
///
/// The publication checkout because it is the one repository of an identity nothing
/// reclaims: the checkout the copy is in may be a run clone, and a run clone goes.
/// Fetched through a scratch ref and only then named by the commit, so a copy that
/// moved after it was read never leaves the ref naming a commit it does not hold.
pub(crate) fn keep_passed_over(
    publication: &Path,
    from: &Path,
    branch: &str,
    tip: &str,
) -> Result<String> {
    let kept = passed_over_ref(branch, tip);
    if git::tip(publication, &kept).as_deref() == Some(tip) {
        return Ok(kept);
    }
    // llmlint: ignore[changed_behavior_has_e2e] uncovered: the copy's branch moving
    // after `locate` read its tip and before this fetch starts. Nothing git runs between
    // the two invokes a hook, so no journey can move the branch inside that window. Both
    // of its outcomes go through the write below — a tip the moved branch still reaches
    // is named, one it does not is refused — and that refusal is what
    // `a_copy_that_cannot_be_kept_is_not_passed_over` drives.
    if from != publication {
        git::fetch_into_ref(
            publication,
            &from.to_string_lossy(),
            branch,
            PASSED_OVER_SCRATCH,
        )?;
        git::delete_ref(publication, PASSED_OVER_SCRATCH);
    }
    git::update_ref(publication, &kept, tip).map_err(|_| Error::Invalid {
        reason: format!(
            "the copy of branch {branch:?} in {from} at {tip} would be passed over, and could \
             not be kept at {kept} in {publication} first, so it is not passed over. Keep it \
             by hand with `{fetch}`, then try again",
            from = from.display(),
            publication = publication.display(),
            fetch = guidance::command([
                "git",
                "-C",
                &publication.to_string_lossy(),
                "fetch",
                &from.to_string_lossy(),
                &format!("+refs/heads/{branch}:{kept}"),
            ]),
        ),
    })?;
    Ok(kept)
}

/// The scratch ref a passed-over copy is fetched into before it is named by its commit.
const PASSED_OVER_SCRATCH: &str = "refs/onevcs/passing-over";

/// Say which copy of a branch is being published, and which were passed over.
///
/// On stderr and never a condition on the landing: a stale selection and a current one
/// otherwise read identically, and telling them apart means diffing checkouts by hand.
///
/// Silent where every copy is at the chosen commit — nothing was chosen between there,
/// and a line about a choice nobody made is what makes a real one unremarkable. Where the
/// tips differ, every other checkout holding the branch is listed, one at the chosen
/// commit included: it was passed over too.
fn announce(branch: &str, chosen: &Held, held: &[Held]) {
    if held.iter().all(|copy| copy.tip == chosen.tip) {
        return;
    }
    let passed_over: Vec<String> = held
        .iter()
        .filter(|copy| copy.checkout != chosen.checkout)
        .map(Held::describe)
        .collect();
    eprintln!(
        "onevcs: branch {branch:?} is in {count} checkouts of this identity, and the copy in \
         {chosen} is the one being published; passed over: {passed_over}",
        count = held.len(),
        chosen = chosen.describe(),
        passed_over = passed_over.join(", "),
    );
}

/// Why copies of one branch that have diverged are refused, and what resolves it.
///
/// Every checkout holding the branch is named with the commit it holds: the operator's
/// question is which of them is their work. `into` and `from` must be copies at two
/// different commits — the caller's job — because the guidance is a fetch between them,
/// and whichever way they reconcile the two it starts there. `next` is the caller's
/// too: what to do with the branch afterwards is what that verb came here for.
fn diverged(
    branch: &str,
    identity: &str,
    next: &str,
    held: &[Held],
    into: &Held,
    from: &Held,
    differ: &str,
) -> Error {
    Error::Invalid {
        reason: format!(
            "branch {branch:?} is in {count} checkouts of identity {identity:?}, and no copy of it \
             carries the rest, so nothing here can tell which copy is the work and taking one \
             would discard the other: {listed}. {differ}. Reconcile them in one checkout — \
             `{fetch}` brings {from}'s copy into {into} as FETCH_HEAD, `{diff}` then shows what \
             the two differ by, and merging or rebasing onto the one that is there keeps both — \
             or delete the copy that is not the work, and then {next}",
            count = held.len(),
            listed = held
                .iter()
                .map(Held::describe)
                .collect::<Vec<_>>()
                .join(", "),
            fetch = guidance::command([
                "git",
                "-C",
                &into.checkout.to_string_lossy(),
                "fetch",
                &from.checkout.to_string_lossy(),
                branch,
            ]),
            // By the two commits rather than by a ref name: the fetch above leaves the
            // other copy in FETCH_HEAD and nowhere else, and a second fetch into this
            // checkout would move that ref out from under the command.
            diff = guidance::command([
                "git",
                "-C",
                &into.checkout.to_string_lossy(),
                "diff",
                "--stat",
                &into.tip,
                &from.tip,
            ]),
            from = from.checkout.display(),
            into = into.checkout.display(),
        ),
    }
}

/// How two copies of one branch differ, in the facts that say which is which.
///
/// The refusal is terminal for an unattended run, so it has to leave a person able to
/// choose between two trees without diffing checkouts by hand — and the shape of the
/// pair is what says whether there is a choice at all: an amend leaves the same parent
/// and the same subject over a different tree, and reads as two unrelated resolutions
/// until somebody compares the commits.
///
/// Each commit is read out of the checkout that holds it, so this asks nothing of a
/// repository that cannot see the other's objects — a run clone and the checkout it
/// borrows from can, two unrelated checkouts cannot, and what an operator is told must
/// not depend on which pair it got.
fn differ(into: &Held, into_shape: &git::Shape, from: &Held, from_shape: &git::Shape) -> String {
    let amended = into_shape.parents == from_shape.parents
        && into_shape.subject == from_shape.subject
        && into_shape.tree != from_shape.tree;
    let how = match amended {
        true => {
            "the way an amend does — the same parent and the same subject over a different \
                 tree, so one of them was re-committed after the other was taken"
        }
        false => "as two separate commits do",
    };
    format!(
        "They differ {how}: {into}, and {from}",
        into = facts_of(into, into_shape),
        from = facts_of(from, from_shape),
    )
}

/// One copy's commit, as the facts the comparison is made of.
fn facts_of(copy: &Held, shape: &git::Shape) -> String {
    format!(
        "the copy in {path} stands at {tip}, on parent(s) {parents:?}, with the subject \
         {subject:?}, the tree {tree}, and the commit date {committed}",
        path = copy.checkout.display(),
        tip = copy.tip,
        parents = shape.parents,
        subject = shape.subject,
        tree = shape.tree,
        committed = shape.committed,
    )
}

fn nowhere(identity: &str, branch: &str, searched: &[PathBuf]) -> Error {
    Error::Invalid {
        reason: format!(
            "branch {branch:?} is in none of the checkouts of identity {identity:?}: {}. `onevcs \
             recoverable` lists every preserved branch and the checkout it is in",
            searched
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}
