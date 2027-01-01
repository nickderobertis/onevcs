//! The remote-host side of the seam.
//!
//! Host-neutral vocabulary: the review unit is a [`ChangeRequest`]. GitHub maps it
//! to a pull request; a later host maps it to whatever it calls the same thing.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use url::Url;

use crate::boundary::Visibility;
use crate::error::{invalid, Error, Result};
use crate::event::ArtifactId;
use crate::host_query::RepositorySlug;
use crate::ops::RequiredChecksAnswer;
use crate::publish::DraftReason;
use crate::review::{CommentId, PostedReply, ReadCost, ReadMarker, ReviewRead};
use crate::rules::MergePolicy;
use crate::standings::{ChangeStandings, FollowedChecks, ReviewStandings};
use crate::{gh, git, review, standings, stream};

/// How `gh api` reports a branch that has no classic protection at all — GitHub's
/// own message, which is an answer (the source names nothing) and not a refusal.
const NOT_PROTECTED: &str = "Branch not protected";

/// Which of the host's check sources a call may consult.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Consult {
    /// The rollup, and Actions when the credential is not allowed to read it.
    Either,
    /// The complete status-check rollup only.
    StatusChecks,
    /// Actions jobs together with the branch rules that say which ones block.
    Actions,
}

/// What [`gh::CHECK_SOURCE_ENV`] narrows a call to, or [`Consult::Either`].
///
/// The knob exists because the fallback is not free: a credential that will never
/// be allowed to read check runs is refused *every* time the rollup is asked,
/// which for a publication polling a change request is one failed call every few
/// seconds. An operator who knows their token is a fine-grained one says so once.
/// The value is checked here rather than acted on loosely — a misspelling that
/// silently meant "auto" would look like the fallback working.
fn consult() -> Result<Consult> {
    let Some(raw) = std::env::var_os(gh::CHECK_SOURCE_ENV) else {
        return Ok(Consult::Either);
    };
    match raw.to_string_lossy().trim().to_ascii_lowercase().as_str() {
        "" | "auto" => Ok(Consult::Either),
        "status-checks" => Ok(Consult::StatusChecks),
        "actions" => Ok(Consult::Actions),
        other => Err(invalid(format!(
            "{} names {other:?}, which is not a check source this build can read: it must be \
             \"auto\", \"status-checks\", or \"actions\"",
            gh::CHECK_SOURCE_ENV
        ))),
    }
}

/// Read the operator's check-source knob and answer whether it names a source.
///
/// Exposed so a publication can refuse a misspelling of it **before** it pushes: the
/// knob is input, and input is rejected at its boundary.
pub(crate) fn check_source_names_a_source() -> Result<()> {
    consult().map(|_| ())
}

/// How many entries an Actions listing is asked for at once, which is the most
/// GitHub will return in one page.
const PAGE: u32 = 100;

/// How GitHub declines something the credential is not allowed to reach, in both
/// the shapes it declines it in: a GraphQL error naming the node it would not
/// produce, and a REST 403. The wording is GitHub's, and it is the whole of the
/// test because it is the whole of what distinguishes the two cases below.
const CHECK_RUN_REFUSAL: &str = "Resource not accessible by personal access token";

/// Whether a refusal is one this credential will *always* get.
///
/// The one distinction the fallback turns on. A credential that may not read check
/// runs will never read them, so asking a narrower source instead is the only way
/// to answer at all — but a rollup that came back garbled, or a host that would not
/// say which of its checks block, is a *complete* answer having gone wrong, and
/// quietly answering from GitHub Actions alone would drop whatever a third-party
/// integration posted. A required check nobody looked at is how a merge that was
/// never gated ends up looking like one that was.
fn check_rollup_refused_for_pat(error: &Error) -> bool {
    let Error::Invalid { reason } = error else {
        return false;
    };
    gh::Unanswered::of(error).is_none()
        && reason.contains(CHECK_RUN_REFUSAL)
        && (reason.contains("/check-runs") || reason.contains("/status?"))
}

/// Everything `onevcs` asks of a repository's remote host.
pub trait RemoteHost {
    /// Read one keyed comment owned by the authenticated author. Unsupported by default.
    fn read_standing_comment(
        &self,
        _change: &ChangeId,
        _key: &str,
    ) -> Result<Option<crate::StandingComment>> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::read_standing_comment",
        })
    }

    /// Upsert an owned keyed comment, refusing a stale expected head before writing.
    /// Creators must be serialized per destination/key: host creation is not transactional.
    fn upsert_standing_comment(
        &self,
        _change: &ChangeId,
        _key: &str,
        _body: &str,
        _expected_head: Option<&str>,
    ) -> Result<crate::StandingCommentOutcome> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::upsert_standing_comment",
        })
    }

    /// Who the host believes is calling.
    fn authenticated_user(&self) -> Result<String>;

    /// Open a change request.
    fn open_change(&self, req: ChangeSpec) -> Result<ChangeRequest>;

    /// Every open change request from `head` into `base`.
    fn find_changes(&self, head: &str, base: &str) -> Result<Vec<ChangeRequest>>;

    /// Every open change request from `head` in this repository, **whatever its base**,
    /// each carrying the base the host reports it into.
    ///
    /// The read a publication resolves a head's change request by: one head has at most
    /// one open change request, so a change somebody moved onto another base is still
    /// that head's change, and a lookup that also matched the base would find nothing and
    /// open a second one. More than one answer is a host holding duplicates, which a
    /// caller refuses rather than choosing between.
    ///
    /// Defaulted, so an implementation written against the earlier surface still
    /// compiles, and defaulted to the refusal this crate reserves for a seam with no
    /// body: a caller answered it asks [`find_changes`](RemoteHost::find_changes) for the
    /// resolved base instead, which is what every publication asked before this.
    fn find_open_changes_from(&self, _head: &str) -> Result<Vec<ChangeRequest>> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::find_open_changes_from",
        })
    }

    /// Every **merged** change request from exactly `head` into exactly `base`, the
    /// host's whole answer however many pages it takes to give it.
    ///
    /// The read for a branch whose delivery left nothing else to resolve it by: merged,
    /// its branch deleted, and no record of the change request's URL anywhere. Each
    /// answer's [`head_sha`](ChangeRequest::head_sha) is the head the host reports it
    /// merged from; [`merged_head`](RemoteHost::merged_head) and
    /// [`merged_at`](RemoteHost::merged_at) verify one. An empty answer means the host
    /// answered completely and holds no such merge. It is never the answer to a read
    /// that failed or a host that cannot say: those refuse, and a caller reads the
    /// refusal as a question nobody answered — never as "not merged".
    ///
    /// [`find_changes`](RemoteHost::find_changes) stays open-only; this is the separate
    /// question, asked only where a caller has nothing else to resolve a delivery by.
    ///
    /// Defaulted, so an implementation written against the earlier surface still
    /// compiles, and defaulted to the refusal this crate reserves for a seam with no
    /// body.
    fn find_merged_changes(&self, _head: &str, _base: &str) -> Result<Vec<ChangeRequest>> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::find_merged_changes",
        })
    }

    /// The checks the host is reporting on a change request, and which of its
    /// sources that answer was read from.
    fn change_checks(&self, cr: &ChangeRequest) -> Result<ChangeChecks>;

    /// Store one check's log as an artifact and return its id.
    fn check_log(&self, cr: &ChangeRequest, check: &Check) -> Result<ArtifactId>;

    /// Merge a change request under a policy.
    ///
    /// The merge is of [`head_sha`](ChangeRequest::head_sha) and of no other head: an
    /// implementation whose host can make the merge conditional on the head asks it
    /// to, so a branch moved on the host after it was read is refused rather than
    /// merged with commits its caller never saw.
    fn merge(&self, cr: &ChangeRequest, policy: MergePolicy) -> Result<MergeOutcome>;

    /// The commit a change request reached its base at, or `None` while the host
    /// has not merged it.
    ///
    /// What a publication under `change-auto` watches. The host performs that merge
    /// on its own clock — `merge` arms it and answers
    /// [`MergeOutcome::Queued`] — so the only way to learn that it happened, and at
    /// which commit, is to ask again. `None` is "not yet" and never "somewhere
    /// else": an implementation that cannot say must refuse rather than answer it.
    ///
    /// Defaulted so that an implementation written against the earlier surface
    /// still compiles, and defaulted to the refusal this crate reserves for a seam
    /// with no body rather than to `None` — a host that was never taught to answer
    /// this has not said a change is unmerged, and a publication that read it that
    /// way would watch until its bound and then report checks that were never the
    /// reason.
    fn merged_at(&self, _cr: &ChangeRequest) -> Result<Option<Sha>> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::merged_at",
        })
    }

    /// The commit a change request reached its base at **and the head the host merged
    /// it from**, or `None` while the host has not merged it.
    ///
    /// What a retirement asks before it may call a branch merged: a merge proves the
    /// *branch's* work landed only where the head that merged carries that work, and a
    /// change request whose number happens to match, or whose branch moved on after it
    /// merged, says nothing about what the branch holds now. Both halves come from one
    /// read of the host, so the head is the one the merge was of.
    ///
    /// Defaulted for the reason [`merged_at`](RemoteHost::merged_at) is — the seam
    /// stays additive — and to the same refusal: a host never taught to say which head
    /// merged has not said that this branch's did, and a retirement reads the refusal
    /// as a question nobody answered, which keeps the branch.
    fn merged_head(&self, _cr: &ChangeRequest) -> Result<Option<MergedChange>> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::merged_head",
        })
    }

    /// When the host says a merged change request reached its base, as the host
    /// spelled it, or `None` while it has not merged it.
    ///
    /// What the record of a landing carries as `landed_at`, and the one way to learn
    /// it for a merge the host performed on its own clock — above all one this crate
    /// reconciles on a later read, whose landing time is the host's and never the
    /// moment somebody asked.
    ///
    /// Defaulted for the reason [`merged_at`](RemoteHost::merged_at) is — the seam
    /// stays additive — and to the same refusal. A caller reads that refusal as a host
    /// that cannot say, and records the landing's time as unknown.
    fn merge_time(&self, _cr: &ChangeRequest) -> Result<Option<String>> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::merge_time",
        })
    }

    /// Whether a change request can still merge into its base, as the host has
    /// computed it.
    ///
    /// What a publication under `change-auto` reads beside
    /// [`merged_at`](RemoteHost::merged_at) while it waits for the merge it armed: a
    /// base that moved under the change so that it conflicts is a merge the host can
    /// never perform, and [`Mergeability::Conflicting`] ends that wait at once as a
    /// sync conflict rather than at the bound. [`Mergeability::Unknown`] is "not
    /// computed yet" and is never read as a conflict.
    ///
    /// Defaulted for the reason [`merged_at`](RemoteHost::merged_at) is — the seam
    /// stays additive — and to the same refusal. A publication reads that refusal as a
    /// host that said nothing, which is no conflict, so a host written before this
    /// method watches exactly as it did.
    fn mergeability(&self, _cr: &ChangeRequest) -> Result<Mergeability> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::mergeability",
        })
    }

    /// Take a change request out of its draft state, so the host will let it land.
    ///
    /// What lifts a draft: a publication whose required checks came back green on it
    /// (or whose grace window elapsed with none run), `onevcs change ready`, and a
    /// publication adopting a draft with the lifecycle off. It is always asked
    /// **before** the host is asked to merge or arm a merge, because a host does
    /// neither to a draft.
    ///
    /// Defaulted for the reason [`merged_at`](RemoteHost::merged_at) is — the seam
    /// stays additive — and to the same refusal: a host that was never taught to
    /// lift a draft has not lifted one, and answering `Ok(())` would report a change
    /// as ready for review while the host goes on holding it.
    fn ready_for_review(&self, _cr: &ChangeRequest) -> Result<()> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::ready_for_review",
        })
    }

    /// Whether the host is holding this change request as a draft.
    ///
    /// Asked on both sides of a draft's life: after one is opened, because a host
    /// that ignored the request would otherwise leave a landable change reported as
    /// held back; and before one is lifted, so a change nobody drafted is asked for
    /// nothing and a second lift changes nothing.
    ///
    /// Defaulted to the refusal, never to `false`: "this host was never taught to
    /// answer" and "this change is not a draft" are different facts, and only the
    /// second is a reason to go on and merge — which is what the `Result` around the
    /// answer carries, rather than a third value inside it.
    ///
    /// The answer is a `bool` because the approved amendment in `docs/contract.md`
    /// declares this seam verbatim as `-> Result<bool>`: a named domain type here would
    /// be a public item the contract does not name, which this repository reports rather
    /// than takes. Nothing is lost to the shape — the *third* state a caller must not
    /// confuse with "not a draft" is "this host would not say", and that is the `Err`
    /// arm rather than a value inside the `Ok`. Both call sites read it as one of three,
    /// and they are `hold_as_draft` and `lift_any_draft` in `publish.rs`.
    // llmlint: ignore[invalid_states_unrepresentable] the doc above: the contract fixes this seam.
    fn is_draft(&self, _cr: &ChangeRequest) -> Result<bool> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::is_draft",
        })
    }

    /// The checks the repository requires before anything merges into `base`, asked
    /// of the branch itself rather than of a change request targeting it.
    ///
    /// What `onevcs repos --audit-gates` names per identity. Which checks a
    /// repository requires is a setting on that repository, and a consumer that
    /// sequences its own work behind another repository's merge path had to keep a
    /// copy of that list — which drifted the day the repository renamed a check, and
    /// cost a whole gate to discover. The host holds the list; this is how it is
    /// read.
    ///
    /// The answer says which protection source it could not consult, because "this
    /// source found nothing" and "this merge path requires nothing" are opposite
    /// facts and only the second is safe to act on: an answer with a source in
    /// [`RequiredChecks::unconsulted`] is incomplete, and an empty one is *unknown*
    /// rather than none. A host that could read no source at all must refuse rather
    /// than answer, for the reason [`change_checks`](RemoteHost::change_checks) may
    /// not answer with an empty source list.
    ///
    /// Defaulted for the reason [`merged_at`](RemoteHost::merged_at) is — the seam
    /// stays additive — and to the same refusal, which the audit reports as the list
    /// being unreadable rather than as no check being required.
    fn required_checks_on(&self, _base: &str) -> Result<RequiredChecks> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::required_checks_on",
        })
    }

    /// Whether the host requires a branch to be up to date with `base` before it
    /// merges a change request into it — GitHub branch protection's `strict`.
    ///
    /// What a branch whose identity merges its base `on-conflict` asks before leaving
    /// a moved base out of it: a host that requires an up-to-date branch would refuse
    /// to merge one that is not, so the base is merged in after all. Read from the
    /// same protection sources [`required_checks_on`](RemoteHost::required_checks_on)
    /// reads; `true` where any of them requires it, `false` only where every source
    /// was read and none does.
    ///
    /// Defaulted to the refusal for the reason every other added method is. A caller
    /// reads any refusal as "could not be read" and merges the base, which is what
    /// every build before this method did.
    fn requires_up_to_date(&self, _base: &str) -> Result<bool> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::requires_up_to_date",
        })
    }

    /// Whether the repository lets a change request be armed to merge itself once its
    /// required checks pass — GitHub's `allow_auto_merge`.
    ///
    /// What a `change-auto` or `change-direct` publication asks, **before it changes
    /// anything**, when its wait for the checks elapses with none of them red: a host
    /// that allows it has the draft lifted and its merge armed, so the change lands on
    /// the host's clock once the checks pass; one that does not is left as it was.
    ///
    /// Defaulted to the refusal for the reason every other added method is. A caller
    /// reads any refusal as "not allowed" and changes nothing.
    fn allows_auto_merge(&self) -> Result<bool> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::allows_auto_merge",
        })
    }

    /// Replace a change request's description: its body, and its title when one is
    /// given.
    ///
    /// The one write to a change request's prose after it exists. It writes exactly
    /// the caller's bytes — nothing is composed around the body and nothing of a
    /// draft's reason is rendered into it — because a body is what a reviewer reads
    /// and what a drafting caller may rewrite, and `onevcs change describe` is where
    /// a session's own evidence reaches it.
    ///
    /// Defaulted for the reason [`merged_at`](RemoteHost::merged_at) is — the seam
    /// stays additive — and to the same refusal: a host that was never taught to
    /// describe a change has not described one.
    fn describe_change(
        &self,
        _cr: &ChangeRequest,
        _title: Option<&str>,
        _body: &str,
    ) -> Result<()> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::describe_change",
        })
    }

    /// Whether the repository is public, as the host says.
    ///
    /// Asked at every write that could reach a public destination, because which
    /// terms a write is checked against depends on it, and recorded in the registry.
    /// An organisation-internal repository is [`Visibility::Private`]: it is not
    /// readable by everybody.
    ///
    /// Defaulted for the reason [`merged_at`](RemoteHost::merged_at) is — the seam
    /// stays additive — and to the same refusal, which is recorded as
    /// [`Visibility::Unknown`] and treated as private.
    fn visibility(&self) -> Result<Visibility> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::visibility",
        })
    }

    /// What a change request's description is now: its title and its body, as the
    /// host holds them.
    ///
    /// The read beside [`describe_change`](RemoteHost::describe_change), and what
    /// `onevcs change show` answers with: a caller that wrote a description needs to
    /// see what it wrote, and a caller finishing one off needs to see what it starts
    /// from.
    ///
    /// Defaulted to the refusal for the reason every other added method is.
    fn change_description(&self, _cr: &ChangeRequest) -> Result<Description> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::change_description",
        })
    }

    /// A change request's review feedback: every review-thread comment, review
    /// summary and conversation comment created or edited after `since` (all of them
    /// when `since` is `None`), and every comment whose thread was resolved,
    /// unresolved or outdated since it, with the marker to pass next time.
    ///
    /// What [`review_comments`](crate::review_comments) asks. `ours` and
    /// `reply_marker` are set from the reply marker in a comment's body and from
    /// nothing else, and the marker is the implementation's own to spell.
    ///
    /// Defaulted to the refusal for the reason every other added method is.
    fn review_comments(
        &self,
        _change: &ChangeId,
        _since: Option<&ReadMarker>,
    ) -> Result<ReviewRead> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::review_comments",
        })
    }

    /// Post `body` as a reply to `comment`: in its thread where it is in one, and
    /// otherwise as a new conversation comment whose first line links it. Never
    /// resolves a thread.
    ///
    /// `body` is the whole of what is posted, the reply marker already its last line,
    /// and `key` is the idempotency key that marker carries, handed over for an
    /// implementation that keeps a record of its own. Finding a reply already
    /// carrying `key` is [`reply_to_comment`](crate::reply_to_comment)'s, under its
    /// lock, so this posts.
    ///
    /// Defaulted to the refusal for the reason every other added method is.
    fn reply_to_comment(
        &self,
        _change: &ChangeId,
        _comment: &CommentId,
        _body: &str,
        _key: &str,
    ) -> Result<PostedReply> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::reply_to_comment",
        })
    }

    /// Where each of `changes` stands — its state and the branch it merged into, its
    /// base, head, description, draft flag and its required checks' verdict — one per
    /// change request asked about, in the order asked, with what the read cost.
    ///
    /// `landing` on a merge is true exactly when it merged into `root`; `base_deleted`
    /// on a closed one is whether the origin still has its base. The verdict is the one
    /// a publication's watch would reach from the same rollup, against what the host
    /// declares a merge into each base requires. What [`change_standings`] asks, and
    /// what [`retarget_change`] and [`reopen_change`] read before and after they write.
    ///
    /// [`change_standings`]: crate::change_standings
    /// [`retarget_change`]: crate::retarget_change
    /// [`reopen_change`]: crate::reopen_change
    ///
    /// Defaulted to the refusal for the reason every other added method is.
    fn change_standings(&self, _root: &str, _changes: &[ChangeId]) -> Result<ChangeStandings> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::change_standings",
        })
    }

    /// [`change_standings`](RemoteHost::change_standings) carrying each change
    /// request's review feedback since the marker beside it, in one read: one
    /// [`ReviewRead`] per change request, in the order asked, each the one
    /// [`review_comments`](RemoteHost::review_comments) would answer from the same
    /// marker.
    ///
    /// Defaulted to the refusal for the reason every other added method is.
    fn review_standings(
        &self,
        _root: &str,
        _changes: &[(ChangeId, Option<ReadMarker>)],
    ) -> Result<ReviewStandings> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::review_standings",
        })
    }

    /// Move a change request onto `base`, writing `body` as its description in the
    /// same request where one is given, and answer what the write cost. Never changes
    /// whether it is a draft.
    ///
    /// Defaulted to the refusal for the reason every other added method is.
    fn retarget_change(
        &self,
        _change: &ChangeId,
        _base: &str,
        _body: Option<&str>,
    ) -> Result<ReadCost> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::retarget_change",
        })
    }

    /// Reopen a closed change request, as the draft it was where it was one, and answer
    /// what the write cost. Its base branch is already back on the origin.
    ///
    /// Defaulted to the refusal for the reason every other added method is.
    fn reopen_change(&self, _change: &ChangeId) -> Result<ReadCost> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::reopen_change",
        })
    }

    /// Post `comment` as one conversation comment on an open change request, then
    /// close it without merging, and answer what the two writes cost. Its head branch
    /// is the caller's to delete.
    ///
    /// What [`close_change`](crate::close_change) asks. Defaulted to the refusal for
    /// the reason every other added method is.
    fn close_change(&self, _change: &ChangeId, _comment: &str) -> Result<ReadCost> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::close_change",
        })
    }

    /// Whether work the host runs on the change request's head commit is still in
    /// progress: a workflow run, or a check suite that has at least one check run,
    /// not yet completed. Asked by a draft's watch only when its reported checks
    /// show nothing incomplete at an early-lift decision or at the after-lift
    /// "did not re-run" ending. Defaulted to the refusal, as `mergeability`
    /// is, and a refusal is read as no answer, never as "idle".
    ///
    /// The watch asks it about the change request at the commit it pushed, so
    /// `cr.head_sha` is that commit; an answer whose [`HeadActivity::head`] names
    /// another commit is read as no answer too.
    fn head_activity(&self, _cr: &ChangeRequest) -> Result<HeadActivity> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::head_activity",
        })
    }

    /// Whether the workflow `check` came from runs again when a draft is marked ready for
    /// review, as that workflow's file stands at the change request's head, `cr.head_sha`.
    ///
    /// What a draft's watch asks about a **skipped required** check. The host counts such a
    /// check as satisfied, and so does the watch — except where lifting the draft starts a
    /// new run of the workflow behind it, whose verdict replaces the skip and is waited for.
    /// It says nothing of why the check was skipped. An `Err` is "cannot say", which a
    /// caller waits on and never reads as `false`.
    ///
    /// Asked at every poll that needs it, so an implementation that spends a request on it
    /// answers a repeat itself: a file at a commit never changes. Defaulted to the refusal
    /// for the reason every other added method is.
    fn reruns_on_ready(&self, _cr: &ChangeRequest, _check: &Check) -> Result<bool> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::reruns_on_ready",
        })
    }

    /// Whether `one` and `other`, two runs of one check name, came from the same workflow.
    ///
    /// What a watch asks of a run beside a skip that awaits one: only a run of the skip's
    /// own workflow replaces it. `None` is a host with no way to say, since no workflow of
    /// its is behind one of them: an app or a commit status reported it. An `Err` other than
    /// the default's is a read that failed, which says nothing. Asked at every poll that
    /// needs it, and defaulted, as [`reruns_on_ready`](RemoteHost::reruns_on_ready) is.
    fn same_workflow(
        &self,
        _cr: &ChangeRequest,
        _one: &Check,
        _other: &Check,
    ) -> Result<Option<bool>> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::same_workflow",
        })
    }

    /// Every check the host reports on each change request's named head commit, one
    /// [`FollowedChange`](crate::FollowedChange) per change request asked about, in the
    /// order asked, with what the read cost.
    ///
    /// Each check's `required` is what the host declares a merge into that change
    /// request's base requires, falling back to the host's own per-check marking where
    /// the declaration cannot be read — the rule a publication's watch reads a check's
    /// requiredness by. A change request whose head on the host is no longer the one
    /// named is answered `superseded` with no checks. `recorded` is left `0`: what
    /// [`follow_checks`](crate::follow_checks) appends is its own to count. Read in the
    /// batches [`change_standings`](RemoteHost::change_standings) reads in, fetching no
    /// check log.
    ///
    /// Defaulted to the refusal for the reason every other added method is.
    fn follow_checks(&self, _changes: &[(ChangeId, Sha)]) -> Result<FollowedChecks> {
        Err(Error::NotImplemented {
            operation: "RemoteHost::follow_checks",
        })
    }
}

/// What a host says is still running on one commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadActivity {
    /// The commit the host answered about, read off the host's own records.
    pub head: Sha,
    /// The host's name for each piece of work still in progress on it (a workflow
    /// run's name, an app's check suite); empty when nothing is.
    // llmlint: ignore[invalid_states_unrepresentable] the contract fixes this field as
    // the host's own names, carried for a reader and decided on only by emptiness.
    pub in_progress: Vec<String>,
    /// Whether every source of such work was consulted. `false` means only GitHub
    /// Actions' workflow runs were (a credential that cannot read check suites), so an
    /// external app's work is invisible to this answer.
    // llmlint: ignore[invalid_states_unrepresentable] the approved contract fixes this
    // field as `complete: bool` for the three consumers that restate it; it has exactly
    // two states, both meaningful, and no third a named type could exclude.
    pub complete: bool,
}

/// Whether a change request can merge into its base, as
/// [`RemoteHost::mergeability`] answers it.
///
/// `#[non_exhaustive]` so that a later state a host reports — a change that merges
/// cleanly and is blocked for another reason, say — is not a breaking change. A caller
/// matching on it reads anything it does not name as "not a conflict".
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Mergeability {
    /// The host computed it, and the change merges into its base as it stands.
    Mergeable,
    /// The host confirms the change conflicts with its base, so it cannot merge until
    /// the branch is reconciled with it.
    Conflicting {
        /// What the host reported, in its own words — on GitHub `mergeable` and
        /// `mergeStateStatus` — which is what a refusal about it quotes.
        reported: String,
    },
    /// The host has not computed it yet, which is never a conflict.
    Unknown,
}

/// A change request the host reports merged, as
/// [`RemoteHost::merged_head`] answers it: the commit it reached its base at, and the
/// head commit the host merged it from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergedChange {
    /// The commit the base reached — the squash or merge commit the host made.
    pub commit: Sha,
    /// The head the host reports the change request carried when it merged.
    pub head: Sha,
}

/// A change request's description as the host holds it.
///
/// What [`RemoteHost::change_description`] answers, and the other half of
/// [`ChangeDescription`](crate::ChangeDescription): a caller writes a body and
/// optionally a title, and reads back both. Both are plain strings, because both are
/// prose a host places no shape on — a title *this crate lands* is a
/// [`Subject`](crate::Subject), but a title a host already holds was composed by
/// whoever opened the change request, and is reported as it is rather than refused.
// llmlint: ignore[invalid_states_unrepresentable] the doc above: what a host answers,
// reported rather than judged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Description {
    /// The title, which under squash-merge becomes the commit subject.
    pub title: String,
    /// The body, verbatim. Empty where the change request carries none.
    pub body: String,
}

/// One of the ways a host protects a branch, each of which may name required checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProtectionSource {
    /// The repository's rulesets, which every credential that can read the
    /// repository can read.
    Rulesets,
    /// Classic branch protection, which only a credential with administration
    /// rights can read — so it is the source an audit is most often refused.
    BranchProtection,
}

impl ProtectionSource {
    /// Every source, in the order a report names them.
    pub fn every() -> impl Iterator<Item = ProtectionSource> {
        [
            ProtectionSource::Rulesets,
            ProtectionSource::BranchProtection,
        ]
        .into_iter()
    }

    /// How a report names it.
    pub fn describe(self) -> &'static str {
        match self {
            ProtectionSource::Rulesets => "the repository's rulesets",
            ProtectionSource::BranchProtection => "classic branch protection",
        }
    }
}

/// What a host requires before a merge into a branch, and how much of the host
/// that answer covers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequiredChecks {
    /// The names, from every source that answered.
    pub checks: BTreeSet<String>,
    /// Each protection source the host holds that could not be read, with the
    /// host's reason. Empty means every source answered and `checks` is the whole
    /// list; otherwise `checks` is what the sources that did answer require, and an
    /// empty `checks` is not "nothing is required".
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub unconsulted: BTreeMap<ProtectionSource, String>,
}

impl RequiredChecks {
    /// Whether every protection source answered, so `checks` is the whole list.
    pub fn complete(&self) -> bool {
        self.unconsulted.is_empty()
    }
}

/// Where a [`RemoteHost`] for one repository comes from.
///
/// A host is addressed at a repository rather than at an installation — every
/// call `gh` makes carries a slug — so the seam a caller supplies is the factory
/// rather than one host object. This is what makes the interface reachable: a
/// publication asks the factory it was handed for the repository it is publishing
/// to, and never names an implementation.
pub trait Hosting {
    /// The host that answers for the repository named `owner/name`.
    // llmlint: ignore[invalid_states_unrepresentable] a validated slug newtype would be a
    // public item beyond the one this seam is specified as, and it would have exactly one
    // constructor — the check below. That check is where the value is decided: `GitHub::new`
    // refuses anything that does not name one repository as `owner/name`, before the slug is
    // interpolated into a single `gh --repo`. A caller cannot reach a host any other way.
    fn for_repo(&self, slug: &str) -> Result<Box<dyn RemoteHost>>;

    /// What the host says about several repositories, asked as **one question**: whether
    /// each of `visibility_of` is public, and what a merge into the default branch of each
    /// of `required_checks_of` requires. Each answer is in the order asked, one per repository.
    ///
    /// An `Err` is a question that got no answer at all; what the host would not say about
    /// one repository is that repository's own `Err` or
    /// [`Unreadable`](RequiredChecksAnswer::Unreadable). [`crate::inspect_repositories`] is
    /// what asks it, and decides what of an answer is kept.
    ///
    /// Defaulted to the refusal, so the seam stays additive: a caller asks such a host about
    /// each repository in turn, and says so on stderr. An implementation that wraps another
    /// must forward this, or its callers lose the single question.
    fn ask_together(
        &self,
        _visibility_of: &[RepositorySlug],
        _required_checks_of: &[RepositorySlug],
    ) -> Result<(Vec<Result<Visibility>>, Vec<RequiredChecksAnswer>)> {
        Err(Error::NotImplemented {
            operation: "Hosting::ask_together",
        })
    }
}

/// The factory that produces [`GitHub`] hosts, which is what a real run uses.
///
/// Private: the way to hold one is [`crate::Providers::real`], because a caller
/// mixing a real GitHub into a run whose repository side is not git is asking for
/// a combination neither half was written for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct GitHubHosting;

impl Hosting for GitHubHosting {
    fn for_repo(&self, slug: &str) -> Result<Box<dyn RemoteHost>> {
        Ok(Box::new(GitHub::new(slug)?))
    }

    fn ask_together(
        &self,
        visibility_of: &[RepositorySlug],
        required_checks_of: &[RepositorySlug],
    ) -> Result<(Vec<Result<Visibility>>, Vec<RequiredChecksAnswer>)> {
        crate::boundary::github::ask(visibility_of, required_checks_of)
    }
}

/// What to open a change request for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeSpec {
    /// The branch carrying the change.
    // llmlint: ignore[invalid_states_unrepresentable] a validated branch-ref newtype is
    // exactly what the publication path carries internally, and it cannot surface here:
    // the contract fixes the matching `ChangeRequest.base` as `String` and names no ref
    // type, so spelling one on this side of the same trait would add a public item the
    // contract does not name and disagree with the type it does. Both names are handed to
    // git before they reach a host, which is where the parser that decides them lives.
    pub head: String,
    /// The branch it targets, which for a stacked change is the branch below it.
    pub base: String,
    /// The title, which under squash-merge becomes the commit subject.
    pub title: String,
    /// The body. Absent means the host's default from the repository template.
    pub body: Option<String>,
    /// Open it as a **draft**, and why it is not ready. Absent opens an ordinary
    /// change request, which is every publication that came before this field.
    ///
    /// The host is handed the whole reason and asked for one thing with it: open the
    /// change as a draft. Nothing here renders the reason into the change request —
    /// see [`DraftReason`] for the ruling that keeps it out of the body — so a host
    /// implementation that reads past this field's presence is reading further than
    /// the contract asks it to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<DraftReason>,
    /// Open it as a draft **while its required checks run**, with no
    /// [`DraftReason`]: what a lifecycle publication asks for when its caller asked
    /// for no draft. A host lifts or keeps it once the checks settle, by the rules
    /// the publication states; nothing here is a reason a caller gave.
    ///
    /// Beside `draft` rather than a third kind of it, because [`DraftReason`] is what
    /// a *caller* asks for and this is what the lifecycle asks for when the caller
    /// asked for none. Defaulted and omitted when false, so a spec written before it
    /// reads and writes as it did. Where both are set the reason is what the host
    /// records: either way the change opens as a draft.
    // llmlint: ignore[invalid_states_unrepresentable] one sum type over both would
    // change `draft`, which the approved contract declares verbatim as
    // `Option<DraftReason>`, and the manager's ruling for this amendment forbids widening
    // `DraftReason` itself. So the lifecycle's draft is an additive, defaulted field beside
    // it, and the one combination both allow is given a meaning above rather than refused.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub draft_awaiting_checks: bool,
}

/// An open change request on the host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeRequest {
    /// The host's identifier for it.
    pub id: ChangeId,
    /// Where a human reads it.
    pub url: Url,
    /// The commit its checks are reported against.
    pub head_sha: Sha,
    /// The branch it targets.
    // llmlint: ignore[invalid_states_unrepresentable] the contract declares this field
    // verbatim as `pub base: String` and names no ref type to narrow it to; changing it
    // is changing the interface, which is reported rather than done. Every one this crate
    // constructs is read out of a host response naming a branch the host already has.
    pub base: String,
}

/// A host's identifier for a change request.
// llmlint: ignore[invalid_states_unrepresentable] the contract declares this as
// `id: ChangeId` and fixes nothing about its content — GitHub numbers its pull
// requests, and another host may not. Every one this crate constructs is read out of
// a host response that is required to carry it: `find_changes` rejects an entry with
// no number, and `open_change` rejects output that printed no URL to take one from.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ChangeId(pub String);

/// A commit hash.
// llmlint: ignore[invalid_states_unrepresentable] the contract declares this field as
// `head_sha: Sha` and fixes nothing about its content, and a hash's shape is the host's
// to state — a SHA-1 hex string today, something else on a repository that has moved.
// Every one this crate constructs is validated where it enters: `head_sha` and
// `merged_sha` below both reject a response that names no commit rather than
// constructing an empty one, so no code path here can produce a blank `Sha`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Sha(pub String);

/// One check the host reports on a change request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    /// The check's name, as branch protection lists it.
    pub name: String,
    /// Where the check is: the host's own status vocabulary, passed through.
    // llmlint: ignore[invalid_states_unrepresentable] the contract fixes this field name
    // and enumerates no value set for it, and the vocabulary differs per host — which is
    // the thing this crate exists to abstract. Inventing an enum here would add a public
    // item the contract does not name. The one word this build reads out of it —
    // `completed` — is read in `settled` below and nowhere else, so a host that spells
    // its states differently is understood by a second implementation of that predicate
    // rather than by a new variant here. Recorded as open question 1 in
    // docs/inferred-surface.md for the planner to settle across the three repositories.
    pub status: String,
    /// How it ended, once it has. Absent while it is still running.
    // llmlint: ignore[invalid_states_unrepresentable] `conclusion` is the other half of the
    // same open question as `status` above, for the same reason: the contract names the
    // field and enumerates no conclusion vocabulary, and each host spells its own. The
    // three this build treats as not blocking a merge are read in `green` below, which is
    // the one place a second host's vocabulary would be taught.
    pub conclusion: Option<String>,
    /// Whether it blocks the merge.
    pub required: bool,
    /// The commit the host attached this check to, or `None` where the host did not
    /// say which one it is about.
    ///
    /// What makes a check's verdict addressable to a commit rather than to a change
    /// request. A change request is a moving target — every push gives it a new head,
    /// and the host attaches the new head's checks seconds to minutes later — so a
    /// caller reading "the checks on this change request" moments after a push reads
    /// the *previous* head's answer and cannot tell. `None` is the host declining to
    /// say and never a commit inferred from the change request: a caller that must
    /// distinguish them has to be able to, and one that cannot is told nothing rather
    /// than told wrongly.
    ///
    /// Defaulted, so a check some earlier build serialized still reads — as one whose
    /// commit that build never recorded, which is what it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<Sha>,
    /// Where this check is on the host, so whoever is handed its refusal can go and
    /// look at it. `None` where the host reported no address for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<Url>,
    /// When the host says this run of the check started, spelled as the host spelled
    /// it, or `None` where it did not say.
    ///
    /// The run's own identity: a check re-run under the same name — the run a
    /// workflow starts when a draft is lifted — is a new run with a new start, even
    /// where it concludes exactly as the one before it did. That is what a
    /// publication tells a run the host attached after an early lift from the
    /// draft's by, so it is compared for equality and never parsed or ordered: two
    /// clocks never meet in it.
    ///
    /// Defaulted and omitted when empty, as `head` and `url` are, so a check an
    /// earlier build serialized still reads and one without a start serializes as
    /// it always did.
    // llmlint: ignore[invalid_states_unrepresentable] the host's own timestamp, carried
    // as an opaque token: this crate only ever asks whether two runs report the same
    // one, so parsing it would add a failure mode and decide nothing. `reported_time`
    // is the one place it enters, and it drops GitHub's zero time for a run that has
    // not started rather than letting every queued run share one identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    /// When the host says this run of the check completed, spelled as the host
    /// spelled it, or `None` where it did not say — which is every run still going.
    ///
    /// Carried for the record of a gate run and nothing else: a `required-checks`
    /// run lists each required check with the times the host reported, so a reader
    /// can tell a long check from a long wait for one. Never compared or ordered
    /// here. Defaulted and omitted when empty, as `started_at` is, so a check an
    /// earlier build serialized still reads.
    // llmlint: ignore[invalid_states_unrepresentable] the host's own timestamp, carried
    // through to the record verbatim for the reason `started_at` is: this crate decides
    // nothing by it, and parsing it would add a failure mode to a field nothing reads.
    // `reported_time` is where it enters, and drops GitHub's zero time as it does there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<String>,
}

/// Which run of a check one reading is about, so that two runs sharing a name — a
/// re-run, or a second trigger of one workflow on one commit — are remembered apart.
///
/// The host's own address for that run is its identity: a GitHub check run's details
/// URL names its job, which no other run shares. It is taken with the name, because an
/// integration may link several differently named checks to one page — two commit
/// statuses sharing a dashboard's URL are still two checks. Only a check the host
/// reports no address for is known by its name alone, which is all such a check offers.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Execution {
    /// The run at this address on the host, and the name it ran under.
    At { url: Url, name: String },
    /// A check the host reported no address for, by its name.
    Named(String),
}

impl Check {
    /// Which run of its check this reading is about — see [`Execution`].
    pub(crate) fn execution(&self) -> Execution {
        match &self.url {
            Some(url) => Execution::At {
                url: url.clone(),
                name: self.name.clone(),
            },
            None => Execution::Named(self.name.clone()),
        }
    }

    /// Whether this check has reached a terminal state.
    pub fn settled(&self) -> bool {
        self.status.eq_ignore_ascii_case("completed")
    }

    /// Which of the five states this check is in — the one classifier every reading
    /// and every rendering of a check follows.
    ///
    /// A skipped check is its own state and never a passed one: a job a workflow
    /// gated on the change not being a draft reports `skipped` without having run,
    /// so reading it as green would call a change verified that nothing verified.
    /// What the publication watch does with a skipped *required* check is its own
    /// rule, stated where the watch is.
    pub fn state(&self) -> CheckState {
        if !self.settled() {
            return CheckState::Pending;
        }
        match self
            .conclusion
            .as_deref()
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("success" | "neutral") => CheckState::Passed,
            Some("skipped") => CheckState::Skipped,
            Some("cancelled" | "stale") => CheckState::NoVerdict,
            _ => CheckState::Failed,
        }
    }

    /// Whether a settled check passed. A skipped one did not: see [`Check::state`].
    pub fn green(&self) -> bool {
        self.state() == CheckState::Passed
    }

    /// Whether a settled check ended in a way that blocks a merge.
    pub fn red(&self) -> bool {
        self.state() == CheckState::Failed
    }
}

/// Which of five states one check is in, as [`Check::state`] classifies it.
///
/// Exported so a consumer holds its own copy of "what reads as green" to this
/// declaration rather than to a list it keeps beside it. Serialized kebab-case, which
/// is how the `change-check` event's `state`, the `checks-settled` event and `onevcs
/// status` spell it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CheckState {
    /// Concluded `success` or `neutral`.
    Passed,
    /// Concluded in a way that blocks a merge: every settled conclusion not named by
    /// another state.
    Failed,
    /// Concluded `skipped`: it did not run, and it is never read as passed.
    Skipped,
    /// Not settled yet.
    Pending,
    /// Concluded `cancelled` or `stale`: the host ended the run with no verdict.
    NoVerdict,
}

/// One place a host's answer about a change request's checks was read from.
///
/// A credential decides which of these can be reached, so which were consulted is
/// part of the answer rather than a property of the build: a fine-grained personal
/// access token cannot read check runs *at all* — GitHub offers no `Checks`
/// permission for one, and the permission it briefly had was withdrawn — so for
/// such a token the rollup is unreadable and Actions is everything it can see.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CheckSource {
    /// The host's own rollup of every check on the change request: workflow jobs,
    /// check runs a third-party integration posted, and commit statuses alike,
    /// each carrying whether it blocks the merge. Complete, and the one source a
    /// fine-grained token cannot read.
    StatusChecks,
    /// GitHub Actions' own view of the head commit: the jobs of the workflow runs
    /// on it and nothing else. A check that ran no workflow — anything a
    /// third-party integration posted as a check run or a commit status — is not
    /// in it and cannot be seen from it.
    Actions,
    /// The repository's rulesets, for which checks block a merge into the base.
    /// Narrower than the rollup's own answer: it reports rulesets and not classic
    /// branch protection, so a repository protected the classic way reports
    /// nothing blocking here — which the publication path fails closed on, waiting
    /// for a required check that never arrives rather than merging without one.
    BranchRules,
}

/// What a host reports about a change request's checks, and where it looked.
///
/// The sources travel with the checks because a caller deciding whether a change
/// may merge has to be able to tell "these are all the checks" from "these are the
/// workflow checks, and anything a third-party integration posted is invisible to
/// this credential". Reporting the second as the first is how a merge gets waved
/// through by a check nobody could see.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeChecks {
    /// The checks themselves.
    pub checks: Vec<Check>,
    /// Every source consulted to produce them. Never empty: a host that could read
    /// none of its sources is a refusal rather than an answer.
    // llmlint: ignore[invalid_states_unrepresentable] the approved contract fixes
    // this as a public BTreeSet; implementations refuse an empty answer.
    pub sources: BTreeSet<CheckSource>,
}

impl ChangeChecks {
    /// Whether this answer covers every check the host reports.
    ///
    /// False means the checks above are GitHub Actions' and only those.
    pub fn complete(&self) -> bool {
        self.sources.contains(&CheckSource::StatusChecks)
    }
}

/// What merging a change request did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MergeOutcome {
    /// It merged, at this commit.
    Merged(Sha),
    /// The host queued it and will merge it once its checks pass.
    Queued,
    /// It was left open for review, which the policy asked for.
    Open,
}

/// The GitHub implementation of [`RemoteHost`], driven through `gh`.
///
/// Every method is one `gh` invocation — or none, where a listing already answered it
/// (see `Listed`) — and the program that answers as `gh` is the seam a journey
/// substitutes: GitHub's decisioning is what a test replaces, never the git underneath
/// it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHub {
    /// The `owner/name` slug every call is addressed to. Private, so the only way
    /// to hold one is to have had it accepted by [`GitHub::new`] — every `gh`
    /// invocation below trusts it as the repository it addresses.
    repo: String,
    /// What a listing already read about each change request beyond what a
    /// [`ChangeRequest`] carries, kept for the one read that asks it next.
    listed: Listed,
    /// What blocks a merge into each base, as one operation read it — see
    /// [`GitHub::required_by`].
    required: OncePerOperation<RequiredChecks>,
    /// What a run ran from and what a file at a commit holds: [`GitHub::fixed`].
    fixed: OncePerOperation<std::result::Result<String, String>>,
    /// The last answer each REST read gave in this operation, with its `ETag` — see
    /// [`GitHub::rest`].
    conditional: Conditional,
}

/// The last answer each REST path gave inside one operation, with the `ETag` GitHub
/// sent it with, so the next read of that path asks whether anything changed rather
/// than for the whole answer again. GitHub answers that question with `304 Not
/// Modified` when nothing has, and a `304` is not counted against the hourly
/// allowance — which is what makes a poll on which nothing changed cost nothing.
///
/// Kept per operation, as [`Listed`] is: an answer never outlives the operation that
/// read it, and only the current operation's answers are held. A `304` stands for
/// exactly the answer it repeats, so reusing it can never change what a read decides.
///
/// That last sentence is also why the operation scoping and the reset on `clone` have no
/// journey of their own: they bound what is held, and decide no answer — a kept answer
/// from another operation, sent back, would still be answered `304` only where it is
/// the host's current answer. Every operation this crate runs asks `Hosting::for_repo`
/// for a fresh `GitHub`, so the only way to carry one instance into a second operation is
/// a consumer's `Hosting` delegating every `RemoteHost` method to a shared instance —
/// a hundred lines of double to show memory freed. What is proved instead, by
/// `tests/e2e/check_executions.rs`, is that the verdict is the same whether the host
/// answers `304`s, full answers, or tags this build declines to send back.
#[derive(Debug, Default)]
struct Conditional(std::sync::Mutex<BTreeMap<String, Kept>>);

/// One REST path's last answer, the `ETag` it came with, and the operation it was
/// read in.
#[derive(Debug)]
struct Kept {
    operation: u64,
    etag: String,
    body: serde_json::Value,
}

impl Conditional {
    /// What `path` last answered in the current operation, and its `ETag`.
    fn kept(&self, path: &str) -> Option<(String, serde_json::Value)> {
        let operation = OPERATION.with(std::cell::Cell::get)?;
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(path)
            .filter(|kept| kept.operation == operation)
            .map(|kept| (kept.etag.clone(), kept.body.clone()))
    }

    /// Keep `body` as what `path` answers under `etag` for the rest of the current
    /// operation, dropping whatever an earlier operation left; outside an operation,
    /// keep nothing.
    fn keep(&self, path: &str, etag: &str, body: &serde_json::Value) {
        let Some(operation) = OPERATION.with(std::cell::Cell::get) else {
            return;
        };
        let mut held = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        held.retain(|_, kept| kept.operation == operation);
        held.insert(
            path.to_owned(),
            Kept {
                operation,
                etag: etag.to_owned(),
                body: body.clone(),
            },
        );
    }
}

impl Clone for Conditional {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl PartialEq for Conditional {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Conditional {}

/// Answers that hold for the whole of one operation, by what was asked: kept for the rest
/// of the operation that read them and for nobody else, as [`Listed`] keeps what a
/// listing said. Not part of which host this is, so a clone starts with nothing.
#[derive(Debug)]
struct OncePerOperation<T>(std::sync::Mutex<BTreeMap<String, (u64, T)>>);

impl<T: Clone> OncePerOperation<T> {
    /// What `asked` answers in the current operation: the answer kept for it, or `read`'s,
    /// which is then kept. A read that fails is not kept, and outside an operation
    /// nothing is.
    fn answer(&self, asked: &str, read: impl FnOnce() -> Result<T>) -> Result<T> {
        let Some(operation) = OPERATION.with(std::cell::Cell::get) else {
            return read();
        };
        let held = || {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        let kept = held()
            .get(asked)
            .filter(|(when, _)| *when == operation)
            .map(|(_, answer)| answer.clone());
        if let Some(answer) = kept {
            return Ok(answer);
        }
        let answer = read()?;
        held().insert(asked.to_owned(), (operation, answer.clone()));
        Ok(answer)
    }
}

impl<T> Default for OncePerOperation<T> {
    fn default() -> Self {
        Self(std::sync::Mutex::default())
    }
}

impl<T> Clone for OncePerOperation<T> {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl<T> PartialEq for OncePerOperation<T> {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl<T> Eq for OncePerOperation<T> {}

/// The draft state and description a `gh pr list` answered beside each change request
/// it found, by number, so the read a caller makes next of that same change request —
/// [`RemoteHost::is_draft`], [`RemoteHost::change_description`] — is answered from the
/// call that already obtained it rather than by another `gh pr view`.
///
/// Kept only inside one operation of this crate's ([`within_one_operation`]), and
/// answered only to a read inside that same operation: a caller holding one `GitHub` and
/// using it directly, or across operations of its own, is never answered from a
/// listing it made earlier, so nothing a listing saw reaches a later caller. Each answer
/// is spent by the read it answers, and a write a verb reads the change request back
/// after — `ready_for_review`, `describe_change` — forgets what was listed about it.
/// What a host has read in passing is not part of which host it is, so a clone starts
/// with nothing and two hosts compare by their repository alone.
#[derive(Debug, Default)]
struct Listed(std::sync::Mutex<BTreeMap<String, ListedChange>>);

/// What one listing said about one change request, each half until it is read, and the
/// operation it was read in.
#[derive(Debug)]
struct ListedChange {
    operation: u64,
    draft: Option<bool>,
    description: Option<Description>,
    checks: Option<ChangeChecks>,
}

std::thread_local! {
    /// Whether this thread is inside [`in_one_read`].
    static ONE_READ: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };

    /// The operation this thread is inside, where it is inside one.
    static OPERATION: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// The next operation's number, unique for the life of the process.
static NEXT_OPERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// The open change requests from `head`, whatever their base, from a host that can list
/// them that way; from one written before it could, those into `base`, which is the one
/// question every caller asked before.
pub(crate) fn open_changes_from(
    host: &dyn RemoteHost,
    head: &str,
    base: &str,
) -> Result<Vec<ChangeRequest>> {
    match host.find_open_changes_from(head) {
        Err(Error::NotImplemented { .. }) => host.find_changes(head, base),
        answered => answered,
    }
}

/// The one open change request from `head`, or `None` where the host holds none.
///
/// One head has one change request, so a host holding several is refused, naming each,
/// rather than one of them being taken: whichever was taken, the other would go on
/// carrying a review of the same work.
pub(crate) fn the_open_change_from(
    host: &dyn RemoteHost,
    head: &str,
    base: &str,
) -> Result<Option<ChangeRequest>> {
    let mut open = open_changes_from(host, head, base)?;
    if open.len() > 1 {
        return Err(several_open_from(head, &open));
    }
    Ok(open.pop())
}

pub(crate) fn several_open_from(head: &str, open: &[ChangeRequest]) -> Error {
    let named: Vec<String> = open
        .iter()
        .map(|change| format!("{} (into {:?})", change.url, change.base))
        .collect();
    invalid(format!(
        "the host holds {count} open change requests from {head:?} — {named} — and one head \
         carries one change request, so nothing here chooses between them and no other is \
         opened: close every one but the change to keep on the host, then run this again",
        count = open.len(),
        named = named.join(", "),
    ))
}

/// Run `operation` as one operation of this crate's: what a `GitHub` host lists inside it
/// may answer the reads made inside it, and nothing outside it. An operation run inside
/// another is part of the outer one, which goes on once it returns.
pub(crate) fn within_one_operation<T>(operation: impl FnOnce() -> T) -> T {
    /// Puts back the operation this one was run inside, or none, however `operation`
    /// returns, a panic included.
    struct Ended(Option<u64>);
    impl Drop for Ended {
        fn drop(&mut self) {
            OPERATION.with(|current| current.set(self.0));
        }
    }
    let outer = OPERATION.with(std::cell::Cell::get);
    let number =
        outer.unwrap_or_else(|| NEXT_OPERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    OPERATION.with(|current| current.set(Some(number)));
    let _ended = Ended(outer);
    // One record of the remote calls made, too: an operation that reads its change
    // request back after recording what it did reports that read with the rest.
    crate::remote_calls::scoped(operation)
}

/// Run `read`, which finds a branch's open change request and goes on to ask whether it is
/// a draft and what its checks say, as one operation whose finding reads all three.
///
/// A host that can answer them in one request does, and the two later reads are answered
/// from it; any other, and one that could not answer whole, is asked for each in turn.
pub(crate) fn in_one_read<T>(read: impl FnOnce() -> T) -> T {
    struct Ended(bool);
    impl Drop for Ended {
        fn drop(&mut self) {
            ONE_READ.set(self.0);
        }
    }
    let _ended = Ended(ONE_READ.replace(true));
    within_one_operation(read)
}

impl Listed {
    fn with<T>(&self, act: impl FnOnce(&mut BTreeMap<String, ListedChange>) -> T) -> T {
        // A panic while the map was held leaves nothing half-written that matters: at
        // worst an answer is asked of the host again.
        let mut held = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        act(&mut held)
    }

    /// Keep what a read said about change request `id` for the rest of the current
    /// operation, replacing anything older; outside an operation, keep nothing.
    fn keep(&self, id: &str, draft: Option<bool>, description: Option<Description>) {
        let operation = OPERATION.with(std::cell::Cell::get);
        self.with(|listed| match operation {
            Some(operation) => {
                listed.insert(
                    id.to_owned(),
                    ListedChange {
                        operation,
                        draft,
                        description,
                        checks: None,
                    },
                );
            }
            None => {
                listed.remove(id);
            }
        });
    }

    /// What was kept for `id` in the current operation, if anything.
    fn kept_now<'l>(
        listed: &'l mut BTreeMap<String, ListedChange>,
        id: &str,
    ) -> Option<&'l mut ListedChange> {
        let operation = OPERATION.with(std::cell::Cell::get)?;
        listed
            .get_mut(id)
            .filter(|kept| kept.operation == operation)
    }

    /// The draft state kept for `id` in this operation, spent by this read.
    fn take_draft(&self, id: &str) -> Option<bool> {
        self.with(|listed| Self::kept_now(listed, id).and_then(|kept| kept.draft.take()))
    }

    /// The description kept for `id` in this operation, spent by this read.
    fn take_description(&self, id: &str) -> Option<Description> {
        self.with(|listed| Self::kept_now(listed, id).and_then(|kept| kept.description.take()))
    }

    /// Keep the checks the listing that found change request `id` read with it.
    fn keep_checks(&self, id: &str, checks: ChangeChecks) {
        self.with(|listed| {
            if let Some(kept) = Self::kept_now(listed, id) {
                kept.checks = Some(checks);
            }
        });
    }

    /// The checks kept for `id` in this operation, spent by this read.
    fn take_checks(&self, id: &str) -> Option<ChangeChecks> {
        self.with(|listed| Self::kept_now(listed, id).and_then(|kept| kept.checks.take()))
    }

    /// Forget everything kept for `id`, because something was written to it.
    fn forget(&self, id: &str) {
        self.with(|listed| {
            listed.remove(id);
        });
    }
}

impl Clone for Listed {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl PartialEq for Listed {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Listed {}

impl GitHub {
    /// The open change requests from `head` into `base`, each with its draft state and its
    /// checks kept for the reads that follow — or `None` where one request did not answer
    /// all of it, for the REST reads to answer as they do anywhere else. A refusal is one
    /// of those: a credential refused this query may still read each part.
    fn find_with_checks(&self, head: &str, base: &str) -> Option<Vec<ChangeRequest>> {
        let found = crate::standings::github::open_from(&self.repo, head, base).ok()??;
        Some(
            found
                .into_iter()
                .map(|open| {
                    self.listed.keep(&open.change.id.0, Some(open.draft), None);
                    self.listed.keep_checks(
                        &open.change.id.0,
                        ChangeChecks {
                            checks: open.checks,
                            sources: [CheckSource::StatusChecks].into_iter().collect(),
                        },
                    );
                    open.change
                })
                .collect(),
        )
    }

    /// `read`, asked of the host once per operation as `asked` and answered from memory
    /// after, for something that cannot change: which file a run ran from, or a file at a
    /// commit. A refusal is kept too, so an unreadable file is not asked for at every
    /// poll; a host that did not answer at all is asked again.
    fn fixed(&self, asked: &str, read: impl FnOnce() -> Result<String>) -> Result<String> {
        self.fixed
            .answer(asked, || {
                let answer = read();
                let unanswered =
                    matches!(&answer, Err(failed) if gh::Unanswered::of(failed).is_some());
                match answer {
                    Err(Error::Invalid { reason }) if !unanswered => Ok(Err(reason)),
                    answer => answer.map(Ok),
                }
            })?
            .map_err(invalid)
    }

    /// The name under `.github/workflows/` of the workflow file `check` ran from, off the
    /// record of the workflow run it is a job of — one REST read per run and operation — or
    /// `None` where no run of this repository is behind it. A record naming no such file is
    /// refused here, so nothing else is ever put in a request or compared as a workflow.
    fn workflow_behind(&self, cr: &ChangeRequest, check: &Check) -> Result<Option<String>> {
        let Some(run) = check
            .url
            .as_ref()
            .and_then(|link| actions_run(link, &cr.url, &self.repo))
        else {
            return Ok(None);
        };
        self.fixed(&format!("run {run}"), || {
            let record = self.api(&format!("repos/{}/actions/runs/{run}", self.repo))?;
            let path = record
                .get("path")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| invalid(format!("workflow run {run} names no workflow file")))?;
            workflow_name(path).map(str::to_owned)
        })
        .map(Some)
    }

    /// The text of `.github/workflows/<workflow>` at commit `sha`, as GitHub's contents
    /// API hands it over raw. `workflow` is a name [`workflow_name`] accepted.
    fn workflow_file(&self, workflow: &str, sha: &str) -> Result<String> {
        gh::invoke(&[
            "api",
            &format!(
                "repos/{}/contents/.github/workflows/{workflow}?ref={sha}",
                self.repo
            ),
            "-H",
            "Accept: application/vnd.github.raw+json",
        ])
    }

    /// One REST listing of the open change requests from `head`, into `base` where one
    /// is named and into any base where none is.
    ///
    /// GitHub's REST API rather than `gh pr list`, which is a GraphQL query: the two
    /// allowances are separate, and the GraphQL one is the one other tools on the same
    /// login spend. The head is matched as `<owner>:<branch>`, which is how the REST
    /// API names a head in the repository itself.
    fn list_open(&self, head: &str, base: Option<&str>) -> Result<Vec<ChangeRequest>> {
        addressable_branch(head, "the head branch")?;
        let owner = self.repo.split('/').next().unwrap_or_default();
        let query = |value: &str| {
            url::form_urlencoded::byte_serialize(value.as_bytes()).collect::<String>()
        };
        let into = base.map_or_else(String::new, |base| format!("&base={}", query(base)));
        let value = self.rest(&format!(
            "repos/{}/pulls?head={}{into}&state=open&per_page={PAGE}",
            self.repo,
            query(&format!("{owner}:{head}")),
        ))?;
        let items = value.as_array().ok_or_else(|| {
            invalid(format!(
                "GitHub listed change requests as {value}, not a list"
            ))
        })?;
        let mut changes = Vec::new();
        for item in items {
            let url = item
                .get("html_url")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let parsed = Url::parse(url).map_err(|e| {
                invalid(format!(
                    "GitHub listed a change request at {url:?}, not a URL: {e}"
                ))
            })?;
            let number = item
                .get("number")
                .and_then(|value| value.as_u64())
                .ok_or_else(|| {
                    invalid(format!(
                        "GitHub listed a change request with no number: {item}"
                    ))
                })?
                .to_string();
            let head_sha = pull_head(item)?;
            // The base asked for where the listing named one, which is every entry it
            // answers; otherwise the one the entry reports, which a change's base is only
            // ever answered with.
            let base = match base {
                Some(base) => base.to_owned(),
                None => {
                    let reported = item
                        .pointer("/base/ref")
                        .and_then(serde_json::Value::as_str)
                        .filter(|reported| !reported.is_empty())
                        .ok_or_else(|| {
                            invalid(format!(
                                "GitHub listed change request {number} with no base branch: {item}"
                            ))
                        })?;
                    addressable_branch(
                        reported,
                        &format!("the base GitHub listed change request {number} into,"),
                    )?;
                    reported.to_owned()
                }
            };
            let text = |name: &str| match item.get(name) {
                // GitHub answers an empty body as null; a title is never empty.
                Some(serde_json::Value::Null) if name == "body" => Some(""),
                other => other.and_then(serde_json::Value::as_str),
            };
            let description = match (text("title"), text("body")) {
                (Some(title), Some(body)) => Some(Description {
                    title: title.to_owned(),
                    body: body.to_owned(),
                }),
                _ => None,
            };
            self.listed.keep(
                &number,
                item.get("draft").and_then(serde_json::Value::as_bool),
                description,
            );
            changes.push(ChangeRequest {
                id: ChangeId(number),
                url: parsed,
                head_sha,
                base,
            });
        }
        Ok(changes)
    }

    /// Address this host at one repository, named `owner/name`.
    ///
    /// Checked here rather than at each call: the slug is interpolated into every
    /// `gh --repo` invocation, and a value that is not one repository is a value
    /// that addresses something nobody asked for.
    pub fn new(repo: impl Into<String>) -> Result<Self> {
        let repo = repo.into();
        let mut parts = repo.split('/');
        let named = matches!(
            (parts.next(), parts.next(), parts.next()),
            (Some(owner), Some(name), None)
                if !owner.is_empty()
                    && !name.is_empty()
                    && !repo.starts_with('-')
                    && !repo.contains(char::is_whitespace)
        );
        if !named {
            return Err(invalid(format!(
                "{repo:?} does not name one repository as owner/name"
            )));
        }
        Ok(Self {
            repo,
            listed: Listed::default(),
            required: OncePerOperation::default(),
            fixed: OncePerOperation::default(),
            conditional: Conditional::default(),
        })
    }

    /// One check's log: the log of the job its own details URL names, asked of GitHub's
    /// per-job log request.
    ///
    /// Addressed by the execution rather than by the check's name, because a name is
    /// not one execution: a re-run, or a second trigger of one workflow, puts a second
    /// run of every check on the same commit, and a search by name finds whichever the
    /// host lists first — so the refusal for a red check could carry its passing
    /// namesake's log. The details URL is the host's own address for this run, and its
    /// last segment is the job's id, which the per-job request answers to. That request
    /// is GitHub Actions', so it is the same one whichever source the check was read
    /// from, and a credential that may read only Actions reaches it too. It answers for
    /// a completed job while other jobs of its run are still going, which `gh run view
    /// --log` refuses to do — that refusal, repeated on every poll for as long as a run
    /// was going, is what this replaced.
    ///
    /// This build once passed a check's *name* to `gh run view --job`, which has never
    /// accepted anything but a number, and no offline journey could tell because the
    /// program standing in for `gh` answered to the name — so the id is read from what
    /// the host reported, and the stand-in answers to ids alone.
    fn log_of(&self, cr: &ChangeRequest, check: &Check) -> Result<String> {
        let name = check.name.as_str();
        let link = check.url.as_ref().ok_or_else(|| {
            invalid(format!(
                "the host reports no job for check {name:?} on {}",
                cr.url
            ))
        })?;
        let job = actions_job(link, &cr.url, &self.repo).ok_or_else(|| {
            invalid(format!(
                "the host says check {name:?} ran at {:?}, which names no job of {}'s GitHub \
                 Actions this build can ask for a log",
                link.as_str(),
                self.repo
            ))
        })?;
        gh::invoke_content(&[
            "api",
            &format!("repos/{}/actions/jobs/{job}/logs", self.repo),
        ])
    }

    /// Every check the host's own rollup reports on a change request.
    ///
    /// Complete — a workflow job, a check run some integration posted, and a commit
    /// status all appear here — and readable only by a credential the repository
    /// allows to read its check runs. A fine-grained personal access token is not
    /// one and cannot become one, which is what [`GitHub::actions_checks`] answers
    /// instead.
    fn rollup_checks(&self, cr: &ChangeRequest) -> Result<Vec<Check>> {
        // The change request's head first, because the checks are a commit's and which
        // commit the change request is at *now* is the whole of what makes the answer
        // addressable: a publication finds it moments after pushing, when the host may
        // not have processed the push yet.
        let head = pull_head(&self.pull(&cr.id.0)?)?;
        let sha = commit(&head)?;
        let runs = self.rest(&format!(
            "repos/{}/commits/{sha}/check-runs?per_page={PAGE}",
            self.repo
        ))?;
        let runs = whole(&runs, "check_runs", "check runs", sha)?;
        let combined = self.rest(&format!(
            "repos/{}/commits/{sha}/status?per_page={PAGE}",
            self.repo
        ))?;
        let statuses = whole(&combined, "statuses", "commit statuses", sha)?;
        if runs.is_empty() && statuses.is_empty() {
            return Ok(Vec::new());
        }
        // The commit the combined status names itself as being about, which is the one
        // its statuses were posted to; none where it names none.
        let posted_to = reported_sha(&combined, "sha")?;
        // What blocks: both protection sources, a source this credential may not read
        // naming nothing it can be shown — the answer `required_checks_on` gives, where
        // that refusal is recorded beside it.
        let required = self.required_by(&cr.base)?.checks;
        runs.iter()
            .map(|entry| check_run(entry, cr, &required))
            .chain(
                statuses
                    .iter()
                    .map(|entry| status_context(entry, cr, &required, posted_to.as_ref())),
            )
            .collect()
    }

    /// The checks GitHub Actions reports for the change request's head commit.
    ///
    /// One workflow job is one check, which is the same unit the rollup reports
    /// them in — GitHub posts a check run per job — so what a caller waits for is
    /// unchanged. What it cannot see is anything that ran no workflow, which is why
    /// the answer says which sources it came from rather than passing itself off as
    /// the whole picture.
    fn actions_checks(&self, cr: &ChangeRequest) -> Result<ChangeChecks> {
        let jobs = self.actions_jobs(cr)?;
        if jobs.is_empty() {
            // Nothing has run yet, which is the first seconds of every change
            // request. There is no check to ask the rulesets about, so they are not
            // asked and the answer does not claim they were.
            return Ok(ChangeChecks {
                checks: Vec::new(),
                sources: [CheckSource::Actions].into_iter().collect(),
            });
        }
        let required = self.ruled_checks(cr)?;
        Ok(ChangeChecks {
            checks: jobs
                .into_iter()
                .map(|job| Check {
                    required: required.contains(&job.name),
                    name: job.name,
                    status: job.status,
                    conclusion: job.conclusion,
                    head: job.head,
                    url: job.url,
                    started_at: job.started_at,
                    completed_at: job.completed_at,
                })
                .collect(),
            sources: [CheckSource::Actions, CheckSource::BranchRules]
                .into_iter()
                .collect(),
        })
    }

    /// Every job of every workflow run on the change request's head commit.
    ///
    /// Two calls per run, because the Actions API reports a *run*'s status at the
    /// run and a job's at the job, and a run that is still going says nothing about
    /// which of its jobs have finished — and one before them, for which commit that
    /// head is *now*. Asked rather than taken off the [`ChangeRequest`] the caller
    /// holds, because that one was read when the change request was found: a
    /// publication finds it moments after pushing, when the host may not have
    /// processed the push, and a build that kept asking about the head it first saw
    /// would go on asking about a commit this run replaced for as long as it
    /// watched. The rollup source re-reads the same field on every call for the same
    /// reason; this is that, on the source a fine-grained token is left with. Each is a
    /// [`GitHub::rest`] read, so asked again by one watch it is a conditional request.
    fn actions_jobs(&self, cr: &ChangeRequest) -> Result<Vec<Job>> {
        let current = pull_head(&self.pull(&cr.id.0)?)?;
        let sha = commit(&current)?;
        let runs = self.rest(&format!(
            "repos/{}/actions/runs?head_sha={sha}&per_page={PAGE}",
            self.repo
        ))?;
        let mut jobs = Vec::new();
        for run in listed(&runs, "workflow_runs", &format!("the commit {sha}"))? {
            let id = run
                .get("id")
                .and_then(serde_json::Value::as_u64)
                .ok_or_else(|| {
                    invalid(format!(
                        "the Actions API reported a workflow run on {} with no id: {run}",
                        cr.url
                    ))
                })?;
            // The commit off the run's own record rather than the one this query
            // filtered on: what the host says it ran against is the host's answer,
            // and a build that stamped the question onto the answer could not tell a
            // host that disagreed.
            let head = reported_sha(run, "head_sha")?;
            let listing = self.rest(&format!(
                "repos/{}/actions/runs/{id}/jobs?per_page={PAGE}",
                self.repo
            ))?;
            for entry in listed(&listing, "jobs", &format!("workflow run {id}"))? {
                jobs.push(job(entry, cr, head.as_ref())?);
            }
        }
        Ok(jobs)
    }

    /// The names of the checks the repository's rulesets say block a merge into the
    /// change request's base.
    ///
    /// The second question `gh pr checks --required` answers and a credential that
    /// cannot read check runs cannot ask, because that command reads the same
    /// rollup. This is what such a credential *can* read — and it is narrower, in a
    /// direction that is safe rather than quiet: it reports rulesets and not classic
    /// branch protection, so a repository protected the classic way answers "nothing
    /// blocks" and the publication path then waits for a required check that never
    /// arrives and stops. Under-reporting what blocks holds a merge; over-reporting
    /// what has passed lets one through, and only one of those is recoverable.
    fn ruled_checks(&self, cr: &ChangeRequest) -> Result<BTreeSet<String>> {
        self.required_on(&cr.base, cr.url.as_ref())
    }

    /// The names of the checks the repository's rulesets require before a merge into
    /// `base` — the same read as [`GitHub::ruled_checks`], addressed to a branch
    /// rather than to a change request targeting one, and what
    /// [`RemoteHost::required_checks_on`] answers with. It is the rulesets' answer
    /// and carries the rulesets' limit: a repository protected the classic way names
    /// nothing here.
    ///
    fn required_on(&self, base: &str, about: &str) -> Result<BTreeSet<String>> {
        addressable_branch(base, "the base branch")?;
        let value = self.api(&format!(
            "repos/{}/rules/branches/{}",
            self.repo,
            path_segment(base)
        ))?;
        let rules = value.as_array().ok_or_else(|| {
            invalid(format!(
                "the rules on {about}'s base branch {base:?} came back as something that is \
                 not a list of them, so which of its checks block the merge cannot be read \
                 from it: {value}"
            ))
        })?;
        let mut names = BTreeSet::new();
        for rule in rules {
            if rule.get("type").and_then(|value| value.as_str()) != Some("required_status_checks") {
                continue;
            }
            // A rule that says it requires status checks and then will not say
            // which is the one shape that must not be read as "none": that is the
            // difference between a merge that was gated and one that only looked
            // like it.
            let required = rule
                .get("parameters")
                .and_then(|parameters| parameters.get("required_status_checks"))
                .and_then(|value| value.as_array())
                .ok_or_else(|| unsaid_about(about, &rule.to_string()))?;
            for entry in required {
                let name = entry
                    .get("context")
                    .and_then(|value| value.as_str())
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| unsaid_about(about, &entry.to_string()))?;
                names.insert(name.to_owned());
            }
        }
        Ok(names)
    }

    /// The contexts classic branch protection requires on `base`, or why the host
    /// would not say.
    ///
    /// Three answers, told apart by what `gh` wrote. A protected branch answers with
    /// its contexts; a branch with no classic protection answers `Branch not
    /// protected`, a 404 that *is* an answer — the source was consulted and names
    /// nothing; and anything else is the source not consulted, which the inner `Err`
    /// carries so the caller records it beside what the rulesets did say rather than
    /// losing that too. The outer `Err` is `gh` itself failing to run.
    fn classic_protection(
        &self,
        base: &str,
    ) -> Result<std::result::Result<BTreeSet<String>, String>> {
        addressable_branch(base, "the base branch")?;
        let path = format!(
            "repos/{}/branches/{}/protection/required_status_checks",
            self.repo,
            path_segment(base)
        );
        let answer = gh::attempt(&["api", &path])?;
        if answer.code != Some(0) {
            if answer.stderr.contains(NOT_PROTECTED) {
                return Ok(Ok(BTreeSet::new()));
            }
            return Ok(Err(answer.detail()));
        }
        let value = gh::json(&answer.stdout)?;
        let contexts = value
            .get("contexts")
            .and_then(|value| value.as_array())
            .ok_or_else(|| {
                invalid(format!(
                    "the classic branch protection on {}'s {base:?} came back without its \
                     contexts, so which checks it requires cannot be read from it: {value}",
                    self.repo
                ))
            })?;
        let mut names = BTreeSet::new();
        for context in contexts {
            let name = context
                .as_str()
                .filter(|value| !value.is_empty())
                .ok_or_else(|| unsaid_about(&self.repo, &context.to_string()))?;
            names.insert(name.to_owned());
        }
        Ok(Ok(names))
    }

    /// Whether the repository's rulesets require a branch to be up to date with `base`
    /// before a merge into it: any `required_status_checks` rule on it whose
    /// `strict_required_status_checks_policy` is set.
    ///
    /// A rule that does not say is refused rather than read as `false`, for the reason
    /// a rule that will not name its checks is: it is the difference between a merge
    /// the host would take and one it would refuse.
    fn ruled_up_to_date(&self, base: &str) -> Result<bool> {
        addressable_branch(base, "the base branch")?;
        let value = self.api(&format!(
            "repos/{}/rules/branches/{}",
            self.repo,
            path_segment(base)
        ))?;
        let rules = value.as_array().ok_or_else(|| {
            invalid(format!(
                "the rules on {}'s base branch {base:?} came back as something that is not a \
                 list of them, so whether it requires an up-to-date branch cannot be read from \
                 it: {value}",
                self.repo
            ))
        })?;
        let mut strict = false;
        for rule in rules {
            if rule.get("type").and_then(|value| value.as_str()) != Some("required_status_checks") {
                continue;
            }
            strict |= rule
                .get("parameters")
                .and_then(|parameters| parameters.get("strict_required_status_checks_policy"))
                .and_then(serde_json::Value::as_bool)
                .ok_or_else(|| {
                    invalid(format!(
                        "a required-status-checks rule on {}'s base branch {base:?} does not say \
                         whether it requires an up-to-date branch: {rule}",
                        self.repo
                    ))
                })?;
        }
        Ok(strict)
    }

    /// Whether classic branch protection on `base` requires an up-to-date branch, or
    /// why the host would not say — the same three answers
    /// [`classic_protection`](GitHub::classic_protection) tells apart.
    fn classic_up_to_date(&self, base: &str) -> Result<std::result::Result<bool, String>> {
        addressable_branch(base, "the base branch")?;
        let path = format!(
            "repos/{}/branches/{}/protection/required_status_checks",
            self.repo,
            path_segment(base)
        );
        let answer = gh::attempt(&["api", &path])?;
        if answer.code != Some(0) {
            if answer.stderr.contains(NOT_PROTECTED) {
                return Ok(Ok(false));
            }
            return Ok(Err(answer.detail()));
        }
        let value = gh::json(&answer.stdout)?;
        value
            .get("strict")
            .and_then(serde_json::Value::as_bool)
            .map(Ok)
            .ok_or_else(|| {
                invalid(format!(
                    "the classic branch protection on {}'s {base:?} came back without saying \
                     whether it requires an up-to-date branch: {value}",
                    self.repo
                ))
            })
    }

    fn api(&self, path: &str) -> Result<serde_json::Value> {
        gh::json(&gh::invoke(&["api", path])?)
    }

    /// The visibility GitHub's GraphQL API states, asked only once the REST read went
    /// unanswered: GraphQL draws on an allowance of its own, so a spent REST quota does
    /// not leave every repository unknown. `PUBLIC` is public; `PRIVATE` and `INTERNAL`
    /// are private; an answer carrying neither is refused, as the REST read refuses one.
    ///
    /// Where GraphQL does not answer either, the REST read's `unanswered` is what is
    /// answered, unchanged, so the hold and its reason are exactly what they were
    /// without the fallback. Nothing recorded stands in for either answer: a repository
    /// made private since it was last observed would otherwise read as public.
    fn visibility_by_graphql(&self, unanswered: gh::Unanswered) -> Result<Visibility> {
        let (owner, name) = self
            .repo
            .split_once('/')
            .ok_or_else(|| invalid(format!("{:?} does not name one repository", self.repo)))?;
        let read = format!(
            "GitHub's GraphQL read of repository.visibility for {}",
            self.repo
        );
        let answered = match gh::invoke(&[
            "api",
            "graphql",
            "-f",
            &format!("query={REPOSITORY_VISIBILITY}"),
            "-f",
            &format!("owner={owner}"),
            "-f",
            &format!("name={name}"),
        ]) {
            Ok(raw) => gh::json(&raw)?,
            Err(failed) if gh::Unanswered::of(&failed).is_some() => {
                return Err(unanswered.into_error())
            }
            Err(failed) => return Err(invalid(format!("{read} failed: {failed}"))),
        };
        match answered
            .pointer("/data/repository/visibility")
            .and_then(serde_json::Value::as_str)
        {
            Some("PUBLIC") => Ok(Visibility::Public),
            Some("PRIVATE" | "INTERNAL") => Ok(Visibility::Private),
            _ => Err(invalid(format!(
                "{read} answered without its visibility: {answered}"
            ))),
        }
    }

    /// One REST read, asked with `--include` so a request the host did not answer —
    /// rate limited, failing on its own side, or never reached — is told from one it
    /// refused, and is a [`gh::Unanswered`] carrying the reset its headers name.
    ///
    /// Asked again inside one operation, it is a conditional request: it carries the
    /// `ETag` of the answer this path last gave, and a `304 Not Modified` is answered
    /// with that kept answer — GitHub does not count a `304` against the hourly
    /// allowance, so a watch's poll on which nothing changed costs nothing. An answer
    /// that came without an `ETag` is read in full every time, as it always was.
    fn rest(&self, path: &str) -> Result<serde_json::Value> {
        let kept = self.conditional.kept(path);
        let condition = kept
            .as_ref()
            .map(|(etag, _)| format!("If-None-Match: {etag}"));
        let mut asked = vec!["api", path, "--include"];
        if let Some(condition) = &condition {
            asked.extend(["-H", condition.as_str()]);
        }
        let answer = gh::attempt(&asked)?;
        let response = gh::Response::read(&answer.stdout);
        if response.status == Some(gh::NOT_MODIFIED) {
            if let Some((_, body)) = kept {
                return Ok(body);
            }
        }
        if answer.code != Some(0) {
            return Err(
                match gh::Unanswered::read(&gh::what_was_asked(&["api", path]), &answer) {
                    Some(unanswered) => unanswered.into_error(),
                    None => invalid(format!("gh api {path} failed: {}", answer.detail())),
                },
            );
        }
        let body = gh::json(&response.body)?;
        if let Some(etag) = response.etag() {
            self.conditional.keep(path, etag, &body);
        }
        Ok(body)
    }

    /// One change request by its number, as GitHub's REST API describes it: its head,
    /// draft state, title, body, state, and whether it can merge.
    fn pull(&self, id: &str) -> Result<serde_json::Value> {
        addressable(id, "change request id")?;
        if !id.chars().all(|c| c.is_ascii_digit()) {
            return Err(invalid(format!(
                "{id:?} is not a change request number this host can ask about"
            )));
        }
        self.rest(&format!("repos/{}/pulls/{id}", self.repo))
    }

    /// What blocks a merge into `base` — [`RemoteHost::required_checks_on`]'s answer —
    /// read once per operation for each base, since it is a setting on that branch
    /// rather than on any one reading of the checks: the watch asks it of the host's
    /// declaration and every reading of the checks marks what blocks from it, and one
    /// publication reading it once for both is what keeps moving the checks to REST from
    /// adding requests.
    fn required_by(&self, base: &str) -> Result<RequiredChecks> {
        self.required.answer(base, || self.read_required(base))
    }

    fn read_required(&self, base: &str) -> Result<RequiredChecks> {
        // The rulesets first, and their refusal is the whole read's: every
        // credential that can see the repository can read them, so one that cannot
        // has not answered about anything. Classic protection is asked second and
        // its refusal is recorded rather than raised, because the credential GitHub
        // steers people toward is refused it on every repository, and the rulesets'
        // answer is still worth having — marked as the part it is.
        let checks = self.required_on(base, &self.repo)?;
        let mut answer = RequiredChecks {
            checks,
            unconsulted: BTreeMap::new(),
        };
        match self.classic_protection(base)? {
            Ok(contexts) => answer.checks.extend(contexts),
            Err(refusal) => {
                answer
                    .unconsulted
                    .insert(ProtectionSource::BranchProtection, refusal);
            }
        }
        Ok(answer)
    }

    /// The read a merge is recorded from: `gh pr view` of `fields`, which name
    /// [`CLOSES_FIELD`] beside what decides the merge, keeping what a merged change
    /// request closes for the record of its landing — so reporting closures costs that
    /// record no request of its own. It stays a GraphQL read for that field, which no
    /// REST endpoint offers; a publication waits out its rate limit as it waits out
    /// arming the merge.
    ///
    /// A `gh` or a credential that refuses the closures field alone is asked again
    /// without it ([`gh::invoke_unless_refused`]): whether the change merged is the
    /// answer, and its closures are what the landing then reports none of, saying so.
    fn merge_view(&self, cr: &ChangeRequest, fields: &str) -> Result<serde_json::Value> {
        addressable(&cr.id.0, "change request id")?;
        let without = fields
            .split(',')
            .filter(|field| *field != CLOSES_FIELD)
            .collect::<Vec<_>>()
            .join(",");
        let base = ["pr", "view", &cr.id.0, "--repo", &self.repo, "--json"];
        let (raw, answered) = gh::invoke_unless_refused(
            &[&base[..], &[fields]].concat(),
            CLOSES_FIELD,
            &[&base[..], &[without.as_str()]].concat(),
        )?;
        let view = gh::json(&raw)?;
        let merged = view
            .get("state")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|state| state.eq_ignore_ascii_case("merged"));
        match answered {
            gh::Answered::AsAsked if merged => {
                crate::closing::hear(cr.url.as_str(), view.get(CLOSES_FIELD));
            }
            gh::Answered::WithoutTheField { refusal } if merged => {
                crate::closing::unanswered(cr.url.as_str());
                eprintln!(
                    "onevcs: warning: the host would not say which issues {} closes, so its \
                     landing reports none: {refusal}",
                    cr.url
                );
            }
            _ => {}
        }
        Ok(view)
    }
}

/// One value bound for `gh`'s argument vector, checked before it gets there.
///
/// Every string in these methods arrives from outside — off a caller embedding this
/// crate, or out of the host's own answer — and each becomes a positional or an
/// option's value. `gh` reads a leading `-` as an option of its own and an empty
/// string as a present-but-blank value, so a name shaped like either is refused
/// here rather than silently addressing something other than what it names.
///
/// Those two and no others: the vector is handed to `gh` as a vector, so no shell
/// splits an argument this build wrote as one. Whitespace was refused here too, and
/// [`matchable`] records what that cost — a value with a space in it reaches `gh`
/// exactly as it was written, so it is nothing this boundary has to guard against.
fn addressable(value: &str, what: &str) -> Result<()> {
    if value.is_empty() || value.starts_with('-') {
        return Err(invalid(format!(
            "{what} {value:?} cannot address anything on the host: it must be non-empty and must \
             not begin with '-'"
        )));
    }
    Ok(())
}

/// A check's name, checked before it is matched against the ones the host reports.
///
/// Deliberately not [`addressable`], because a check's name never becomes an
/// argument to `gh`: [`GitHub::job_log`] matches it against the `name` field of the
/// JSON `gh pr checks` returns, and [`GitHub::actions_log`] against the job names
/// the Actions API lists — the job's *id* is what either one then asks for a log by.
/// So `gh`'s argument grammar has no say over this value, and the shapes that
/// grammar refuses are ordinary job names here. Every GitHub matrix job is named
/// with whitespace — `check (macos-latest)`, `test-os (windows-latest)` — and
/// refusing it left every matrix check on every change request this crate published
/// recorded with no log at all.
///
/// What is refused is a name that can match nothing the host reports: the host names
/// every check it answers about, so an empty name is a value a caller made up rather
/// than a check anything has.
fn matchable(name: &str, cr: &ChangeRequest) -> Result<()> {
    if name.is_empty() {
        return Err(invalid(format!(
            "onevcs will not ask for the log of a check with no name on {}: every check the host \
             reports is named, so an empty name matches none of them. This build refused the \
             request; the host was not asked.",
            cr.url
        )));
    }
    Ok(())
}

/// One value bound for a URL path segment, percent-encoded.
///
/// A branch name is the only one of these, and git allows characters in one that a
/// path does not — a `/` above all, which every stacked branch carries and which
/// would otherwise address a resource nobody asked for. Encoded rather than
/// refused: `feature/thing` is a branch a repository really has.
fn path_segment(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// A commit hash bound for a query string, checked before it gets there.
///
/// It arrives off a host response and goes on to be one parameter of several, so a
/// value carrying anything but hex digits could address a query nobody wrote.
fn commit(sha: &Sha) -> Result<&str> {
    if !is_commit_hash(&sha.0) {
        return Err(invalid(format!(
            "{:?} is not a commit hash, so the checks reported against it cannot be asked for",
            sha.0
        )));
    }
    Ok(&sha.0)
}

/// Whether text the host handed over is the shape of a commit hash.
///
/// The one shape rule, so the two boundaries that read a commit off this host agree
/// about what one is: the commit an Actions query is built from ([`commit`]) and the
/// commit a host says it attached a check to ([`reported_sha`]). Shared as the rule
/// rather than as the refusal because each of those refusals costs something
/// different and says so.
fn is_commit_hash(sha: &str) -> bool {
    !sha.is_empty() && sha.chars().all(|c| c.is_ascii_hexdigit())
}

/// The id of the GitHub Actions job `link` is the page of, where it is one of `repo`'s
/// on the host `change` is on: `<host>/<owner>/<name>/actions/runs/<run>/job/<id>`.
///
/// Held to that whole shape rather than to a trailing `/job/<id>`, because a details URL
/// is whatever the integration that posted the check chose — a third-party CI's
/// `https://ci.example/job/123`, or another repository's job — and its number asked of
/// this repository's per-job request would fetch an unrelated job's log as this check's.
fn actions_job<'link>(link: &'link Url, change: &Url, repo: &str) -> Option<&'link str> {
    if link.scheme() != change.scheme() || link.host_str() != change.host_str() {
        return None;
    }
    let (owner, name) = repo.split_once('/')?;
    let segments: Vec<&str> = link.path_segments()?.filter(|s| !s.is_empty()).collect();
    let digits = |segment: &str| !segment.is_empty() && segment.bytes().all(|b| b.is_ascii_digit());
    match segments.as_slice() {
        [link_owner, link_name, "actions", "runs", run, "job", job]
            if link_owner.eq_ignore_ascii_case(owner)
                && link_name.eq_ignore_ascii_case(name)
                && digits(run)
                && digits(job) =>
        {
            Some(job)
        }
        _ => None,
    }
}

/// The id of the GitHub Actions run `link` is a job page of, held to the same whole
/// shape [`actions_job`] holds it to.
fn actions_run<'link>(link: &'link Url, change: &Url, repo: &str) -> Option<&'link str> {
    actions_job(link, change, repo)?;
    let segments: Vec<&str> = link.path_segments()?.filter(|s| !s.is_empty()).collect();
    segments.get(4).copied()
}

/// The file name `path`, which GitHub named as a workflow run's file, has directly under
/// `.github/workflows/`, refused where it is not one that is safe in a request.
fn workflow_name(path: &str) -> Result<&str> {
    path.strip_prefix(".github/workflows/")
        .filter(|name| {
            !name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
                && !name.starts_with('.')
        })
        .ok_or_else(|| {
            invalid(format!(
                "GitHub named {path:?} as a workflow run's file, which is not a file under \
                 .github/workflows/"
            ))
        })
}

/// Whether a workflow file's `on:` runs it when a draft is marked ready for review;
/// `None` where it could not be read.
///
/// Only `pull_request` and `pull_request_target` fire on it, and only where their `types`
/// name it: their default types are `opened`, `synchronize` and `reopened`.
fn runs_on_ready_for_review(on: &serde_json::Value) -> Option<bool> {
    use serde_json::Value;
    let named = |value: &Value| -> Option<Vec<String>> {
        match value {
            Value::String(one) => Some(vec![one.clone()]),
            Value::Array(many) => many
                .iter()
                .map(|item| item.as_str().map(str::to_owned))
                .collect(),
            _ => None,
        }
    };
    let Value::Object(events) = on else {
        return named(on).map(|_| false);
    };
    let mut fires = false;
    for event in ["pull_request", "pull_request_target"] {
        let types = match events.get(event) {
            None | Some(Value::Null) => continue,
            Some(Value::Object(config)) => config.get("types"),
            Some(_) => return None,
        };
        if let Some(types) = types.filter(|types| !types.is_null()) {
            fires |= named(types)?.iter().any(|kind| kind == "ready_for_review");
        }
    }
    Some(fires)
}

/// One workflow job, as the Actions API reports it.
struct Job {
    /// The job's name, which is the name GitHub posts its check run under.
    name: String,
    /// Where it is, in the host's own vocabulary.
    status: String,
    /// How it ended, once it has.
    conclusion: Option<String>,
    /// The commit its workflow run was reported against, off that run's own record.
    head: Option<Sha>,
    /// Where a human reads this job on the host, which names the job's id — what its
    /// log is asked for by.
    url: Option<Url>,
    /// When the host says this job started.
    started_at: Option<String>,
    /// When the host says this job completed.
    completed_at: Option<String>,
}

/// One job of an Actions listing, required to say what it is.
///
/// Defaulting a missing field is what would let a job that is still running be read
/// as a green check, which is the shape that must never be inferred — the same rule
/// [`check`] below is held to, for the same reason.
fn job(entry: &serde_json::Value, cr: &ChangeRequest, head: Option<&Sha>) -> Result<Job> {
    let field = |name: &str| -> Result<&str> {
        entry
            .get(name)
            .and_then(|value| value.as_str())
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                invalid(format!(
                    "the Actions API returned a job on {} with no {name}: {entry}",
                    cr.url
                ))
            })
    };
    Ok(Job {
        name: field("name")?.to_owned(),
        status: field("status")?.to_ascii_lowercase(),
        // Genuinely absent while a job is still running.
        conclusion: entry
            .get("conclusion")
            .and_then(|value| value.as_str())
            .filter(|value| !value.is_empty())
            .map(str::to_ascii_lowercase),
        head: head.cloned(),
        url: reported_url(entry, "html_url"),
        started_at: reported_time(entry, "started_at"),
        completed_at: reported_time(entry, "completed_at"),
    })
}

/// The commit a host response names, off whichever field that response spells it
/// in, or `None` where it named none.
///
/// Lenient about *absence* where [`head_sha`] refuses, and the difference is what
/// each answer is for: a change request with no head is one this build cannot go on
/// to ask the Actions API about at all, while a check whose source would not say
/// which commit it is about is still a check, and reading it is still the answer.
/// Inventing one is the thing that must not happen — which is why an absent field
/// reads `None` rather than falling back to the head the caller already holds.
///
/// Strict about *shape* exactly where it is lenient about absence, and for the same
/// reason. This is host-supplied text arriving at a trust boundary, and it is held
/// to [`is_commit_hash`] like every other commit read off this host. Passed through
/// unchecked it would be worse than a refusal rather than more forgiving than one:
/// what a publication does with this value is compare it to the commit it pushed,
/// so anything that is not a commit hash matches nothing and reads as "the host has
/// said nothing about your commit yet" — silence — for as long as the watch runs,
/// and then times out naming a commit the host never had trouble with. A malformed
/// answer must not be able to wear the one shape this path exists to keep distinct
/// from an answer.
fn reported_sha(value: &serde_json::Value, field: &str) -> Result<Option<Sha>> {
    let Some(reported) = value
        .get(field)
        .and_then(|value| value.as_str())
        .filter(|value| !value.is_empty())
    else {
        return Ok(None);
    };
    if !is_commit_hash(reported) {
        return Err(invalid(format!(
            "gh reported {reported:?} as the {field} of a check, and that is not a commit hash, \
             so which commit the check is attached to cannot be decided"
        )));
    }
    Ok(Some(Sha(reported.to_owned())))
}

/// Where the host says something is, off whichever field that response spells it
/// in, or `None` where it named nowhere this build can point a person at.
///
/// A URL that will not parse is `None` rather than a refusal: this is the address a
/// refusal hands over so somebody can go and look, and failing a publication over a
/// link would put the check's verdict behind a formatting complaint.
pub(crate) fn reported_url(entry: &serde_json::Value, field: &str) -> Option<Url> {
    entry
        .get(field)
        .and_then(|value| value.as_str())
        .filter(|value| !value.is_empty())
        .and_then(|value| Url::parse(value).ok())
}

/// The entries of one Actions listing, refused unless the page carried them all.
///
/// These endpoints page, and a page that held entries back is a partial answer
/// about what ran — read as the whole of it, a check nobody saw is a check nobody
/// waited for. `total_count` is how the answer says how many there are, so the two
/// are compared rather than the list being trusted to be complete.
fn listed<'a>(
    value: &'a serde_json::Value,
    field: &str,
    what: &str,
) -> Result<&'a Vec<serde_json::Value>> {
    let entries = value
        .get(field)
        .and_then(|value| value.as_array())
        .ok_or_else(|| {
            invalid(format!(
                "the Actions API answered about {what} with something that lists no {field}: \
                 {value}"
            ))
        })?;
    let total = value
        .get("total_count")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| {
            invalid(format!(
                "the Actions API did not say how many {field} there are on {what}: {value}"
            ))
        })?;
    if total > entries.len() as u64 {
        return Err(invalid(format!(
            "the Actions API reports {total} {field} on {what} and returned {}, so this build has \
             not been shown all of them",
            entries.len()
        )));
    }
    Ok(entries)
}

/// The `field` list of one REST answer about commit `sha`'s `what`, refused where it
/// is not a list or where the answer does not say how many there are, or says there
/// are more than it returned: a build that read a short page as the whole answer would
/// wait for a check it was never shown, or wave a merge past one.
fn whole<'a>(
    value: &'a serde_json::Value,
    field: &str,
    what: &str,
    sha: &str,
) -> Result<&'a Vec<serde_json::Value>> {
    let entries = value
        .get(field)
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| {
            invalid(format!(
                "GitHub returned a non-list of {what} on {sha}: {value}"
            ))
        })?;
    let total = value
        .get("total_count")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| {
            invalid(format!(
                "GitHub did not say how many {what} there are on {sha}, so whether it showed \
                 all of them cannot be read: {value}"
            ))
        })?;
    if total > entries.len() as u64 {
        return Err(invalid(format!(
            "GitHub reports {total} {what} on {sha} and returned {}, so this build has not been \
             shown all of them",
            entries.len()
        )));
    }
    Ok(entries)
}

/// Whether a workflow run or a check suite GitHub reported has completed: its
/// `status` is `completed`. Anything else — `queued`, `in_progress`, `waiting`,
/// `requested`, `pending`, or no status at all — is work still going.
fn is_completed(record: &serde_json::Value) -> bool {
    record
        .get("status")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|status| status.eq_ignore_ascii_case("completed"))
}

/// What GitHub calls one workflow run or check suite, off the field `path` names, or
/// `what` with its id where it names nothing — the name is for a reader, and a record
/// without one is still work in progress.
fn named(record: &serde_json::Value, path: &[&str], what: &str) -> String {
    path.iter()
        .try_fold(record, |value, field| value.get(field))
        .and_then(serde_json::Value::as_str)
        .filter(|name| !name.is_empty())
        .map_or_else(
            || {
                let id = record
                    .get("id")
                    .map_or_else(String::new, |id| format!(" {id}"));
                format!("{what}{id}")
            },
            str::to_owned,
        )
}

/// Whether a REST call failed because GitHub will not let this credential make it —
/// the 403 it answers a fine-grained token the endpoint's permission was not granted
/// to — rather than because the call went wrong.
fn refused_to_this_credential(error: &Error) -> bool {
    let Error::Invalid { reason } = error else {
        return false;
    };
    gh::Unanswered::of(error).is_none()
        && (reason.contains("(HTTP 403)") || reason.contains("Resource not accessible"))
}

/// The refusal for a credential that can read none of the host's check sources.
///
/// Both refusals, verbatim, and the permission that answers them — because the
/// thing an operator cannot tell from GitHub's own words is that one of these is
/// not a scope to widen: a fine-grained personal access token has no `Checks`
/// permission to grant, so the rollup is out of reach for that credential class
/// however it is scoped, and `Actions: Read` is what makes the other source work.
fn unreadable(repo: &str, cr: &ChangeRequest, rollup: &Error, actions: &Error) -> Error {
    invalid(format!(
        "neither of GitHub's check sources could be read for {}, so what its checks say is \
         unknown rather than empty. Its check rollup answered: {rollup}. Its Actions API \
         answered: {actions}. Grant this credential `Actions: Read` on {repo} to read the \
         repository's workflow checks — a fine-grained personal access token cannot read the \
         rollup at all, whatever it is scoped to, because GitHub offers no Checks permission for \
         one.",
        cr.url
    ))
}

/// A branch name a caller supplied, checked by the parser that decides branch names.
fn addressable_branch(value: &str, what: &str) -> Result<()> {
    if !git::is_valid_branch_name(value) {
        return Err(invalid(format!(
            "{what} {value:?} is a name git would not accept"
        )));
    }
    Ok(())
}

impl RemoteHost for GitHub {
    fn read_standing_comment(
        &self,
        change: &ChangeId,
        key: &str,
    ) -> Result<Option<crate::StandingComment>> {
        crate::standing_comment::github::show(&self.repo, change, key)
    }

    fn upsert_standing_comment(
        &self,
        change: &ChangeId,
        key: &str,
        body: &str,
        expected_head: Option<&str>,
    ) -> Result<crate::StandingCommentOutcome> {
        crate::standing_comment::github::upsert(&self.repo, change, key, body, expected_head)
    }

    fn authenticated_user(&self) -> Result<String> {
        let user = self.rest("user")?;
        let login = user
            .get("login")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned();
        if login.is_empty() {
            return Err(Error::Invalid {
                reason: "gh reported no authenticated user".to_owned(),
            });
        }
        Ok(login)
    }

    fn open_change(&self, req: ChangeSpec) -> Result<ChangeRequest> {
        addressable_branch(&req.head, "the head branch")?;
        addressable_branch(&req.base, "the base branch")?;
        // The publication rule the crate states, applied rather than restated —
        // and applied here as well as where a publication takes a request in, because
        // [`ChangeSpec`] is public and this trait is reachable directly. A reason no
        // publication could have carried must not open a change request the record
        // then cannot say anything readable about.
        if let Some(reason) = &req.draft {
            reason.checked()?;
        }
        let body = req.body.unwrap_or_default();
        let mut args = vec![
            "pr", "create", "--repo", &self.repo, "--head", &req.head, "--base", &req.base,
            "--title", &req.title, "--body", &body,
        ];
        // The whole of what the reason does at the host: it opens as a draft. Nothing
        // of the reason itself is written there — see `DraftReason`.
        if req.draft.is_some() || req.draft_awaiting_checks {
            args.push("--draft");
        }
        let raw = gh::invoke(&args)?;
        let url = raw
            .lines()
            .map(str::trim)
            .rfind(|line| line.starts_with("http"))
            .ok_or_else(|| invalid(format!("gh pr create printed no URL: {raw:?}")))?;
        let parsed = Url::parse(url)
            .map_err(|e| invalid(format!("gh pr create printed {url:?}, not a URL: {e}")))?;
        // The host numbers its change requests, and the number is the last segment
        // of the URL it printed. Anything else in that position is `gh` having
        // printed something other than a change request's URL, which is not an
        // identifier to go on addressing it by.
        let id = parsed
            .path_segments()
            .and_then(|mut segments| segments.next_back())
            .filter(|segment| !segment.is_empty() && segment.chars().all(|c| c.is_ascii_digit()))
            .ok_or_else(|| {
                invalid(format!(
                    "gh pr create printed {url:?}, which names no change"
                ))
            })?
            .to_owned();
        // The commit the new change request's checks will be reported against, which
        // `gh pr create` does not print — and, from the same read, its draft state,
        // which the publication asks next.
        let pull = self.pull(&id)?;
        self.listed.keep(
            &id,
            pull.get("draft").and_then(serde_json::Value::as_bool),
            None,
        );
        Ok(ChangeRequest {
            head_sha: pull_head(&pull)?,
            id: ChangeId(id),
            url: parsed,
            base: req.base,
        })
    }

    /// One REST listing of the open change requests from `head` into `base` — or, for a
    /// reader that goes on to ask whether one is a draft and what its checks say, one query
    /// that reads both with it.
    fn find_changes(&self, head: &str, base: &str) -> Result<Vec<ChangeRequest>> {
        addressable_branch(head, "the head branch")?;
        addressable_branch(base, "the base branch")?;
        if ONE_READ.get() && !matches!(consult(), Ok(Consult::Actions) | Err(_)) {
            if let Some(found) = self.find_with_checks(head, base) {
                return Ok(found);
            }
        }
        self.list_open(head, Some(base))
    }

    fn find_open_changes_from(&self, head: &str) -> Result<Vec<ChangeRequest>> {
        self.list_open(head, None)
    }

    /// GitHub's "List pull requests", closed ones, page after page until a page comes
    /// back short — keeping only those GitHub reports merged. A page that is not a
    /// list, or an entry missing what a change request is addressed by, refuses the
    /// whole read rather than answering with what the other pages said.
    fn find_merged_changes(&self, head: &str, base: &str) -> Result<Vec<ChangeRequest>> {
        addressable_branch(head, "the head branch")?;
        addressable_branch(base, "the base branch")?;
        let owner = self.repo.split('/').next().unwrap_or_default();
        let query = |value: &str| {
            url::form_urlencoded::byte_serialize(value.as_bytes()).collect::<String>()
        };
        let mut merged = Vec::new();
        for page in 1u32.. {
            let value = self.rest(&format!(
                "repos/{}/pulls?head={}&base={}&state=closed&per_page={PAGE}&page={page}",
                self.repo,
                query(&format!("{owner}:{head}")),
                query(base),
            ))?;
            let items = value.as_array().ok_or_else(|| {
                invalid(format!(
                    "GitHub listed closed change requests as {value}, not a list"
                ))
            })?;
            for item in items {
                // GitHub answers `merged_at` on every closed pull request: `null` where it
                // closed unmerged, and the moment it merged otherwise. Anything else is a
                // response this build cannot read, and refusing it is what keeps a
                // malformed answer from reading as "nothing merged".
                match item.get("merged_at") {
                    Some(serde_json::Value::Null) => continue,
                    Some(serde_json::Value::String(at))
                        if time::OffsetDateTime::parse(
                            at,
                            &time::format_description::well_known::Rfc3339,
                        )
                        .is_ok() => {}
                    other => {
                        return Err(invalid(format!(
                            "GitHub listed a closed change request whose merged_at is {}, \
                             neither null nor a time: {item}",
                            other.map_or_else(|| "missing".to_owned(), ToString::to_string)
                        )))
                    }
                }
                let url = item
                    .get("html_url")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let parsed = Url::parse(url).map_err(|e| {
                    invalid(format!(
                        "GitHub listed a merged change request at {url:?}, not a URL: {e}"
                    ))
                })?;
                let number = item
                    .get("number")
                    .and_then(serde_json::Value::as_u64)
                    .ok_or_else(|| {
                        invalid(format!(
                            "GitHub listed a merged change request with no number: {item}"
                        ))
                    })?
                    .to_string();
                merged.push(ChangeRequest {
                    id: ChangeId(number),
                    url: parsed,
                    head_sha: pull_head(item)?,
                    base: base.to_owned(),
                });
            }
            if items.len() < PAGE as usize {
                break;
            }
        }
        Ok(merged)
    }

    fn change_checks(&self, cr: &ChangeRequest) -> Result<ChangeChecks> {
        if let Some(read) = self.listed.take_checks(&cr.id.0) {
            return Ok(read);
        }
        let rollup = |checks| ChangeChecks {
            checks,
            sources: [CheckSource::StatusChecks].into_iter().collect(),
        };
        match consult()? {
            Consult::StatusChecks => self.rollup_checks(cr).map(rollup),
            Consult::Actions => self.actions_checks(cr),
            // The rollup first, because it is the complete answer and this build
            // cannot know what the credential is until it is refused. A refusal is
            // never read as "no checks": the fallback either produces an answer of
            // its own or both refusals are reported together.
            Consult::Either => match self.rollup_checks(cr) {
                Ok(checks) => Ok(rollup(checks)),
                Err(refused) if check_rollup_refused_for_pat(&refused) => self
                    .actions_checks(cr)
                    .map_err(|actions| unreadable(&self.repo, cr, &refused, &actions)),
                Err(refused) => Err(refused),
            },
        }
    }

    /// Store one check's log as an artifact, or refuse.
    ///
    /// A fetch that did not produce the log is an error and no artifact: an
    /// artifact reads as what the check printed, so one holding the reason there is
    /// none is a lie in the only record a consumer has. A caller that must not fail
    /// over a missing log declines to fail over this error, as [`crate::publish`]
    /// does.
    fn check_log(&self, cr: &ChangeRequest, check: &Check) -> Result<ArtifactId> {
        // The two are told apart, because they are two different things to whoever
        // reads the refusal: a name this build would not ask about is this build's
        // own doing and says so, while a host that would not produce the log is the
        // host's and quotes what it said. They used to arrive as one message
        // attributing both to the host, which is how a refusal this crate made read
        // as GitHub keeping its logs — and why it went unnoticed for as long as it
        // did. The kind stays `Invalid` for both, because the failure vocabulary is
        // fixed across the libraries that route on it; the message is where the
        // actor is named.
        matchable(&check.name, cr)?;
        let log = self.log_of(cr, check).map_err(|error| {
            // A request the host did not answer is said as one, so whoever waits on such
            // a request recognises it; every other failure is attributed here.
            if gh::Unanswered::of(&error).is_some() {
                return error;
            }
            invalid(format!(
                "the host could not produce a log for check {:?} on {}: {error}",
                check.name, cr.url
            ))
        })?;
        Ok(ArtifactId(stream::store_artifact("log", &log)?.id))
    }

    fn merge(&self, cr: &ChangeRequest, policy: MergePolicy) -> Result<MergeOutcome> {
        match policy {
            MergePolicy::LocalDirect | MergePolicy::ChangeOpen => Ok(MergeOutcome::Open),
            MergePolicy::ChangeAuto => {
                addressable(&cr.id.0, "change request id")?;
                addressable(&cr.head_sha.0, "change request head")?;
                // Conditional on the head: the host merges `head_sha` or nothing, so a
                // branch moved on the host since it was read is refused, not merged.
                gh::invoke(&[
                    "pr",
                    "merge",
                    &cr.id.0,
                    "--repo",
                    &self.repo,
                    "--squash",
                    "--auto",
                    "--match-head-commit",
                    &cr.head_sha.0,
                ])?;
                let view = self.merge_view(cr, MERGE_FIELDS)?;
                Ok(match merged_sha(&view, cr)? {
                    Some(sha) => MergeOutcome::Merged(sha),
                    None => MergeOutcome::Queued,
                })
            }
            MergePolicy::ChangeDirect => {
                addressable(&cr.id.0, "change request id")?;
                addressable(&cr.head_sha.0, "change request head")?;
                gh::invoke(&[
                    "pr",
                    "merge",
                    &cr.id.0,
                    "--repo",
                    &self.repo,
                    "--squash",
                    "--match-head-commit",
                    &cr.head_sha.0,
                ])?;
                let view = self.merge_view(cr, MERGE_FIELDS)?;
                match merged_sha(&view, cr)? {
                    Some(sha) => Ok(MergeOutcome::Merged(sha)),
                    None => Err(Error::GateFailed {
                        reason: format!(
                            "the host accepted the merge of {} but reports it unmerged",
                            cr.url
                        ),
                    }),
                }
            }
        }
    }

    fn ready_for_review(&self, cr: &ChangeRequest) -> Result<()> {
        addressable(&cr.id.0, "change request id")?;
        self.listed.forget(&cr.id.0);
        gh::invoke(&["pr", "ready", &cr.id.0, "--repo", &self.repo]).map(|_| ())
    }

    /// One `gh pr edit`, handing the body over as a file.
    ///
    /// A file rather than `--body`, because a body is prose of unbounded size and an
    /// argument vector is not where multi-line Markdown belongs: the same reason
    /// `onevcs publish` takes `--body-file`. The file is written under a scratch
    /// directory that goes when this returns, and `gh` reads it before then.
    fn describe_change(&self, cr: &ChangeRequest, title: Option<&str>, body: &str) -> Result<()> {
        addressable(&cr.id.0, "change request id")?;
        self.listed.forget(&cr.id.0);
        let scratch = tempfile::tempdir().map_err(|failure| {
            invalid(format!(
                "could not create a scratch directory to hand the body of {} to gh: {failure}",
                cr.url
            ))
        })?;
        let file = scratch.path().join("body.md");
        std::fs::write(&file, body).map_err(crate::error::at(
            "write the change request's body to",
            &file,
        ))?;
        let file = file.to_string_lossy().into_owned();
        let mut args = vec![
            "pr",
            "edit",
            &cr.id.0,
            "--repo",
            &self.repo,
            "--body-file",
            &file,
        ];
        if let Some(title) = title {
            args.extend(["--title", title]);
        }
        gh::invoke(&args).map(|_| ())
    }

    /// One REST read of the change request, reading the two fields a description is —
    /// or none, where the listing that found the change request already read them.
    ///
    /// The view asks the draft state beside them, and keeps it for the
    /// [`is_draft`](RemoteHost::is_draft) that a caller reporting the change asks next.
    ///
    /// A response missing either is refused rather than read as empty: "the change
    /// request has no body" and "the host would not say what the body is" are
    /// different facts, and a caller finishing a description off what it reads here
    /// would otherwise start from a blank the host never answered.
    fn change_description(&self, cr: &ChangeRequest) -> Result<Description> {
        addressable(&cr.id.0, "change request id")?;
        if let Some(listed) = self.listed.take_description(&cr.id.0) {
            return Ok(listed);
        }
        let view = self.pull(&cr.id.0)?;
        let read = |name: &str| match view.get(name) {
            // GitHub answers an empty body as null, which is a body with nothing in it;
            // a field that is not there at all is a host that would not say.
            Some(serde_json::Value::Null) if name == "body" => Ok(String::new()),
            other => other
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| {
                    invalid(format!(
                        "GitHub answered about {} without its {name}, so what the change \
                         request says cannot be read",
                        cr.url
                    ))
                }),
        };
        let description = Description {
            title: read("title")?,
            body: read("body")?,
        };
        self.listed.keep(
            &cr.id.0,
            view.get("draft").and_then(serde_json::Value::as_bool),
            None,
        );
        Ok(description)
    }

    /// One `gh api repos/{owner}/{name}`, reading the two fields GitHub states a
    /// repository's visibility in. `visibility` is `public`, `private` or `internal`,
    /// and an internal repository is private to everybody outside its organisation;
    /// an answer carrying neither field is refused rather than read as either.
    ///
    /// Asked with `--include`, so a request the host did not answer — rate limited,
    /// failing, or never reached — is told from one it refused. A refusal is the
    /// host's answer and is reported as one; an unanswered read is asked once more of
    /// GitHub's GraphQL API (`visibility_by_graphql`), and stays `gh::Unanswered`,
    /// carrying the limit and reset the REST response's headers name, only where that
    /// goes unanswered too.
    fn visibility(&self) -> Result<Visibility> {
        let path = format!("repos/{}", self.repo);
        let answer = gh::attempt(&["api", &path, "--include"])?;
        if answer.code != Some(0) {
            let api = "GitHub's REST API (GET /repos/{owner}/{repo})";
            return match gh::Unanswered::read(api, &answer) {
                Some(unanswered) => self.visibility_by_graphql(unanswered),
                None => Err(invalid(format!(
                    "gh api {path} failed: {}",
                    answer.detail()
                ))),
            };
        }
        let answer = gh::json(&gh::Response::read(&answer.stdout).body)?;
        match answer.get("visibility").and_then(serde_json::Value::as_str) {
            Some("public") => return Ok(Visibility::Public),
            Some("private" | "internal") => return Ok(Visibility::Private),
            _ => {}
        }
        match answer.get("private").and_then(serde_json::Value::as_bool) {
            Some(true) => Ok(Visibility::Private),
            Some(false) => Ok(Visibility::Public),
            None => Err(invalid(format!(
                "gh api answered about {} without its visibility",
                self.repo
            ))),
        }
    }

    /// One REST read of the change request, reading the one field the host decides a
    /// draft by — or none, where the read that found the change request or described
    /// it just now already answered it.
    ///
    /// A response that does not carry it is refused rather than read as "not a
    /// draft": what this decides is whether a change may be asked to merge, and
    /// "could not look" reported as "nothing is holding it" is the one answer that
    /// lands work somebody held back.
    fn is_draft(&self, cr: &ChangeRequest) -> Result<bool> {
        addressable(&cr.id.0, "change request id")?;
        if let Some(listed) = self.listed.take_draft(&cr.id.0) {
            return Ok(listed);
        }
        let view = self.pull(&cr.id.0)?;
        view.get("draft")
            .and_then(serde_json::Value::as_bool)
            .ok_or_else(|| {
                invalid(format!(
                    "GitHub answered about {} without saying whether it is a draft, so \
                     whether the host is holding it cannot be read",
                    cr.url
                ))
            })
    }

    /// One `gh pr view`, reading exactly the two fields a merge is decided from —
    /// the same read `merge` makes, through the same parser, so watching a change
    /// request and merging one cannot come to disagree about what merged means.
    fn merged_at(&self, cr: &ChangeRequest) -> Result<Option<Sha>> {
        merged_sha(&self.merge_view(cr, MERGE_FIELDS)?, cr)
    }

    /// One `gh pr view`, reading the two fields a merge is decided from and the head
    /// it was of — the read [`merged_at`](RemoteHost::merged_at) makes, through the same
    /// parser, with `headRefOid` beside it rather than in a second request.
    fn merged_head(&self, cr: &ChangeRequest) -> Result<Option<MergedChange>> {
        let view = self.merge_view(cr, MERGED_HEAD_FIELDS)?;
        let Some(commit) = merged_sha(&view, cr)? else {
            return Ok(None);
        };
        Ok(Some(MergedChange {
            commit,
            head: head_sha(&view)?,
        }))
    }

    /// One `gh pr view`, reading exactly the field GitHub records a merge's time in —
    /// the record of a landing, read once the change has merged, beside the closures
    /// `merge_view` reads over the same GraphQL API.
    ///
    /// `mergedAt` is null — or GitHub's zero time — on a change request that has not
    /// merged, and both read as `None`.
    fn merge_time(&self, cr: &ChangeRequest) -> Result<Option<String>> {
        addressable(&cr.id.0, "change request id")?;
        let raw = gh::invoke(&[
            "pr", "view", &cr.id.0, "--repo", &self.repo, "--json", "mergedAt",
        ])?;
        Ok(reported_time(&gh::json(&raw)?, "mergedAt"))
    }

    /// One REST read of the change request, reading the two fields GitHub decides a
    /// merge's mergeability by.
    ///
    /// `mergeable` is the answer — `true`, `false`, or `null` while GitHub has not
    /// computed it — and `mergeable_state` is quoted beside it, since `dirty` is how
    /// GitHub spells the same conflict there. A response that carries no `mergeable`,
    /// or a value GitHub has never answered, is refused rather than read as either: a
    /// conflict nobody reported ends a publication, and a mergeable change nobody
    /// reported hides one.
    fn mergeability(&self, cr: &ChangeRequest) -> Result<Mergeability> {
        addressable(&cr.id.0, "change request id")?;
        let view = self.pull(&cr.id.0)?;
        let status = view
            .get("mergeable_state")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("unreported");
        match view.get("mergeable") {
            Some(serde_json::Value::Bool(true)) => Ok(Mergeability::Mergeable),
            Some(serde_json::Value::Bool(false)) => Ok(Mergeability::Conflicting {
                reported: format!("mergeable: false, mergeable_state: {status}"),
            }),
            Some(serde_json::Value::Null) => Ok(Mergeability::Unknown),
            Some(other) => Err(invalid(format!(
                "GitHub reports {} as mergeable {other}, which is none of true, false or null, \
                 so whether it can merge cannot be read",
                cr.url
            ))),
            None => Err(invalid(format!(
                "GitHub answered about {} without saying whether it can merge, so whether it \
                 can merge cannot be read: {view}",
                cr.url
            ))),
        }
    }

    /// Two REST reads about the commit the caller names: the workflow runs on it, and
    /// its check suites.
    ///
    /// A run counts while its `status` is anything but `completed`; a suite counts
    /// while it is not `completed` **and** has at least one check run, because GitHub
    /// leaves an installed app's empty `queued` suite on every commit for ever. A
    /// credential refused the suites answers from the runs alone, saying so with
    /// `complete: false`; one refused both reads is the runs' refusal.
    ///
    /// The commit asked about is the caller's — a watch names the one it pushed — and
    /// the commit answered about is read off the records GitHub returned, so a host
    /// whose records name another commit says so rather than having this build's
    /// question stamped onto its answer. Reading the change request's head first
    /// would cost a third request on every read and decide nothing these two do not.
    fn head_activity(&self, cr: &ChangeRequest) -> Result<HeadActivity> {
        let sha = commit(&cr.head_sha)?;
        let runs = self.api(&format!(
            "repos/{}/actions/runs?head_sha={sha}&per_page={PAGE}",
            self.repo
        ))?;
        let mut answered: Option<Sha> = None;
        let mut in_progress = Vec::new();
        let mut about = |record: &serde_json::Value| -> Result<()> {
            if let Some(head) = reported_sha(record, "head_sha")? {
                if answered.as_ref().is_some_and(|seen| *seen != head) {
                    return Err(invalid(format!(
                        "GitHub answered about the work on {sha} with records naming two \
                         commits, {} and {}, so which one is running cannot be told",
                        answered.as_ref().map_or("", |seen| seen.0.as_str()),
                        head.0
                    )));
                }
                answered = Some(head);
            }
            Ok(())
        };
        for run in listed(&runs, "workflow_runs", &format!("the commit {sha}"))? {
            about(run)?;
            if !is_completed(run) {
                in_progress.push(named(run, &["name"], "workflow run"));
            }
        }
        let suites = gh::invoke(&[
            "api",
            &format!(
                "repos/{}/commits/{sha}/check-suites?per_page={PAGE}",
                self.repo
            ),
        ]);
        let complete = match suites {
            Ok(raw) => {
                let suites = gh::json(&raw)?;
                for suite in listed(&suites, "check_suites", &format!("the commit {sha}"))? {
                    about(suite)?;
                    let runs = suite
                        .get("latest_check_runs_count")
                        .and_then(serde_json::Value::as_u64)
                        .ok_or_else(|| {
                            invalid(format!(
                                "GitHub reported a check suite on {sha} without saying how many \
                                 check runs it has: {suite}"
                            ))
                        })?;
                    if runs > 0 && !is_completed(suite) {
                        in_progress.push(named(suite, &["app", "name"], "check suite"));
                    }
                }
                true
            }
            Err(refused) if refused_to_this_credential(&refused) => false,
            Err(other) => return Err(other),
        };
        Ok(HeadActivity {
            head: answered.unwrap_or_else(|| Sha(sha.to_owned())),
            in_progress,
            complete,
        })
    }

    /// Two REST reads, each made once per operation however often it is asked: the
    /// workflow run the check is a job of, for the workflow file it ran from, and that
    /// file at the head commit, whose `on:` answers.
    fn reruns_on_ready(&self, cr: &ChangeRequest, check: &Check) -> Result<bool> {
        let sha = commit(&cr.head_sha)?;
        let name = self.workflow_behind(cr, check)?.ok_or_else(|| {
            invalid(format!(
                "the host names no GitHub Actions run of {} behind it",
                self.repo
            ))
        })?;
        let text = self.fixed(&format!("{name} at {sha}"), || {
            self.workflow_file(&name, sha)
        })?;
        let path = format!(".github/workflows/{name}");
        let workflow: serde_json::Value = crate::yaml::from_str(&text)
            .map_err(|unread| invalid(format!("{path} is not a workflow file: {unread}")))?;
        workflow
            .get("on")
            .and_then(runs_on_ready_for_review)
            .ok_or_else(|| invalid(format!("which events {path} runs on could not be read")))
    }

    fn same_workflow(
        &self,
        cr: &ChangeRequest,
        one: &Check,
        other: &Check,
    ) -> Result<Option<bool>> {
        let Some(own) = self.workflow_behind(cr, one)? else {
            return Ok(None);
        };
        Ok(self
            .workflow_behind(cr, other)?
            .map(|workflow| workflow == own))
    }

    /// One GraphQL query document, paged — see `review::github`.
    fn review_comments(&self, change: &ChangeId, since: Option<&ReadMarker>) -> Result<ReviewRead> {
        review::github::read(&self.repo, change, since)
    }

    /// One REST request — see `review::github`.
    fn reply_to_comment(
        &self,
        change: &ChangeId,
        comment: &CommentId,
        body: &str,
        _key: &str,
    ) -> Result<PostedReply> {
        review::github::reply(&self.repo, change, comment, body)
    }

    /// One aliased GraphQL query per 50 change requests — see `standings::github`.
    fn change_standings(&self, root: &str, changes: &[ChangeId]) -> Result<ChangeStandings> {
        standings::github::read(&self.repo, root, changes)
    }

    /// The standings read's own query, one per 50 change requests — see
    /// `standings::github`.
    fn follow_checks(&self, changes: &[(ChangeId, Sha)]) -> Result<FollowedChecks> {
        standings::github::follow(&self.repo, changes)
    }

    /// One aliased GraphQL query per 150 change requests — see `standings::github`.
    fn review_standings(
        &self,
        root: &str,
        changes: &[(ChangeId, Option<ReadMarker>)],
    ) -> Result<ReviewStandings> {
        standings::github::read_with_reviews(&self.repo, root, changes)
    }

    /// One REST request — see `standings::github`.
    fn retarget_change(
        &self,
        change: &ChangeId,
        base: &str,
        body: Option<&str>,
    ) -> Result<ReadCost> {
        standings::github::retarget(&self.repo, change, base, body)
    }

    /// One REST request — see `standings::github`.
    fn reopen_change(&self, change: &ChangeId) -> Result<ReadCost> {
        standings::github::reopen(&self.repo, change)
    }

    /// Two REST requests, the comment and then the close — see `standings::github`.
    fn close_change(&self, change: &ChangeId, comment: &str) -> Result<ReadCost> {
        standings::github::close(&self.repo, change, comment)
    }

    fn required_checks_on(&self, base: &str) -> Result<RequiredChecks> {
        self.required_by(base)
    }

    fn requires_up_to_date(&self, base: &str) -> Result<bool> {
        // The two sources `required_checks_on` reads, in the same order and with the
        // same weight: either one requiring it is the answer, and "neither does" is an
        // answer only once both were read.
        if self.ruled_up_to_date(base)? {
            return Ok(true);
        }
        match self.classic_up_to_date(base)? {
            Ok(strict) => Ok(strict),
            Err(refusal) => Err(invalid(format!(
                "whether {}'s {base:?} requires an up-to-date branch could not be read from \
                 classic branch protection: {refusal}",
                self.repo
            ))),
        }
    }

    /// One GraphQL query, reading the one field GitHub decides it by:
    /// `repository.autoMergeAllowed`. `gh repo view --json` has no such field — gh 2.96.0
    /// and 2.100.0 refuse it while parsing their arguments — so it is asked of GitHub's
    /// GraphQL API directly. A `gh::Unanswered` is left exactly as `gh::invoke` spelled
    /// it, since that spelling is how `crate::patience` recognises a rate limit to wait
    /// out; any other failure is reported as this read failing, never as the repository
    /// saying no.
    fn allows_auto_merge(&self) -> Result<bool> {
        let read = format!(
            "GitHub's GraphQL read of repository.autoMergeAllowed for {}",
            self.repo
        );
        let (owner, name) = self
            .repo
            .split_once('/')
            .ok_or_else(|| invalid(format!("{:?} does not name one repository", self.repo)))?;
        let answered = gh::invoke(&[
            "api",
            "graphql",
            "-f",
            &format!("query={AUTO_MERGE_ALLOWED}"),
            "-f",
            &format!("owner={owner}"),
            "-f",
            &format!("name={name}"),
        ])
        .and_then(|raw| gh::json(&raw))
        .map_err(|failed| match failed {
            Error::Invalid { reason } if gh::Unanswered::of(&failed).is_none() => {
                invalid(format!("{read} failed: {reason}"))
            }
            other => other,
        })?;
        answered
            .pointer("/data/repository/autoMergeAllowed")
            .and_then(serde_json::Value::as_bool)
            .ok_or_else(|| {
                invalid(format!(
                    "{read} answered without saying whether it allows auto-merge: {answered}"
                ))
            })
    }
}

/// Recorded against GitHub as `tests/fixtures/graphql-recordings/printobserver-auto-merge-allowed`,
/// which the substituted host's answer is held to.
const AUTO_MERGE_ALLOWED: &str = "query($owner: String!, $name: String!) { \
repository(owner: $owner, name: $name) { autoMergeAllowed } }";

/// A repository's visibility as GitHub's GraphQL API states it: `PUBLIC`, `PRIVATE` or
/// `INTERNAL`. Recorded against GitHub as
/// `tests/fixtures/graphql-recordings/printobserver-visibility`, beside the enum's values.
const REPOSITORY_VISIBILITY: &str = "query($owner: String!, $name: String!) { \
repository(owner: $owner, name: $name) { visibility } }";

/// The same refusal from the rulesets read, which is addressed to a base branch and
/// names whatever asked about it — a change request's URL, or an identity.
fn unsaid_about(about: &str, detail: &str) -> Error {
    invalid(format!(
        "the repository's rulesets answered about {about} with {detail}, so a check they \
         reported does not say whether it blocks the merge"
    ))
}

/// One check run on the head, required to say what it is.
///
/// Defaulting a missing field here is what would let a host that answered
/// partially be read as a green check — the one shape that must never be inferred.
/// Whether the check *blocks* is not in this entry at all: it comes from
/// [`GitHub::required_by`], which refuses a host that will not say.
fn check_run(
    entry: &serde_json::Value,
    cr: &ChangeRequest,
    required: &BTreeSet<String>,
) -> Result<Check> {
    let field = |name: &str| -> Result<&str> {
        entry
            .get(name)
            .and_then(|value| value.as_str())
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                invalid(format!(
                    "GitHub returned a check run on {} with no {name}: {entry}",
                    cr.url
                ))
            })
    };
    let name = field("name")?.to_owned();
    // The commit the run's own record names, or none where it names none: what the host
    // says the run is about is the host's answer, and a build that stamped its question
    // onto it could not tell a host that disagreed — nor one that would not say.
    let about = reported_sha(entry, "head_sha")?;
    Ok(Check {
        required: required.contains(&name),
        name,
        status: field("status")?.to_ascii_lowercase(),
        // Genuinely absent while a check is still running, which is the one thing
        // the host cannot yet know.
        conclusion: entry
            .get("conclusion")
            .and_then(|value| value.as_str())
            .filter(|value| !value.is_empty())
            .map(str::to_ascii_lowercase),
        head: about,
        url: reported_url(entry, "details_url").or_else(|| reported_url(entry, "html_url")),
        started_at: reported_time(entry, "started_at"),
        completed_at: reported_time(entry, "completed_at"),
    })
}

/// One commit status on the head, read as the check it stands for.
///
/// A commit status has one `state` where a check run has a status and a conclusion:
/// `pending` is a check still running, and `success`, `failure` and `error` are a
/// completed one concluding that way — so an `error` is red, as every conclusion
/// `Check::state` does not name is. A state none of those four is refused rather than
/// guessed at: reading an unknown one as either would wave a merge through or hold one
/// for ever. It is named by its `context`, which is what branch protection requires it
/// by, and its start is when the integration posted it — a status posted again after a
/// lift is a new one.
fn status_context(
    entry: &serde_json::Value,
    cr: &ChangeRequest,
    required: &BTreeSet<String>,
    head: Option<&Sha>,
) -> Result<Check> {
    let named = |name: &str| {
        entry
            .get(name)
            .and_then(|value| value.as_str())
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                invalid(format!(
                    "GitHub returned a commit status on {} with no {name}: {entry}",
                    cr.url
                ))
            })
    };
    let name = named("context")?.to_owned();
    let state = named("state")?;
    let (status, conclusion) = match state.to_ascii_lowercase().as_str() {
        "pending" => ("pending", None),
        "success" => ("completed", Some("success")),
        "failure" => ("completed", Some("failure")),
        "error" => ("completed", Some("error")),
        _ => {
            return Err(invalid(format!(
                "GitHub reports commit status {name:?} on {} as {state:?}, which is none of \
                 pending, success, failure or error, so where it stands cannot be read",
                cr.url
            )))
        }
    };
    Ok(Check {
        required: required.contains(&name),
        name,
        status: status.to_owned(),
        conclusion: conclusion.map(str::to_owned),
        head: head.cloned(),
        url: reported_url(entry, "target_url"),
        started_at: reported_time(entry, "created_at"),
        completed_at: None,
    })
}

/// When a host response says a run started — or completed, or a change merged — or
/// `None` where it did not say.
///
/// GitHub answers a run that is queued and has not started with the zero time rather
/// than with nothing, and that is read as nothing: a start every queued run shares is
/// no run's identity, and a time every unfinished thing shares is no time at all.
pub(crate) fn reported_time(entry: &serde_json::Value, field: &str) -> Option<String> {
    entry
        .get(field)
        .and_then(|value| value.as_str())
        .filter(|value| !value.is_empty() && !value.starts_with("0001-01-01"))
        .map(str::to_owned)
}

/// The field GitHub answers the issues a change request closes in.
const CLOSES_FIELD: &str = "closingIssuesReferences";

/// What [`merged_sha`] reads, which is what a merge asks `gh pr view` for — with the
/// issues the change request closes, which the record of the merge reports.
const MERGE_FIELDS: &str = "state,mergeCommit,closingIssuesReferences";

/// What [`GitHub`]'s `merged_head` reads: [`MERGE_FIELDS`] and the head it merged.
const MERGED_HEAD_FIELDS: &str = "state,mergeCommit,headRefOid,closingIssuesReferences";

/// The commit a merged change request landed as, or `None` while it is still open.
///
/// A host reporting `MERGED` without naming the commit is answering wrongly rather
/// than answering "not yet": the commit is the whole evidence that the change
/// reached its base, and reporting a merge with no SHA is the one thing that must
/// not be passed through.
fn merged_sha(view: &serde_json::Value, cr: &ChangeRequest) -> Result<Option<Sha>> {
    let state = view
        .get("state")
        .and_then(|value| value.as_str())
        .ok_or_else(|| invalid(format!("gh pr view returned no state for {}", cr.url)))?;
    if !state.eq_ignore_ascii_case("merged") {
        return Ok(None);
    }
    view.get("mergeCommit")
        .and_then(|commit| commit.get("oid"))
        .and_then(|value| value.as_str())
        .filter(|value| !value.is_empty())
        .map(|sha| Some(Sha(sha.to_owned())))
        .ok_or_else(|| {
            invalid(format!(
                "gh pr view reports {} merged without naming the commit it merged as",
                cr.url
            ))
        })
}

/// The commit a change request is at, as GitHub's REST API reports a pull request:
/// `head.sha`, held to the shape of a commit like every other one read off this host.
fn pull_head(pull: &serde_json::Value) -> Result<Sha> {
    let sha = pull
        .get("head")
        .and_then(|head| head.get("sha"))
        .and_then(serde_json::Value::as_str)
        .filter(|sha| !sha.is_empty())
        .ok_or_else(|| {
            invalid(format!(
                "GitHub returned a change request with no head: {pull}"
            ))
        })?;
    if !is_commit_hash(sha) {
        return Err(invalid(format!(
            "GitHub reports a change request's head as {sha:?}, which is not a commit"
        )));
    }
    Ok(Sha(sha.to_owned()))
}

/// The commit a change request's checks are reported against.
fn head_sha(view: &serde_json::Value) -> Result<Sha> {
    view.get("headRefOid")
        .and_then(|value| value.as_str())
        .filter(|value| !value.is_empty())
        .map(|sha| Sha(sha.to_owned()))
        .ok_or_else(|| invalid(format!("gh returned a change request with no head: {view}")))
}
