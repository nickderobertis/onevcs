//! Publication: verifying a branch and landing it under its repository's policy.
//!
//! One path, two endings. `local-direct` builds the branch-to-base squash in a
//! **detached scratch worktree** and pushes that exact tree, so the registered
//! publication checkout is never worked in and only ever fast-forwarded. Every
//! `change-*` policy pushes the branch, opens (or adopts) a change request, and
//! then differs only in what it asks the host to do with it.
//!
//! Everything automated goes through the FIFO merge queue keyed by the publication
//! checkout's git common directory, which is the one thing every worktree and alias
//! of an identity shares.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::closing::Closing;
use crate::error::{Error, Result};
use crate::event::{EventKind, Phase};
use crate::gate_run::{self, Gate, Moment};
use url::Url;

use std::collections::{BTreeMap, BTreeSet};

use crate::boundary::TermScope;
use crate::host::{
    ChangeRequest, ChangeSpec, Check, CheckState, Execution, Hosting, MergeOutcome, Mergeability,
    RemoteHost, Sha,
};
use crate::releases::TargetName;
use crate::rules::{MergePolicy, Policy};
use crate::session::{Lifecycle, Provenance, SessionToken};
use crate::standings::ChecksVerdict;
use crate::store::Resolution;
use crate::stream::{self, Stream};
use crate::workspace::{object, Ref};
use crate::{
    gh, git, guidance, home, ids, lock, merge_path, policy, provenance, queue, store, vcs,
    workspace,
};

/// How many times a base that moved under a publication is re-merged before the
/// attempt is abandoned. Bounded, because a base advancing on every retry is a
/// conflict that resolving again will not settle.
pub const SYNC_ATTEMPTS: usize = 3;

/// What one publication was asked for beyond the session it publishes.
///
/// The options `onevcs publish` takes, and nothing else: everything else about a
/// publication comes from the session and from the repository's rules.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishRequest {
    /// A per-run policy. It may narrow the repository's but never widen it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<MergePolicy>,
    /// An explicit title, which replaces the subject synthesized from the branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<Subject>,
    /// The body the change request is opened with, verbatim.
    ///
    /// Absent opens it with no body at all. Nothing here composes one: every
    /// change request this crate opened used to carry the same three lines — the
    /// branch's own subject echoed back under `## What`, and `Published by
    /// onevcs.` under `## Why` — which told a reviewer nothing the title had not.
    /// Unvalidated, because a body is prose and a host places no shape on it; a
    /// title is a [`Subject`] for the opposite reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// Open the change request as a **draft**, and why it is not ready.
    ///
    /// Absent is a publication giving no reason, which takes the draft lifecycle: its
    /// change request opens as a draft while the required checks run and is lifted or
    /// kept for review on their verdict — or opens ready, where the rules file says
    /// `drafts: {disabled: true}`. Present is one of two things, and the reason
    /// says which: a change whose work is as far along as it can go while something
    /// outside this repository has not happened yet, or a change the session that
    /// opened it is still making. The reason travels with it, because a draft
    /// nobody can read the reason for is a change request nobody knows how to
    /// finish.
    ///
    /// A draft is unmergeable in that state, and this crate keeps it so: nothing
    /// merges it, arms the host's own merge on it, or advances a base from it while
    /// the draft stands, under any `drafts:` setting. A later publication of the same
    /// branch carrying **no** `DraftReason` adopts it as awaiting its checks and lifts
    /// it only on their verdict, or keeps it for review; `onevcs change ready` lifts it
    /// at once, for a session that wants its draft lifted without landing anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<DraftReason>,
    /// Which private repositories the public boundary check derives its terms from,
    /// should the destination be public. Unset is every registered private one.
    #[serde(default, skip_serializing_if = "TermScope::is_registry")]
    pub term_scope: TermScope,
    /// Push into the draft [`adopt`](PublishRequest::adopt) names and stop there:
    /// no host call at all — no lookup, no description write, no check watch, no
    /// lift — ending [`PublishOutcome::ChangeReviewDraftUnchecked`]. Its checks' verdict
    /// is read later, through [`change_standings`](crate::change_standings) or
    /// [`review_standings`](crate::review_standings).
    ///
    /// Only for a change request held for review — a `change-open` identity whose
    /// approvals are required — and only with `adopt`; refused otherwise, with nothing
    /// pushed. Defaulted and omitted when false, so a request written before it reads
    /// and writes as it did.
    // llmlint: ignore[invalid_states_unrepresentable] the landings amendment in
    // `docs/contract.md` fixes this field and `adopt` verbatim as `bool` and
    // `Option<Url>` on a struct consumers build with literals — a sum type would change
    // the agreed surface. Every combination they can spell that is not a deferred
    // publication is refused by name in `deferred`, before anything is pushed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub defer_checks: bool,
    /// The change request a [`defer_checks`](PublishRequest::defer_checks) publication
    /// pushes into, which is never looked up on the host: its head branch is read from
    /// this host's own newest record of it — a standings read that saw its head, or the
    /// `change-opened` a publication wrote — and must be the session's branch.
    // llmlint: ignore[invalid_states_unrepresentable] fixed verbatim by the landings
    // amendment beside `defer_checks`; `deferred` refuses `adopt` without it by name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adopt: Option<Url>,
}

/// Why a change request is a draft, in the shape a machine reads it.
///
/// A draft is a change request that must not land yet, and there are two reasons one
/// is held. A change that has gone as far as it can and stopped short of the one step
/// that would make something temporary permanent — a dependency pinned to a branch
/// rather than to a release — is [`AwaitingRelease`](DraftReason::AwaitingRelease),
/// and what it is waiting for is the whole of the reason: which repository, which of
/// that repository's release targets, and the reference the change is pinned to in
/// the meantime. A change whose work is *still being made* — evidence gathered, a
/// description started — is [`Held`](DraftReason::Held) by the session that opened
/// it, and the one line a person reads is the whole of that reason. The `kind` tag
/// is what a consumer routes on; `because` is the same fact as a sentence, for
/// whoever reads it rather than routes on it.
///
/// It is recorded on the session's own event stream — the publication record — and
/// nowhere else. **Nothing is written into the change request's body**, under a
/// marker heading or anywhere: a body is prose a reviewer reads and a drafting
/// caller may rewrite, and deciding a control action from it would turn an editorial
/// act into one. The cost of that is carried openly: somebody looking at the draft
/// change request without access to this host sees that it **is** a draft and not
/// why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum DraftReason {
    /// A change pinned to a dependency's branch until that dependency releases —
    /// what a fast-adoption publication carries.
    AwaitingRelease {
        /// The repository identity whose release is awaited, as the registry keys one.
        ///
        /// A `String` rather than a newtype because an identity key is one everywhere
        /// this crate spells one — `Identity::origin`, `Recoverable::identity`, the
        /// registry document's own map key — so a narrower type here would disagree
        /// with every type it is compared against. What must not be representable is
        /// a value that renders as something *other* than itself in a refusal or an
        /// event payload, and `checked` refuses exactly that at every boundary one
        /// arrives at.
        // llmlint: ignore[invalid_states_unrepresentable] the doc above: the key's own type, checked.
        awaiting: String,
        /// Which release target of it is awaited.
        target: TargetName,
        /// The reference this change is pinned to until that release arrives — the
        /// branch of the awaited repository the pin names.
        ///
        /// A `String` for the reason `awaiting` above is, and one more of its own:
        /// this is the *awaited* repository's branch name rather than one this
        /// repository's git could be asked about, so the parser that would decide it
        /// is not this host's. `checked` refuses the values that would render as
        /// something else.
        // llmlint: ignore[invalid_states_unrepresentable] the doc above: another host's name, checked.
        reference: String,
        /// One line a person reads, saying why the change is not ready.
        ///
        /// Prose, so there is nothing for a type to narrow. The one shape that matters
        /// is where it lands — a single rendered line — and `checked` is what holds it
        /// to that.
        // llmlint: ignore[invalid_states_unrepresentable] the doc above: prose, checked where it lands.
        because: String,
    },
    /// A change request the session that opened it is holding open as a draft while
    /// its work is still being made: evidence gathered, description started. Lifted
    /// by `onevcs change ready`, or taken by a later publication of the same session
    /// carrying no reason into the draft lifecycle — which keeps it a draft when green
    /// on a `change-open` identity whose approvals are required.
    Held {
        /// One line a person reads, saying why the session is holding it. Prose,
        /// held to the one line it is printed on by `checked`, as the line above is.
        // llmlint: ignore[invalid_states_unrepresentable] the doc above: prose, checked where it lands.
        because: String,
    },
}

impl DraftReason {
    /// The rule a publication holds a reason to, or the refusal that this is not one.
    ///
    /// Every field here is printed: into a refusal, into an event payload a consumer
    /// reads back, and — through `--draft` — at a host. So the check is the one that
    /// decides whether a value renders as itself: nothing empty, and nothing carrying
    /// a control character, which is what turns one line of a record into two.
    ///
    /// Public for the reason [`MergePolicy::narrow`] and [`FailureKind::of`] are: it
    /// belongs to publication rather than to any one implementation of it, so a
    /// supplied [`Vcs`](crate::Vcs) applies *this* rule at its own boundary rather
    /// than a restatement of it that could accept what the real one refuses. It is a
    /// method rather than a conversion because the contract fixes the fields as
    /// public and settable, so there is no constructor for a check to live in.
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] naming the field that would not render as itself.
    pub fn checked(&self) -> Result<()> {
        let printed: Vec<(&str, &String)> = match self {
            DraftReason::AwaitingRelease {
                awaiting,
                reference,
                because,
                ..
            } => vec![
                ("the repository whose release is awaited", awaiting),
                ("the reference the change is pinned to", reference),
                ("the reason the change is not ready", because),
            ],
            DraftReason::Held { because } => {
                vec![("the reason the session is holding the change", because)]
            }
        };
        for (what, value) in printed {
            if value.is_empty() {
                return Err(crate::error::invalid(format!(
                    "a draft change request must say {what}, and this one names none: a draft \
                     whose reason cannot be read is a change request nobody knows how to finish"
                )));
            }
            if value.chars().any(char::is_control) {
                return Err(crate::error::invalid(format!(
                    "{what} is {value:?}, which carries a control character: every field of a \
                     draft's reason is printed on one line, in a refusal and in the publication \
                     record, and a value that renders as something other than itself is not one"
                )));
            }
        }
        Ok(())
    }

    /// The one line a person reads, whichever kind of reason this is.
    pub(crate) fn because(&self) -> &str {
        match self {
            DraftReason::AwaitingRelease { because, .. } | DraftReason::Held { because } => because,
        }
    }

    /// The word the `kind` tag travels as: `awaiting-release` or `held`.
    ///
    /// Read off the serialized form rather than restated, so a rendering cannot
    /// spell a kind the record does not.
    pub(crate) fn kind(&self) -> String {
        self.fields()["kind"]
            .as_str()
            .expect("a tagged enum serializes its kind as a string")
            .to_owned()
    }

    /// The reason as the fields an event payload and a refusal both name it by:
    /// the `kind` tag and every field of that kind, which is exactly the serialized
    /// form.
    fn fields(&self) -> serde_json::Value {
        serde_json::to_value(self).expect("a draft reason serializes: strings and a name")
    }

    /// The reason as a refusal spells what was asked for — "a draft awaiting … " or
    /// "a draft held by the session that opened it" — so the two refusals a draft
    /// can meet name the same thing the same way whichever kind of reason it was.
    pub(crate) fn asked_for(&self) -> String {
        match self {
            DraftReason::AwaitingRelease {
                awaiting, target, ..
            } => format!("a draft awaiting {awaiting} {target}"),
            DraftReason::Held { because } => {
                format!("a draft held by the session that opened it ({because})")
            }
        }
    }
}

/// A title that can be the subject of the commit a publication lands.
///
/// The check is in the conversion, for the reason every other validated name in
/// this crate has one there: a publication commits the session's work and merges
/// its base before it composes a message, so a title rejected where the message is
/// composed is rejected *after* those. A [`PublishRequest`] carrying an unusable
/// title is therefore unrepresentable rather than representable-and-refused-later
/// — and a caller embedding this crate meets the refusal where it built the
/// request, not after a commit it cannot undo.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Subject(String);

/// The title itself, quoted — never the wrapper. A refusal that names one writes
/// it with `{:?}`, and a derived `Debug` would spell it `Subject("feat: …")` at
/// the operator rather than the title they typed.
impl std::fmt::Debug for Subject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&self.0, f)
    }
}

impl TryFrom<String> for Subject {
    type Error = String;

    fn try_from(value: String) -> std::result::Result<Self, String> {
        provenance::checked_subject(&value).map(Subject)
    }
}

/// So a title arriving on a command line is checked by the same conversion a title
/// arriving through the library is.
impl std::str::FromStr for Subject {
    type Err = String;

    fn from_str(value: &str) -> std::result::Result<Self, String> {
        Subject::try_from(value.to_owned())
    }
}

impl From<Subject> for String {
    fn from(subject: Subject) -> Self {
        subject.0
    }
}

impl std::ops::Deref for Subject {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for Subject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// What one publication did.
///
/// The value `onevcs publish` renders and a caller embedding this crate branches
/// on. Every ending is a case of [`PublishOutcome`] rather than a sentence to
/// match on, because the sentence is what a consumer read wrongly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Publication {
    /// The session that was published.
    pub session: SessionToken,
    /// The branch that carried the change.
    // llmlint: ignore[invalid_states_unrepresentable] this is the session's own branch,
    // and the contract declares that field verbatim as `pub branch: String` on `Session`;
    // spelling it as a validated ref here would disagree with the type the contract fixes
    // and add a public item it does not name. The validated `workspace::Ref` is what the
    // publication path carries internally, and every value written here is one — it is
    // `record.branch`, which git's own parser accepted before the session was opened.
    pub branch: String,
    /// The policy it was published under, after the repository's rules and any
    /// per-run narrowing have both had their say.
    pub policy: MergePolicy,
    /// What happened.
    pub outcome: PublishOutcome,
}

/// How a publication ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PublishOutcome {
    /// The change reached its base, at this commit.
    Merged(Sha),
    /// A change request is open, which the policy asked for.
    ChangeOpen(Url),
    /// A change request is open **as a draft**, carrying the reason it is not ready.
    ///
    /// Its own case rather than a shade of [`ChangeOpen`](PublishOutcome::ChangeOpen),
    /// deliberately: the two differ in the one thing a caller acts on — whether this
    /// change can land — and folding them together would make every exhaustive match
    /// on this enum go on compiling while meaning something else.
    ChangeDraft(Url),
    /// A change request whose required checks came back green, kept **as a draft**
    /// for its own user's review: what the draft lifecycle ends in under `change-open`
    /// with approvals required.
    ///
    /// Its own case rather than a shade of [`ChangeDraft`](PublishOutcome::ChangeDraft)
    /// or [`ChangeOpen`](PublishOutcome::ChangeOpen), for the reason `ChangeDraft` is
    /// one: a consumer acts on the difference. This work is done — green, and waiting
    /// for the person who dispatched it — while a `ChangeDraft` is held back by a
    /// reason, and a `ChangeOpen` is already asking the team for review.
    ChangeReviewDraft(Url),
    /// The branch was pushed into a draft held for review **without its checks being
    /// read**: what a [`defer_checks`](PublishRequest::defer_checks) publication ends
    /// in, having asked the host nothing.
    ///
    /// Its own case rather than a [`ChangeReviewDraft`](PublishOutcome::ChangeReviewDraft),
    /// because that case says the checks came back green and this one says nothing
    /// about them: their verdict is read later, through
    /// [`change_standings`](crate::change_standings).
    ChangeReviewDraftUnchecked(Url),
    /// The host queued the merge and will land it once its checks pass.
    Queued(Url),
    /// The branch had nothing the base did not already carry.
    NothingToPublish,
    /// The change did not land, and this is why.
    ///
    /// A case rather than an `Err`, in exactly the places the CLI reports a
    /// non-zero exit rather than a refusal — so the two surfaces cannot disagree
    /// about which failures are which.
    Failed {
        /// Which failure it is, which is what a caller branches on.
        kind: FailureKind,
        /// The failure as it reads, which is what the CLI writes to stderr.
        reason: String,
        /// What became of the branch. The work is the only record of itself, so
        /// whether it outlived the session is the first thing a caller asks.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retained: Option<Retention>,
        /// The host's own merge, left armed on the change request, where the wait for
        /// its checks elapsed with none of them red: set only with
        /// [`FailureKind::ChecksUnsettled`], and then the change lands on the host's
        /// clock once its required checks pass, with nobody publishing it again.
        // llmlint: ignore[invalid_states_unrepresentable] `docs/contract.md` fixes this
        // field verbatim as an optional `armed` on `Failed`, beside `retained`, and
        // onepipeline compiles against that shape — splitting the case would change the
        // agreed surface. The one place that sets it, the elapsed wait's arming, sets
        // it with `ChecksUnsettled`; every other path passes it through unchanged.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        armed: Option<ArmedMerge>,
    },
}

/// A change request whose merge a publication left armed when its wait for the checks
/// elapsed: the host merges it once every required check passes, and refuses to while
/// any is red.
///
/// What a caller routing a `checks-unsettled` reads to tell work that will land by
/// itself from work nothing is carrying any further. A later publication of the same
/// session at the same head watches the same change request again rather than opening
/// a second one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArmedMerge {
    /// The change request armed to merge.
    pub change: Url,
    /// The head commit it was armed at.
    // llmlint: ignore[invalid_states_unrepresentable] the contract fixes this field as
    // `pub head: String`; every value written here is the commit the publication pushed,
    // which git's own parser produced.
    pub head: String,
}

impl PublishOutcome {
    /// How the publication is reported to a human.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            PublishOutcome::Merged(sha) => format!("merged at {}", sha.0),
            PublishOutcome::ChangeOpen(url) => format!("change request open at {url}"),
            PublishOutcome::ChangeDraft(url) => {
                format!(
                    "change request open as a draft at {url}, which cannot land while it is one"
                )
            }
            PublishOutcome::ChangeReviewDraft(url) => format!(
                "change request's checks are green at {url}, and it is kept as a draft for its \
                 user's review"
            ),
            PublishOutcome::ChangeReviewDraftUnchecked(url) => format!(
                "pushed into the draft at {url}, kept for its user's review; its checks were \
                 not read"
            ),
            PublishOutcome::Queued(url) => format!("merge queued for {url}"),
            PublishOutcome::NothingToPublish => {
                "nothing to publish: the base already carries this branch's content".to_owned()
            }
            PublishOutcome::Failed { reason, .. } => reason.clone(),
        }
    }
}

/// Which failure ended a publication, and therefore which exit code says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FailureKind {
    /// A publication was refused by something that judged it, where no narrower
    /// kind says which — the repository's own `commit-msg` hook turning down the
    /// subject, or a host that took a merge and then reported it unperformed. What
    /// the *host's checks* reported is [`ChecksFailed`](FailureKind::ChecksFailed)
    /// or [`ChecksUnsettled`](FailureKind::ChecksUnsettled), what its `pre-push`
    /// hook said is [`PushRejected`](FailureKind::PushRejected), and a push that
    /// landed with the merge path unreadable behind it is
    /// [`PushedUnverified`](FailureKind::PushedUnverified).
    ///
    /// Named for the tier this crate used to run itself and kept under that name:
    /// the contract fixes this vocabulary across the three libraries that route on
    /// it, so a variant is not renamed because the tier behind it went away.
    // llmlint: ignore[names_match_behavior] the approved contract fixes the spelling.
    Gate,
    /// Input was rejected at a trust boundary.
    Invalid,
    /// The base moved under the publication and the bounded resolve-and-requeue
    /// did not converge.
    SyncConflict,
    /// The request was well-formed and the seam behind it has no implementation.
    NotImplemented,
    /// A required check the host reports concluded red. The reason names it.
    ChecksFailed,
    /// The bound on watching the host elapsed with the change still outstanding.
    /// The reason names what was: the required checks that had not settled, that
    /// the host declared none, or that it never performed the merge it took.
    // The vocabulary is fixed across the three libraries that route on it, and it
    // gives the bound one kind whichever of its endings this was; `reason` says which.
    // llmlint: ignore[names_match_behavior] one fixed kind for the bound's three endings.
    ChecksUnsettled,
    /// The publishing push was refused by the merge path. The reason carries git's
    /// own per-ref refusal.
    PushRejected,
    /// The publishing push **reached the remote**, and the merge path could not
    /// then be read. The reason names both: where the push landed, and what stopped
    /// the read.
    ///
    /// Widening the vocabulary rather than adding a clause to the three above is
    /// the decision recorded on [`Error::PushedUnverified`], and the reasoning is
    /// there: a router branches on the kind, so only a kind can stop work that is
    /// on the remote reading as work that never landed.
    PushedUnverified,
    /// The publishing push was refused by the merge path because this host is
    /// missing a tool or a credential a hook needs, which the hook said on the line
    /// [`HOST_PREREQUISITE_MARKER`] begins. The reason carries what it said is
    /// missing and how to install it, and the same evidence pointers
    /// [`PushRejected`](FailureKind::PushRejected) does.
    ///
    /// A kind rather than a clause on `PushRejected`, for the reason
    /// [`PushedUnverified`](FailureKind::PushedUnverified) is one: a router branches
    /// on the kind, and this is a refusal no change to the work can clear.
    HostPrerequisite,
    /// The caller cancelled the publication while it waited — on its publishing push
    /// and the `pre-push` hook it runs, on the host's checks, on a merge the host was
    /// armed to perform, or on the identity's merge queue — through
    /// [`publish_with_cancellation`](crate::publish_with_cancellation). The reason
    /// names what it was waiting on.
    ///
    /// Nothing is undone: the branch stays on its remote, any change request stays
    /// open, and the session is left so that publishing it again continues the same
    /// branch. A kind of its own, with an exit code of its own, because it is neither a
    /// verdict on the work nor a merge path that could not be read, and a router that
    /// read it as either would retry or abandon work nobody judged.
    Cancelled,
}

impl FailureKind {
    /// The exit code the contract fixes for this failure.
    ///
    /// The one statement of it: `onevcs publish` reports this, and a caller
    /// embedding the crate reads the same mapping rather than rediscovering it.
    #[must_use]
    pub fn exit_code(self) -> u8 {
        match self {
            // The contract fixes `1` for every verification failure and the codes are
            // the published surface, so which one it was travels on the kind instead.
            // Widening the set is an amendment, reported rather than taken here.
            // llmlint: ignore-block[cli_output_contract] the approved contract fixes this code.
            FailureKind::Gate
            | FailureKind::ChecksFailed
            | FailureKind::ChecksUnsettled
            | FailureKind::PushRejected
            | FailureKind::PushedUnverified
            | FailureKind::HostPrerequisite => 1,
            // llmlint: ignore-end[cli_output_contract]
            FailureKind::Invalid => 2,
            FailureKind::SyncConflict => 3,
            FailureKind::NotImplemented => 70,
            // `EX_TEMPFAIL`: nothing failed, and the same publication can be asked for
            // again. Distinct from every other kind's, so a caller reading `$?` alone
            // cannot take a cancellation for a verdict.
            FailureKind::Cancelled => 75,
        }
    }

    /// Which failure an error is.
    ///
    /// Public because a supplied implementation of [`Vcs`](crate::Vcs) has to
    /// report the same kind for the same failure — a publication that started and
    /// did not land is an outcome on every backend, and which one it is cannot be
    /// left to a restatement of this match.
    #[must_use]
    pub fn of(error: &Error) -> Self {
        match error {
            Error::GateFailed { .. } => FailureKind::Gate,
            Error::SyncConflict { .. } => FailureKind::SyncConflict,
            Error::NotImplemented { .. } => FailureKind::NotImplemented,
            Error::ChecksFailed { .. } => FailureKind::ChecksFailed,
            Error::ChecksUnsettled { .. } => FailureKind::ChecksUnsettled,
            Error::PushRejected { .. } => FailureKind::PushRejected,
            Error::PushedUnverified { .. } => FailureKind::PushedUnverified,
            Error::HostPrerequisite { .. } => FailureKind::HostPrerequisite,
            Error::Cancelled { .. } => FailureKind::Cancelled,
            _ => FailureKind::Invalid,
        }
    }
}

/// What became of a branch whose publication did not land.
///
/// The session's clone is disposable, so a branch that is not handed back goes
/// with it. Which of these happened decides whether there is anything left to
/// recover, and the CLI says so on stderr for the same reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Retention {
    /// The branch was handed back to this checkout, which now carries the work.
    HandedBack(PathBuf),
    /// This checkout refused the branch, so nothing outside the session carries it.
    Refused(PathBuf),
}

/// Whether the caller of a publication has asked it to stop.
///
/// Handed to [`publish_with_cancellation`](crate::publish_with_cancellation) and asked,
/// at least once a second, by every phase of a publication that waits: the watch of the
/// host's checks, a draft's settle and the one after an early lift, the watch of a
/// merge the host was armed to perform, and the wait for the identity's merge queue.
/// A cancelled publication ends as [`FailureKind::Cancelled`] and undoes nothing.
///
/// The publishing push is asked too, for as long as it runs: publication cancellation
/// interrupts a pending publishing push and reaps its hook descendants. Preserved
/// branch and session evidence remains available; a remote update that completed
/// before the push was stopped is reported as completed, never undone.
pub trait PublicationCancellation {
    /// Whether the publication should stop at the next point it is asked.
    fn is_cancelled(&self) -> bool;
}

/// The cancellation nobody can trigger, which is every publication [`crate::publish`]
/// and the command line run.
pub(crate) struct NeverCancelled;

impl PublicationCancellation for NeverCancelled {
    fn is_cancelled(&self) -> bool {
        false
    }
}

/// The longest a waiting phase sleeps between two askings of its cancellation, so a
/// cancellation is observed within it whatever `ONEVCS_CHECKS_POLL_SECONDS` says.
pub(crate) const CANCELLATION_GRAIN: std::time::Duration = std::time::Duration::from_millis(100);

/// Sleep for `span`, asking `cancellation` at least every [`CANCELLATION_GRAIN`], and
/// answer `cancelled()` the first time it says so.
pub(crate) fn pause_unless_cancelled(
    span: std::time::Duration,
    cancellation: &dyn PublicationCancellation,
    cancelled: impl Fn() -> Error,
) -> Result<()> {
    let until = std::time::Instant::now() + span;
    loop {
        if cancellation.is_cancelled() {
            return Err(cancelled());
        }
        let left = until.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return Ok(());
        }
        std::thread::sleep(left.min(CANCELLATION_GRAIN));
    }
}

/// The failure a cancelled publication ends with, saying what it was doing and that
/// nothing was undone.
pub(crate) fn cancelled_while(doing: &str) -> Error {
    Error::Cancelled {
        reason: format!(
            "the caller cancelled the publication while {doing}. Nothing was undone: the \
             branch stays where it is, any change request stays open, and publishing the \
             session again continues it"
        ),
    }
}

/// Publish one session's branch, as the git implementation does it.
///
/// The whole of `onevcs publish` behind the interface, which is where it had to
/// move: it starts from the session record, and a record only this implementation
/// writes is what made a session opened through the seam unpublishable.
///
/// The split between `Err` and [`PublishOutcome::Failed`] is the CLI's own, kept
/// exactly: a publication that could not *start* — an unknown token, an unreadable
/// registry, a `--policy` that widens — is a refusal, and one that started and did
/// not land is an outcome carrying what became of the branch.
///
/// `cancellation` is asked by every phase that waits, and a publication it stops ends
/// as [`FailureKind::Cancelled`] with the record left open, exactly as every other
/// failure leaves it — so publishing the session again continues the same branch.
pub fn run_for_session(
    token: &SessionToken,
    request: &PublishRequest,
    hosting: &dyn Hosting,
    cancellation: &dyn PublicationCancellation,
) -> Result<Publication> {
    let record = workspace::load(&token.0)?;
    workspace::refuse_unreleased(&record)?;
    // Before anything is read, locked or committed: a session opened over a conflicted
    // merge is one whose worker has not concluded it yet, and the preserve below would
    // conclude it for them, markers and all.
    vcs::refuse_unfinished_merge(
        &record.worktree,
        &record.branch,
        &format!(
            "publish it again with `{}`",
            crate::guidance::command(["onevcs", "publish", &record.token])
        ),
    )?;
    let registry = store::load()?;
    let resolution = store::resolve(&registry, &record.identity)?;
    let (file, source) = policy::load(&registry)?;
    let normalized = store::normalize(&resolution.identity.origin);
    let resolved = policy::resolve(&file, &source, &normalized, &resolution.publication)?;
    let effective = effective_policy(&resolved.policy, request.policy)?;
    // Before anything is preserved or pushed: a deferred publication is refused whole
    // or not at all.
    let adopt = deferred(
        request,
        &record,
        &resolution.key,
        &resolved.policy,
        effective,
    )?;

    let mut stream = Stream::open(&record.token)?;
    stream.label("identity", &record.identity);

    // On the stream this publication is already writing, deliberately: a second
    // stream over the same file resumes the same sequence number, and the two would
    // then emit one `seq` twice — which is exactly the gap a consumer reads as loss.
    if git::is_dirty(&record.worktree)? {
        vcs::preserve_into(&record, &mut stream, Provenance::Complete)?;
    }
    let target = recorded_target(&record, &resolution.publication)?;
    let context = Context {
        resolution,
        policy: resolved.policy.clone(),
        effective,
        repo: record.clone.clone(),
        worktree: record.worktree.clone(),
        branch: record.branch.clone(),
        target,
        // Nothing has rewritten this branch yet; a replay below decides otherwise.
        push: Push::Forward,
        run_root: record.run_root.clone(),
        preserved_into: record.execution_checkout.clone(),
        title: request.title.clone(),
        body: request.body.clone(),
        draft: request.draft.clone(),
        drafts: resolved.drafts.clone(),
        base_merge: resolved.base_merge.value,
        checks_wait: resolved.checks_wait.clone(),
        trailers: Vec::new(),
        provenance: provenance::from_rules(&file),
        hosting,
        cancellation,
        built: Built::InWorkspace,
        term_scope: request.term_scope.clone(),
        adopt,
    };
    let branch = record.branch.to_string();
    // The branch is the only record of the work, so it is handed back to the execution
    // checkout whatever ended the publication without landing it — the alternative is
    // a tree that exists only in a run root about to be reclaimed.
    let failed = |kind: FailureKind, reason: String, armed: Option<ArmedMerge>| {
        let checkout = record.execution_checkout.clone();
        let retained = match workspace::copy_back(&record, &checkout, &record.branch) {
            Ok(true) => Retention::HandedBack(checkout),
            _ => Retention::Refused(checkout),
        };
        // The landing command a pushed branch's reason names is decided by what the
        // hand-back left, as `onevcs status` decides it.
        let reason = match kind {
            FailureKind::PushedUnverified => relanded(&context, &reason),
            _ => reason,
        };
        PublishOutcome::Failed {
            kind,
            reason,
            retained: Some(retained),
            armed,
        }
    };
    let outcome = match run_resolving(&context, &mut stream) {
        // An ending the publication reached as a value rather than a refusal — a wait
        // that elapsed with the merge left armed — is still one that did not land, so
        // the session stays open for the publication that watches it again.
        Ok((
            PublishOutcome::Failed {
                kind,
                reason,
                armed,
                ..
            },
            _,
        )) => failed(kind, reason, armed),
        Ok((outcome, landed)) => {
            // A stacked change the root carried was replayed onto the root, and the
            // record learns that: every later read and publication of this session
            // then resolves the root directly rather than a stack the replayed
            // branch no longer shows — the tip it was cut from is out of its history
            // now, so there is no stack left to record. Recorded rather than
            // inferred, exactly as the stack itself was: this publication is the one
            // that moved it.
            let moved = landed != context.target;
            // A publication is the end of a session's work, so the record closes
            // with it — with one exception. A draft the session itself is holding
            // is a session still being worked in: its worktree is still the
            // dispatch's, and `session close` is what ends it. That matters because
            // `workspace::reclaim` keeps a run root only while an *open* record names
            // it, so a held draft that closed the record would let the next sibling
            // `session open` reap the worktree the worker is committing in. A draft
            // held for a release is the other thing: the work is finished, and the
            // next worker opens a session of its own.
            //
            // Written through `workspace::update`, which re-reads the record under its
            // lock: the copy loaded when this publication began is minutes old by now,
            // and a session opened over the same branch meanwhile has recorded on it
            // which session continued the work.
            let still_working = matches!(outcome, PublishOutcome::ChangeDraft(_))
                && matches!(context.draft, Some(DraftReason::Held { .. }));
            if !still_working || moved {
                workspace::update(&record.token, |stored| {
                    if moved {
                        stored.change_base = Some(landed.base().clone());
                        stored.stack_tip = None;
                    }
                    if !still_working {
                        stored.state = Lifecycle::Closed;
                    }
                })?;
            }
            outcome
        }
        Err(error) => failed(FailureKind::of(&error), error.to_string(), None),
    };
    Ok(Publication {
        session: token.clone(),
        branch,
        policy: effective,
        outcome,
    })
}

/// Everything one publication needs to know about itself.
pub struct Context<'a> {
    /// The identity and checkouts the branch belongs to.
    pub resolution: Resolution,
    /// The resolved policy, before any per-run narrowing.
    pub policy: Policy,
    /// The policy actually being published under.
    pub effective: MergePolicy,
    /// The repository the branch lives in — a session clone, or a recovery clone.
    pub repo: PathBuf,
    /// The tree this publication is built in.
    pub worktree: PathBuf,
    /// The branch carrying the change.
    pub branch: Ref,
    /// Where this publication lands, and what it is compared against on the way.
    pub target: Target,
    /// How its branch reaches the host, for a caller that rewrote the branch before
    /// handing it here. A publication that replays during its own run decides this
    /// for itself.
    pub push: Push,
    /// Where preserved merge-path logs are written.
    pub run_root: PathBuf,
    /// The checkout that keeps this branch once the run root is gone — a session's
    /// execution checkout, or the checkout a branch-keyed verb read the branch out
    /// of.
    ///
    /// Written to for one thing only: the landing record. Everything else this
    /// publication does happens in [`repo`](Context::repo), which is disposable.
    pub preserved_into: PathBuf,
    /// An explicit title, which replaces the synthesized subject. Checked where it
    /// was built, so nothing here can compose a message from one that is not a
    /// subject.
    pub title: Option<Subject>,
    /// The body the change request is opened with, verbatim, or none at all. A
    /// branch-keyed verb has no caller to take one from and publishes without one.
    pub body: Option<String>,
    /// Why this change request is opened as a draft, or none at all — which is both
    /// an ordinary publication and the thing that *lifts* a draft one.
    ///
    /// A branch-keyed verb has no caller to take one from and publishes without one,
    /// as it does with a body: landing a branch somebody else drafted is exactly the
    /// call that says the reason no longer holds.
    pub draft: Option<DraftReason>,
    /// How the draft lifecycle resolved for this identity: whether a reasonless
    /// publication opens a draft while its checks run, and whether an early lift
    /// warns.
    pub drafts: policy::DraftLifecycle,
    /// When a moved base is merged into this branch before it is pushed: always, or
    /// only where it conflicts or the host requires an up-to-date branch.
    pub base_merge: crate::rules::BaseMerge,
    /// How long the watch of the change request's checks lasts, as the identity's
    /// rules resolve it — before the process-wide override, which the watch asks.
    pub checks_wait: policy::Decided<crate::rules::WaitSeconds>,
    /// Trailers the publication commit must carry.
    pub trailers: Vec<String>,
    /// The provenance trailer keys this host reads and writes, which decide which
    /// of the branch's commits describe the change and which record the session.
    pub provenance: provenance::Trailers,
    /// Where the host that lands a change request comes from. The seam, carried on
    /// the context rather than reached for at the call site, so every publication —
    /// a session's and a recovery's — goes through the one a caller supplied.
    pub hosting: &'a dyn Hosting,
    /// Whether the caller has asked this publication to stop, asked by every phase
    /// that waits. A branch-keyed verb has no caller to ask and is never cancelled.
    pub cancellation: &'a dyn PublicationCancellation,
    /// Where this publication was built, which decides how its landing is recorded.
    pub built: Built,
    /// Which private repositories the public boundary check derives its terms from.
    pub term_scope: TermScope,
    /// The draft a deferred publication pushes into and asks the host nothing about,
    /// already held to everything [`deferred`] checks. `None` for every other
    /// publication, a branch-keyed verb's included.
    pub adopt: Option<Url>,
}

/// Where a publication was built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Built {
    /// In a workspace cut for it, whose [`worktree`](Context::worktree) has the branch
    /// checked out: its landing is committed there and handed to the checkout that
    /// keeps the branch.
    InWorkspace,
    /// Nowhere: it resumes a publication whose verification already passed, and
    /// [`repo`](Context::repo) is the checkout that keeps the branch. Its landing is
    /// recorded there by ref, because that checkout's worktree is somebody else's.
    Resumed,
}

/// How a publication's branch reaches the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Push {
    /// Forward or not at all, which is every publication that rewrote nothing.
    Forward,
    /// Replacing one commit and no other, because this publication replayed the
    /// branch's own commits onto the root and what it pushes is therefore no
    /// descendant of what the host has.
    Replacing {
        /// The commit this repository last saw the host's copy of the branch at,
        /// which is the only one this may replace. Read before the fetch rather than
        /// after: a host that moved *since* is the thing this exists to catch, and a
        /// value taken from a later fetch would name that move and allow it.
        // llmlint: ignore[invalid_states_unrepresentable] `git::tip` answered it.
        replaced: String,
    },
}

/// Where a publication lands, and what it is compared against on the way there.
///
/// One or the other and never a mixture: everything that follows from being stacked
/// — what the branch is compared against, what its change request targets, where it
/// lands, and which commit its own work begins after — comes from this one value, so
/// a publication cannot hold a stack and a root that disagree about any of it.
///
/// Stacked is *recorded*, never inferred: a branch that carries the change below it
/// commit for commit reads exactly like a branch that wrote those commits itself, so
/// a stack read off content would rewrite branches nobody stacked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Onto one branch, which is also what the change is compared against: the base
    /// a session was opened with, or the root a stacked change moved onto once the
    /// change below it landed.
    Base(Ref),
    /// Onto the change below this one, until the root carries that change.
    Stacked {
        /// The branch below: what this change targets and is compared against.
        below: Ref,
        /// The identity's root base, which this moves onto once the root carries
        /// the change below.
        root: Ref,
        /// The commit the branch was cut from, after which its own work begins.
        // llmlint: ignore[invalid_states_unrepresentable] `git::tip` answered it.
        tip: String,
    },
}

impl Target {
    /// The branch this change is compared against and lands on.
    pub fn base(&self) -> &Ref {
        match self {
            Target::Base(base) => base,
            Target::Stacked { below, .. } => below,
        }
    }
}

/// The stack a session's record wrote down, or `None` for the branch every ordinary
/// session cuts.
///
/// Two things have to be there: the tip the session was cut at, which `session open`
/// records only for a base that is not the identity's root, and a root to land on
/// once the change below has landed.
///
/// The recorded tip is resolved through git before it is trusted — a record is a file
/// under the state root — and one this session's clone does not have is refused rather
/// than read as no stack: answering "no stack" from a value nothing could read is the
/// merge this whole path exists to stop.
///
/// A root nobody can name is different and is no stack: nothing here fails, there is
/// simply nowhere to move the change to, and the publication is the one it always
/// was.
fn recorded_target(record: &workspace::Record, publication: &Path) -> Result<Target> {
    let base = preserved_change_base(&record.base, record.change_base.as_ref());
    let Some(recorded) = record.stack_tip.as_deref() else {
        return Ok(Target::Base(base));
    };
    let Some(tip) = git::tip(&record.clone, recorded) else {
        return Err(Error::Invalid {
            reason: format!(
                "the record for session {token} names {recorded:?} as the commit branch {branch:?} \
                 was cut from, and the clone at {clone} does not have it, so nothing can tell \
                 which of that branch's commits belong to the change below it. The branch is \
                 whole — publish it by name with `{command}`, which reads the stack off the \
                 branch instead",
                token = record.token,
                branch = record.branch,
                clone = record.clone.display(),
                command = guidance::command([
                    "onevcs",
                    "publish-branch",
                    &record.branch,
                    "--repo",
                    &record.publication_checkout.to_string_lossy(),
                ]),
            ),
        });
    };
    let Some(root) = git::default_branch(publication, "origin").ok() else {
        return Ok(Target::Base(base));
    };
    let root = Ref::from_git(root);
    if root == base {
        return Ok(Target::Base(base));
    }
    Ok(Target::Stacked {
        below: base,
        root,
        tip,
    })
}

/// Whether the root base already carries everything the change below this one
/// contributed, while carrying none of the commits that contributed it.
///
/// Three things past the record: the branch was cut from that tip, the root does not
/// hold the tip's commits under their own names, and the root does hold what they
/// changed. What that establishes is exactly its name and no more — it is what a
/// squash-merge of the change below leaves, and a root that came by the same content
/// some other way is indistinguishable from one here, because content equality is all
/// git can be asked. Both are answered the same way deliberately: the commits a
/// replay drops are commits whose content the root already has, so the branch's own
/// work is what is left either way. A change still open whose content has *not*
/// reached the root fails the last test, and one merged as its own commits fails the
/// second.
pub(crate) fn root_is_known_to_carry_the_stack(
    repo: &Path,
    branch: &str,
    root: &Ref,
    tip: &str,
) -> Result<bool> {
    // Its comparisons ask the same commits more than once, and write nothing.
    git::memoized(|| carries_the_stack(repo, branch, root, tip))
}

fn carries_the_stack(repo: &Path, branch: &str, root: &Ref, tip: &str) -> Result<bool> {
    let root = vcs::base_ref(repo, root);
    if !git::ref_exists(repo, &format!("refs/remotes/{root}")) && !git::branch_exists(repo, &root) {
        return Ok(false);
    }
    if !git::is_ancestor(repo, tip, branch)? {
        return Ok(false);
    }
    // Still in the root as the commits it was written as: merging the root brings
    // them in the way it always has, and there is nothing to replay past.
    if git::is_ancestor(repo, tip, &root)? {
        return Ok(false);
    }
    let Some(fork) = git::merge_base(repo, &root, tip)? else {
        return Ok(false);
    };
    git::known_to_carry_changes(repo, &root, &fork, tip)
}

/// Where a publication lands once the root has been consulted: the target it was
/// handed, or the root once the root carries the change below — and, in that case,
/// the tip the branch's own work begins after, which is what a replay onto the root
/// starts from.
///
/// Asked after a fetch, deliberately: the root is what decides it, and a clone's own
/// copy of the root is only as current as its last fetch. Every target that is not a
/// stacked one is handed back as it was, with nothing to replay.
pub(crate) fn landed_target(
    repo: &Path,
    branch: &Ref,
    target: &Target,
) -> Result<(Target, Option<String>)> {
    if let Target::Stacked { root, tip, .. } = target {
        if root_is_known_to_carry_the_stack(repo, branch, root, tip)? {
            return Ok((Target::Base(root.clone()), Some(tip.clone())));
        }
    }
    Ok((target.clone(), None))
}

/// The change request a session's publication opens or adopts: the branch it pushes,
/// into the base it resolves for it, stacked or not.
///
/// One computation for `publish` and for the `change` verbs that address the same
/// change request afterwards, so no session can have the two naming different ones.
/// It is the resolution [`run_for_session`] and [`run`] make between them — the
/// target the record wrote down, then the root once the root carries the change
/// below — made after the same fetch a publication makes, because the root decides
/// the second step and the clone's own copy of it is only as current as its last
/// fetch. A `change show` on a stacked session therefore answers the change request
/// the stack publishes onto, which is the one its next `publish` adopts.
pub(crate) fn session_target(record: &workspace::Record) -> Result<Target> {
    if git::has_remote(&record.clone, "origin") {
        git::fetch(&record.clone, "origin")?;
    }
    standing_target(record)
}

/// The same resolution as [`session_target`], from what the session's clone already
/// holds, without asking the remote.
///
/// What a *read* of the session judges its branch against: the base its publication
/// would resolve from the clone's own view, which is the branch below until the
/// clone has seen the root carry it. A stacked session whose branch below has
/// landed and gone loses that name from the clone at the next fetch — its
/// publication's own fetch prunes — and a read that kept comparing against the
/// recorded base would then fail on a branch nothing has any more, for a session
/// whose work is exactly where its publication put it.
pub(crate) fn standing_target(record: &workspace::Record) -> Result<Target> {
    if let Some(landed) = landed_and_gone(record) {
        return Ok(landed);
    }
    let recorded = recorded_target(record, &record.publication_checkout)?;
    let (target, _replay) = landed_target(&record.clone, &record.branch, &recorded)?;
    Ok(target)
}

/// Where a session whose branch is gone landed, read from what this host recorded
/// when it did — or `None` where its branch is still held, or where nothing recorded
/// says its work landed.
///
/// A landed branch is retired from the clone and the origin, and with it goes
/// everything the stack resolution reads: the branch the ancestry is asked of, and —
/// once the session's run root is reclaimed — the commit it was cut from. What stays
/// is immutable evidence: the landing this host recorded, or a retirement recorded as
/// retirable on a proof. Either says the work reached its base, and the change request
/// that landed it names which base that was; the recorded base answers where the
/// stream named none. A branch that is missing with neither is not resolved here, so
/// it meets the refusal it always met.
fn landed_and_gone(record: &workspace::Record) -> Option<Target> {
    if git::branch_exists(&record.clone, &record.branch)
        || git::branch_exists(&record.execution_checkout, &record.branch)
    {
        return None;
    }
    let streams = crate::status::recorded_streams(&mut Vec::new()).ok()?;
    let (identity, branch) = (record.identity.as_str(), &record.branch[..]);
    let token = Some(&record.token[..]);
    let recorded = crate::status::recorded_for(&streams, identity, branch, token);
    let retired_on_a_proof =
        crate::status::retirement_of(&streams, identity, branch).is_some_and(|retired| {
            retired.class() == crate::retire::RetirementClass::Retirable
                && retired.proof().is_some()
        });
    if recorded.landing.is_none() && !retired_on_a_proof {
        return None;
    }
    let base = crate::status::opened_change(&streams, identity, branch, token)
        .and_then(|opened| opened.base)
        .unwrap_or_else(|| preserved_change_base(&record.base, record.change_base.as_ref()));
    Some(Target::Base(base))
}

impl<'a> Context<'a> {
    /// The same publication, opening its change request with `body` — the body as its
    /// boundary check published it.
    fn with_body(&self, body: Option<String>) -> Context<'a> {
        let mut context = self.onto(self.target.clone());
        context.body = body;
        context
    }

    /// The same publication, landing where `target` says instead.
    fn onto(&self, target: Target) -> Context<'a> {
        Context {
            resolution: self.resolution.clone(),
            policy: self.policy.clone(),
            effective: self.effective,
            repo: self.repo.clone(),
            worktree: self.worktree.clone(),
            branch: self.branch.clone(),
            target,
            push: self.push.clone(),
            run_root: self.run_root.clone(),
            preserved_into: self.preserved_into.clone(),
            title: self.title.clone(),
            body: self.body.clone(),
            draft: self.draft.clone(),
            drafts: self.drafts.clone(),
            base_merge: self.base_merge,
            checks_wait: self.checks_wait.clone(),
            trailers: self.trailers.clone(),
            provenance: self.provenance.clone(),
            hosting: self.hosting,
            cancellation: self.cancellation,
            built: self.built,
            term_scope: self.term_scope.clone(),
            adopt: self.adopt.clone(),
        }
    }
}

/// The draft a deferred publication pushes into, or `None` for a publication that
/// watches its checks as it always has — refusing, before anything is preserved or
/// pushed, every deferred request this build will not carry out.
///
/// A deferred publication asks the host nothing, so everything it needs is decided
/// here from what this host holds: the resolved policy must hold its change request
/// for review, the change request must be one of the session's repository, and this
/// host's newest record of its head branch must name the session's branch. Where this
/// host holds no record of it at all, the refusal is its own kind,
/// [`Error::UnrecordedChangeHead`], so a caller can tell it from a mismatch and fall back
/// to a publication that reads the host.
fn deferred(
    request: &PublishRequest,
    record: &workspace::Record,
    identity: &str,
    resolved: &Policy,
    effective: MergePolicy,
) -> Result<Option<Url>> {
    let token = &record.token;
    let (defer, adopt) = match (request.defer_checks, &request.adopt) {
        (false, None) => return Ok(None),
        (true, Some(adopt)) => (true, adopt),
        (true, None) => {
            return Err(crate::error::invalid(format!(
                "--defer-checks publishes into a draft that is already open, and names no host \
                 call to find it with: name it with --adopt <URL>. Nothing was pushed; `{}` \
                 publishes and watches the checks instead",
                guidance::command(["onevcs", "publish", token])
            )))
        }
        (false, Some(adopt)) => {
            return Err(crate::error::invalid(format!(
                "--adopt {adopt} is the draft a --defer-checks publication pushes into, and this \
                 publication does not defer its checks: add --defer-checks, or drop --adopt. \
                 Nothing was pushed"
            )))
        }
    };
    debug_assert!(defer);
    if request.draft.is_some() {
        return Err(crate::error::invalid(
            "--defer-checks pushes into a draft held for its user's review, and a draft reason \
             asks for a different draft: drop one of them. Nothing was pushed",
        ));
    }
    if policy::GreenDraft::of(effective, resolved.approvals) != policy::GreenDraft::KeepForReview {
        return Err(crate::error::invalid(format!(
            "--defer-checks is for a change request held for review — a change-open identity \
             whose approvals are required — and {identity} publishes {} here, so its checks are \
             what decides it. Nothing was pushed; `{}` publishes and watches them",
            policy::spell(effective),
            guidance::command(["onevcs", "publish", token])
        )));
    }
    let named = crate::review::ChangeUrl::parse(adopt.as_str())?;
    if named.identity != identity {
        return Err(crate::error::invalid(format!(
            "{adopt} is a change request of {}, and session {token} publishes to {identity}. \
             Nothing was pushed",
            named.identity
        )));
    }
    match crate::standings::recorded_head(adopt)? {
        Some(head) if head == *record.branch => Ok(Some(adopt.clone())),
        Some(head) => Err(crate::error::invalid(format!(
            "{adopt} carries {head:?} by this host's newest record of it, and session {token} \
             is on {:?}, so it is not this session's change request. Nothing was pushed",
            record.branch
        ))),
        None => Err(Error::UnrecordedChangeHead {
            change: adopt.to_string(),
            reason: format!(
                "this host holds no record of which branch {adopt} carries — no standings read \
                 that saw its head and no change request this host opened — and a \
                 --defer-checks publication asks the host nothing, so it cannot tell whether it \
                 is session {token}'s. Nothing was pushed: read it with `onevcs change \
                 standings`, or publish with `{}`, which reads the host",
                guidance::command(["onevcs", "publish", token])
            ),
        }),
    }
}

/// Verify and publish a branch.
pub fn run(context: &Context<'_>, stream: &mut Stream) -> Result<PublishOutcome> {
    run_resolving(context, stream).map(|(outcome, _)| outcome)
}

/// [`run`], also answering where the branch landed: the target it was handed, or
/// the root a stacked change was replayed onto because the root already carried the
/// change below.
///
/// The second is what a session's own record has to learn, because a replay changes
/// the branch's shape: the tip it was cut from is no longer in its history, so the
/// record's stack cannot be recognised on the branch again — and a later read or
/// publication of the same session that still resolved the recorded stack would
/// compare the branch against a branch below it that has landed and gone.
fn run_resolving(context: &Context<'_>, stream: &mut Stream) -> Result<(PublishOutcome, Target)> {
    // One operation, so what the host lists of a change request here answers this
    // publication's next read of it and nobody else's.
    let _about = crate::usage::about(&context.resolution.key, Some(&context.branch));
    crate::host::within_one_operation(|| publish_resolving(context, stream))
}

fn publish_resolving(
    context: &Context<'_>,
    stream: &mut Stream,
) -> Result<(PublishOutcome, Target)> {
    // Input, rejected at its boundary: before the fetch, before the sync, and before
    // anything reaches a remote. A draft is a state of a *change request*, so a
    // publication that opens none cannot be in it, and a reason nobody can read is
    // not a reason.
    if let Some(reason) = &context.draft {
        reason.checked()?;
        if context.effective == MergePolicy::LocalDirect {
            return Err(crate::error::invalid(format!(
                "{branch:?} was asked to publish as {asked}, and this identity publishes with \
                 local-direct, which squashes the branch onto {base:?} and opens no change \
                 request at all — so there is nothing to draft and {lands}. Publish it under a \
                 change-* policy, or publish it without a draft",
                branch = context.branch,
                asked = reason.asked_for(),
                base = context.target.base(),
                lands = match reason {
                    DraftReason::AwaitingRelease { .. } => {
                        "the work would land with the very pin the draft exists to hold back"
                    }
                    DraftReason::Held { .. } => {
                        "the work would land while the session is still making it"
                    }
                },
            )));
        }
    }
    // Before anything is compared, because what it may establish is that this branch
    // already landed: a change request a `checks-unsettled` close stopped watching
    // merges on the host's clock, and a publication that met it again republished the
    // work the base already carried.
    take_up_a_late_merge(context, stream);
    // A publication attempt starts here: every gate it runs is numbered as one.
    stream.begin_attempt();
    // Where this repository last saw the host's copy of the branch, read before the
    // fetch that is about to update it: a publication that replays its own commits
    // pushes over that copy, and what it may replace is what it had already seen —
    // never whatever arrived in between, which is the thing worth refusing over.
    let last_seen = git::tip(&context.repo, &format!("origin/{}", context.branch));
    if git::has_remote(&context.repo, "origin") {
        // Outside every exclusive section, deliberately.
        git::fetch(&context.repo, "origin")?;
        stream.emit(
            EventKind::Fetch,
            object(json!({"remote": "origin", "checkout": context.repo.display().to_string()})),
        );
    }
    // Asked after the fetch and before anything else: a change whose stack the root
    // already carries is a change onto the root base, and everything below — what it is compared
    // against, what its change request targets — follows from that rather than from
    // the branch it was opened against.
    let (target, replay) = landed_target(&context.repo, &context.branch, &context.target)?;
    let landed;
    let mut context = context;
    if replay.is_some() {
        landed = context.onto(target.clone());
        context = &landed;
    }
    let remote_base = format!("origin/{}", context.target.base());
    let compared = if git::ref_exists(&context.repo, &format!("refs/remotes/{remote_base}")) {
        remote_base.clone()
    } else {
        context.target.base().to_string()
    };

    sync(context, stream, &compared, replay.as_deref())?;

    // Whether there is anything to publish, and what its subject is, from one reading
    // of the branch: nothing between the two writes.
    let described = git::memoized(|| -> Result<Option<String>> {
        if nothing_to_publish(context, &compared)? {
            return Ok(None);
        }
        // The trailers are the publication *commit*'s, so only the local path takes
        // them here — and it re-describes the branch after the queue anyway. Asking now
        // is still what refuses a branch with no usable subject before anything is
        // pushed.
        Ok(Some(describe(context, &compared, &context.branch)?.0))
    })?;
    let Some(subject) = described else {
        return Ok((PublishOutcome::NothingToPublish, target));
    };
    // The one commit this publication is about, resolved once. The branch is a
    // reference its worker may still move, so everything below — the boundary check,
    // the push, the change request's head, the merge and the receipt — names this
    // commit and never the branch: what was screened is exactly what reaches origin.
    let head = pinned_head(context)?;
    if let Some(delivered) = delivered_before(context, stream, &head)? {
        return Ok((delivered, target));
    }

    let push = match (&replay, &last_seen) {
        (Some(_), Some(replaced)) => Push::Replacing {
            replaced: replaced.clone(),
        },
        // Otherwise it is whatever the caller knows: a branch-keyed verb replays
        // before it hands a publication here, and its branch is rewritten just the
        // same.
        _ => context.push.clone(),
    };
    // The last thing before the first write to the remote: everything this
    // publication would put there — its commits against every parent, their
    // messages, the branch, the title and the body — is held to the public boundary.
    // A change request's body is sanitised first, and the body it is opened with is the
    // one as published; a `local-direct` publication's every field stays reject-only.
    let body = if context.effective == MergePolicy::LocalDirect {
        Body::AsGiven
    } else {
        Body::Sanitised
    };
    let body = hold_to_the_boundary(context, &compared, &head, Some(&subject), body)?;
    let published = context.with_body(body);
    let context = &published;
    let environment = merge_path::comparison_env("origin", context.target.base());

    if context.effective == MergePolicy::LocalDirect {
        // The LFS objects of the pinned commit's history, never the branch's. No journey
        // races this: between the pin and the in-process walk of that history no git
        // process runs (the boundary screen reads in process), so `racing.rs` has no
        // command to commit at, and holding the walk would take a FUSE-mounted object
        // store for one argument. The proof is the type instead: this call is handed the
        // same `ObjectId` the push and the squash take, which the race journeys in
        // `reconciliation.rs` hold to being the screened commit.
        if let Some(refused) = git::upload_lfs_history(
            &context.worktree,
            head.as_str(),
            &compared,
            &environment,
            &|| context.cancellation.is_cancelled(),
        )? {
            return Err(match refused.ended {
                git::Ended::Stopped => {
                    cancelled_while("the original branch's Git LFS objects were being uploaded")
                }
                git::Ended::StoppedUnconfirmed(ref why) => cancelled_while(&format!(
                    "the original branch's Git LFS upload was stopped, but ending every process \
                     it started could not be confirmed ({why}), so some may still be running"
                )),
                _ => Error::PushRejected {
                    reason: format!(
                        "the original branch's Git LFS objects could not be uploaded before publication: {}",
                        refused.diagnostic()
                    ),
                },
            });
        }
    }

    let outcome = match context.effective {
        MergePolicy::LocalDirect => {
            publish_locally(context, stream, &compared, &head, &environment)?
        }
        _ => publish_as_change(context, stream, &subject, &head, &environment, push)?,
    };
    Ok((outcome, target))
}

/// The delivery this session already made, where the host merged its change request
/// after this host stopped hearing about it — and the branch has commits beyond the
/// head that merged.
///
/// A branch whose whole content the base carries never reaches here: it is
/// [`PublishOutcome::NothingToPublish`] above, whether its branch is on the origin or
/// was deleted with the merge. What reaches here is a session whose own stream records
/// opening a change request and queuing it to land — which a cancellation may have
/// stopped before any merge reached the host — whose branch still holds something the
/// base lacks. The host is asked, once, whether that change request merged and from
/// which head, and its answer alone decides:
///
/// - not merged: `None`, and the publication goes on — reusing the open change request.
/// - merged from a head the branch descends from: the delivery happened, and what the
///   branch holds beyond it is **not** a second delivery. Nothing is pushed and nothing
///   is deleted; the answer is [`PublishOutcome::Merged`] at the landing commit, so a
///   caller never runs delivered work again, and stderr names the change request, its
///   landing commit, the merged head and every commit beyond it, which stay on the
///   branch for a fresh branch to publish.
/// - merged from a head the branch does not descend from: two histories, neither of
///   which can be told to be the delivery, so the publication is refused.
/// - a host that could not say: refused rather than read as "not merged" — a
///   publication that went on would open a second change request for delivered work.
///   A host with no such read at all answers as it always did.
fn delivered_before(
    context: &Context<'_>,
    stream: &Stream,
    head: &git::ObjectId,
) -> Result<Option<PublishOutcome>> {
    if context.adopt.is_some() || context.effective == MergePolicy::LocalDirect {
        return Ok(None);
    }
    let identity = &context.resolution.key;
    let Some(opened) = crate::status::own_change_queued_to_land(stream.token(), identity) else {
        return Ok(None);
    };
    // llmlint: ignore-block[changed_behavior_has_e2e] uncovered: a `change-opened` with
    // no number or no base. Every build's publication writes both (the v0.23.0 golden
    // stream and the recorded crozier stream carry them), so no command reaches this; a
    // journey would have to hand-write a stream no build wrote. With nothing to address
    // the host by, the publication goes on exactly as it did before this check existed,
    // the path every first publication's journey takes.
    let (Some(id), Some(base)) = (opened.id, opened.base) else {
        return Ok(None);
    };
    // llmlint: ignore-end[changed_behavior_has_e2e]
    if base != *context.target.base() {
        return Ok(None);
    }
    let slug = change_host(identity)?;
    let host = context.hosting.for_repo(&slug)?;
    let change = ChangeRequest {
        id,
        url: opened.url,
        head_sha: Sha(head.to_string()),
        base: base.to_string(),
    };
    let merged = match host.merged_head(&change) {
        Ok(Some(merged)) => merged,
        Ok(None) | Err(Error::NotImplemented { .. }) => return Ok(None),
        Err(unanswered) => {
            return Err(Error::Invalid {
                reason: format!(
                    "{url} was queued to land, and whether it merged could not be \
                     read ({unanswered}); publishing {branch:?} now could deliver its work a \
                     second time, so nothing was pushed. Publish it again once the host answers",
                    url = change.url,
                    branch = context.branch,
                ),
            })
        }
    };
    let branch = &context.branch;
    let url = &change.url;
    let (landing, delivered) = (&merged.commit.0, &merged.head.0);
    if delivered != head.as_str() && !git::known_to_reach(&context.repo, delivered, head.as_str())?
    {
        return Err(Error::SyncConflict {
            reason: format!(
                "{url} merged at {landing} from head {delivered}, and {branch:?} at {head} does \
                 not descend from that head, so which of the two is this session's delivery \
                 cannot be told. Nothing was pushed and nothing was deleted; compare the two \
                 histories and publish what is not yet delivered from a fresh branch"
            ),
        });
    }
    if delivered != head.as_str() {
        let beyond = git::log_messages(&context.repo, delivered, head.as_str())
            .map(|commits| {
                commits
                    .iter()
                    .map(|commit| {
                        let subject = commit.message.lines().next().unwrap_or_default();
                        format!("  {} {subject}", commit.sha)
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            // llmlint: ignore-block[changed_behavior_has_e2e] uncovered: `known_to_reach` has
            // just walked this same range, so failing to list it needs the repository
            // damaged between two reads — a journey would corrupt its store mid-call for
            // one line of stderr. The delivery is a fact either way, and the commits stay
            // on the branch, which the journey with extra commits proves.
            .unwrap_or_else(|unlisted| format!("  (they could not be listed: {unlisted})"));
        // llmlint: ignore-end[changed_behavior_has_e2e]
        eprintln!(
            "onevcs: {url} already delivered {branch:?}: it merged at {landing} from head \
             {delivered}. {branch:?} is at {head}, with commits beyond that head, which are \
             not a second delivery and were not pushed. They stay on {branch:?} in {repo}; \
             publishing them takes a fresh branch:\n{beyond}",
            repo = context.repo.display(),
        );
    }
    Ok(Some(PublishOutcome::Merged(merged.commit)))
}

/// The commit the branch stands at now, read once: what a publication screens,
/// pushes, merges and reports.
///
/// A branch is a mutable reference — the session's worker may commit to it while the
/// publication runs — so a publication that named the branch at each step would screen
/// one commit and upload whatever the branch had moved to by the push.
fn pinned_head(context: &Context<'_>) -> Result<git::ObjectId> {
    // llmlint: ignore-block[changed_behavior_has_e2e] uncovered: a worktree that will
    // not name the tip of the branch it has checked out, the moment after the sync and
    // the description above both read it. Nothing a journey can do between those reads
    // makes git forget the branch; the refusal exists so nothing is pushed at no head.
    git::pinned_commit(&context.worktree, &format!("refs/heads/{}", context.branch)).ok_or_else(
        || {
            crate::error::invalid(format!(
                "{:?} resolves to no commit in {}, so there is nothing to publish",
                context.branch,
                context.worktree.display()
            ))
        },
    )
    // llmlint: ignore-end[changed_behavior_has_e2e]
}

/// Hold what this publication would write to its destination to the public
/// boundary: refused before any remote mutation where it carries a private term, and
/// passed without a term being read where the destination is not public. The body
/// answered is the one to publish.
fn hold_to_the_boundary(
    context: &Context<'_>,
    compared: &str,
    head: &git::ObjectId,
    title: Option<&str>,
    body: Body,
) -> Result<Option<String>> {
    let branch = context.branch.to_string();
    let base = git::tip(&context.repo, compared).map(|_| compared);
    let outgoing = crate::boundary::screen::Outgoing {
        repo: &context.repo,
        base,
        // The pinned commit, never the branch's name: the name may have moved by the
        // time this returns, and only this commit is what the push will upload.
        tip: head.as_str(),
        branch: Some(&branch),
        title,
        body: context.body.as_deref(),
    };
    // A publication that defers its checks asks the host nothing, its visibility
    // included: the answer this host last recorded stands for it.
    let hosting = context.adopt.is_none().then_some(context.hosting);
    if body == Body::Sanitised {
        return crate::boundary::evidence::guard_change_publication(
            hosting,
            &context.resolution.key,
            &outgoing,
            &context.term_scope,
        );
    }
    match hosting {
        None => crate::boundary::evidence::guard_publication_unasked(
            &context.resolution.key,
            &outgoing,
            &context.term_scope,
        )?,
        Some(hosting) => crate::boundary::evidence::guard_publication(
            hosting,
            &context.resolution.key,
            &outgoing,
            &context.term_scope,
        )?,
    }
    Ok(context.body.clone())
}

/// What a publication's boundary check does with the change request's body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Body {
    /// Sanitise it — rewrite a declared replacement — before it is screened: a body a
    /// change request is opened with.
    Sanitised,
    /// Screen it as it is: a `local-direct` publication, and every re-screen of a change
    /// request already opened.
    AsGiven,
}

/// The subject a publication of one branch would carry, or the refusal that none
/// of its commits can supply one.
///
/// Public to this crate because it is also a *precondition*: a branch-keyed verb
/// asks it before it writes anything to the branch, so a refusal an explicit
/// `--title` answers is met before the work rather than after a commit the operator
/// then has to reason about.
pub(crate) fn subject_for(
    repo: &Path,
    compared: &str,
    branch: &str,
    history: &str,
    title: Option<&str>,
    trailers: &provenance::Trailers,
) -> Result<String> {
    let subject = match provenance::publication_subject(repo, compared, history, title, trailers)? {
        Ok(subject) => subject,
        Err(reason) => {
            return Err(Error::Invalid {
                reason: format!(
                    "cannot publish {branch:?}: {reason}. A subject that names no change would \
                     make the base branch a worse record than this refusal does."
                ),
            })
        }
    };
    hold_to_repository_policy(repo, branch, &subject)?;
    Ok(subject)
}

/// Put the composed subject to the repository's own `commit-msg` hook, and refuse
/// the publication when it turns the subject down.
///
/// This crate states no subject policy of its own and never will: a squash-merge
/// subject decides whether a release cuts, and *which* subjects release is a fact
/// about the repository rather than about publishing. So the question is asked of
/// the repository, in the one place it can be asked at all — the subject a merge
/// lands under comes from a change request's title, which no local hook ever sees.
///
/// A repository with no `commit-msg` hook expresses no policy and acquires none by
/// being published through here: [`git::MessagePolicy::Unstated`] passes silently.
pub(crate) fn hold_to_repository_policy(repo: &Path, branch: &str, subject: &str) -> Result<()> {
    let git::MessagePolicy::Rejected { status, output } = git::message_policy(repo, subject)?
    else {
        return Ok(());
    };
    let said = guidance::quoted_output(output.trim());
    let said = if said.is_empty() {
        "<no output>".to_owned()
    } else {
        said
    };
    Err(Error::GateFailed {
        reason: format!(
            "the repository's own commit-msg hook rejected the subject publishing {branch:?} \
             would land, {subject:?} (exit {status}). Reword the commit the subject comes from, \
             or publish with an explicit title that satisfies it. The hook said:\n{said}"
        ),
    })
}

/// Whether the base already carries everything this branch has, once the base has
/// been merged into it.
///
/// Two shapes, and only one of them is "no commits": a branch squash-merged under
/// somebody else's change request keeps every commit it had and adds nothing to the
/// tree, so the tree is what decides. Opening a change request for one produces an
/// empty diff, which every path-filtered required check skips rather than runs and
/// the host then blocks forever.
///
/// Asked here, on the one path both policies go through and before anything is
/// pushed, so every caller of a publication gets it.
fn nothing_to_publish(context: &Context<'_>, compared: &str) -> Result<bool> {
    if git::log_messages(&context.repo, compared, &context.branch)?.is_empty() {
        return Ok(true);
    }
    Ok(!git::trees_differ(
        &context.repo,
        compared,
        &context.branch,
    )?)
}

/// The subject one publication commit carries, and what it must carry forward.
///
/// `history` is the revision whose history is read: the branch before a publication
/// has pinned its head, and the pinned commit after — so a commit made to the branch
/// once the head was screened can put neither a subject nor a trailer on the base.
fn describe(context: &Context<'_>, compared: &str, history: &str) -> Result<(String, Vec<String>)> {
    // The subject and the trailers read the same history of the branch; one
    // description is made of one reading of it.
    git::memoized(|| described(context, compared, history))
}

fn described(
    context: &Context<'_>,
    compared: &str,
    history: &str,
) -> Result<(String, Vec<String>)> {
    let subject = subject_for(
        &context.repo,
        compared,
        &context.branch,
        history,
        context.title.as_deref(),
        &context.provenance,
    )?;
    let mut trailers = context.trailers.clone();
    trailers.extend(provenance::attestation_trailers(
        &context.repo,
        compared,
        history,
        &context.provenance,
    )?);
    // What this commit lands, named on the base itself. A squash leaves the base
    // carrying the branch's content under no name it kept, so whether the work
    // reached the base could only ever be *inferred* from content afterwards — and
    // that inference stops being true the moment anything edits those paths. This is
    // the record that answers it instead, and it is written here because this path is
    // the one landing that opens no change request: everything the host lands carries
    // the change request's own number.
    if let Some(tip) = git::tip(&context.repo, history) {
        trailers.push(format!("{} {tip}", context.provenance.landed()));
    }
    Ok((subject, trailers))
}

/// What bringing a branch level with what it lands on did.
pub(crate) enum Reconciled {
    /// The branch carries what it lands on now.
    Settled,
    /// It conflicted, doing this — which is what a refusal about it has to name,
    /// since the resolution an operator is sent to is the shape that was attempted
    /// — and *what* conflicted, which is what makes the refusal actionable rather
    /// than merely true.
    Conflicted(Reconciliation, git::Conflict),
}

/// Which shape bringing a branch level with what it lands on takes.
pub(crate) enum Reconciliation {
    /// The base is merged into the branch.
    Merge,
    /// Only the branch's own commits are replayed onto the base, because the base
    /// already carries its history up to this commit.
    Replay {
        /// The commit where the branch's own work begins, as `git` spelled it.
        // llmlint: ignore[invalid_states_unrepresentable] `git::tip` answered it.
        from: String,
    },
}

/// Bring a branch level with the base it is published onto, once.
///
/// Two shapes, and the record decides which rather than this: ordinarily the base is
/// merged into the branch, and a branch whose recorded stack has landed replays only
/// its own commits onto the base instead — `git rebase --onto <base> <stack tip>
/// <branch>`, which is what an operator ends up running by hand. Merging there would
/// replay the change below against its own squashed equivalent, which conflicts in
/// every file both touched and conflicts again on every bounded retry.
///
/// Shared by `publish` and by the branch-keyed verbs, so the two cannot come to
/// disagree about what a sync does.
pub(crate) fn reconcile(
    worktree: &Path,
    compared: &str,
    branch: &str,
    replay_from: Option<&str>,
) -> Result<Reconciled> {
    let (shape, integrated) = match replay_from {
        Some(tip) => (
            Reconciliation::Replay {
                from: tip.to_owned(),
            },
            git::rebase_onto(worktree, compared, tip, branch)?,
        ),
        None => (
            Reconciliation::Merge,
            git::merge_into_branch(worktree, compared, &merge_message(compared, branch))?,
        ),
    };
    Ok(match integrated {
        git::Integrated::Settled => Reconciled::Settled,
        git::Integrated::Conflicted(conflict) => Reconciled::Conflicted(shape, conflict),
    })
}

/// The subject of the commit a sync's merge writes, so a session's opening merge
/// and a publication's read the same in `git log`.
pub(crate) fn merge_message(compared: &str, branch: &str) -> String {
    format!("Merge {compared} into {branch}")
}

/// Report the conflict that stopped a publication: which paths, and the hunks.
///
/// The paths go in the payload because they are a short list an operator acts on
/// directly — "what conflicts" is the question a refusal that only said *that*
/// something conflicted left unanswered. The hunks go beside it as an artifact,
/// because a diff is evidence rather than a field, and the envelope's own rule is
/// that large evidence is referenced by id.
///
/// Shared with the branch-keyed verbs, which conflict at the same place for the
/// same reasons: a second emitter would be a second answer to what conflicts.
///
/// A hunk artifact that could not be stored is a warning on stderr and no artifact,
/// never a failure: the conflict is the answer, and reporting a filesystem problem
/// in place of it would lose the diagnosis this exists to keep.
pub(crate) fn report_conflict(
    stream: &mut Stream,
    branch: &Ref,
    base: &Ref,
    conflict: &git::Conflict,
    attempts: Option<usize>,
) {
    let artifacts = match stream::store_artifact("diff", conflict.hunks()) {
        Ok(artifact) => vec![artifact],
        Err(error) => {
            eprintln!(
                "onevcs: warning: the conflict on {branch:?} is recorded without its \
                 hunks: {error}"
            );
            Vec::new()
        }
    };
    let mut payload = object(json!({
        "branch": branch,
        "base": base,
        "paths": conflict.paths(),
    }));
    if let Some(attempts) = attempts {
        payload.insert("attempts".to_owned(), json!(attempts));
    }
    stream.emit_with(EventKind::SyncConflict, payload, artifacts);
}

/// Sync the branch with the current base, bounded, before anything is published.
///
/// `replay_from` is the recorded stack tip when the change below this one has
/// landed, and `None` — every publication that is not a stacked one — is the merge
/// this has always been.
fn sync(
    context: &Context<'_>,
    stream: &mut Stream,
    compared: &str,
    replay_from: Option<&str>,
) -> Result<()> {
    if !git::ref_exists(&context.repo, &format!("refs/remotes/{compared}"))
        && !git::branch_exists(&context.repo, compared)
    {
        return Ok(());
    }
    // A stacked branch whose change below landed is replayed whatever the identity
    // says about merging its base: what moves it is the root now carrying the change
    // below, and merging instead would replay that change against itself.
    if replay_from.is_none() {
        let decision = crate::base_merge::decide(
            context.base_merge,
            &crate::base_merge::Merging {
                repo: &context.worktree,
                integrated: compared,
                base: context.target.base(),
                branch: &context.branch,
                identity: &context.resolution.key,
                hosting: context.hosting,
                // A publication's own sync: nobody else brings the base in.
                brought_in: crate::base_merge::BaseBroughtIn::Here,
            },
        )?;
        crate::base_merge::record(stream, &context.branch, context.target.base(), &decision);
        if !decision.merges() {
            return Ok(());
        }
    }
    let mut last: Option<(Reconciliation, git::Conflict)> = None;
    for attempt in 1..=SYNC_ATTEMPTS {
        match reconcile(&context.worktree, compared, &context.branch, replay_from)? {
            Reconciled::Settled => return Ok(()),
            Reconciled::Conflicted(shape, found) => last = Some((shape, found)),
        }
        if attempt < SYNC_ATTEMPTS && git::has_remote(&context.repo, "origin") {
            git::fetch(&context.repo, "origin")?;
        }
    }
    // Every path out of the loop above either returned or wrote this, and the bound
    // is at least one attempt — so the refusal below is always about a conflict this
    // run actually met, rather than about a value standing in for one.
    let Some((attempted, conflict)) = last else {
        return Ok(());
    };
    report_conflict(
        stream,
        &context.branch,
        context.target.base(),
        &conflict,
        Some(SYNC_ATTEMPTS),
    );
    let conflicting = guidance::listed(conflict.paths());
    let land = guidance::command([
        "onevcs",
        "publish-branch",
        &context.branch,
        "--repo",
        &context.resolution.publication.to_string_lossy(),
    ]);
    // The branch is retained rather than lost, and the refusal says what would
    // change the answer: another attempt resolves nothing a bounded retry has
    // already tried, and an operator told only that the two conflict is an operator
    // reaching for raw `git` to land the work. Which resolution it names follows
    // what was attempted — telling a branch whose stack parent has landed to merge
    // the base is telling it to reproduce the conflict it is refusing.
    Err(Error::SyncConflict {
        reason: match attempted {
            Reconciliation::Replay { from } => {
                format!(
                    "{compared} conflicts with {branch:?} in {conflicting} after {SYNC_ATTEMPTS} \
                 bounded attempts; the branch is retained. {compared} already carries what \
                 {branch:?} was stacked on, so only its own commits are replayed onto it. Resolve \
                 the conflict on it — replay it with `{}` — and then land it with `{land}`",
                    guidance::command([
                        "git",
                        "rebase",
                        "--onto",
                        compared,
                        &from,
                        &context.branch
                    ]),
                    branch = context.branch,
                )
            }
            Reconciliation::Merge => format!(
                "{compared} conflicts with {branch:?} in {conflicting} after {SYNC_ATTEMPTS} \
                 bounded attempts; the branch is retained. Resolve the conflict on it — merge \
                 {compared} into {branch} — and then land it with `{land}`",
                branch = context.branch,
            ),
        },
    })
}

/// Land the branch as one squashed commit on the base, built detached.
fn publish_locally(
    context: &Context<'_>,
    stream: &mut Stream,
    compared: &str,
    head: &git::ObjectId,
    environment: &[(String, String)],
) -> Result<PublishOutcome> {
    let publication = &context.resolution.publication;
    let synced = git::tip(&context.repo, compared);

    let identity = lock::git_identity(&git::common_dir(publication)?);
    let turn = queue::turn(&identity, context.cancellation)?;
    stream.emit(
        EventKind::LockWait,
        object(json!({
            "identity": identity,
            "elapsed": turn.waited.as_secs_f64(),
            "queue_position": turn.position,
        })),
    );
    stream.emit(
        EventKind::LockAcquired,
        object(json!({"identity": identity})),
    );
    stream.emit(
        EventKind::MergeQueued,
        object(json!({"identity": identity, "queue_position": turn.position})),
    );

    let outcome = (|| -> Result<PublishOutcome> {
        // The previous turn may still be fast-forwarding this checkout when we
        // arrive. Inspect it only while holding the turn, once that update is done.
        require_publication_checkout_ready(publication, context.target.base())?;
        // The base can have advanced while this turn was queued — the writer ahead
        // of it in the queue is the usual reason. The tree that lands is therefore
        // re-synced here rather than silently reconciled: what was brought level with
        // the base is no longer what would be published, and the merge path is about
        // to rule on whatever this pushes.
        if git::has_remote(&context.repo, "origin") {
            git::fetch(&context.repo, "origin")?;
        }
        let mut head = head.to_owned();
        if git::tip(&context.repo, compared) != synced {
            sync(context, stream, compared, None)?;
            // The re-sync committed a merge onto the branch, so the commit that lands
            // is a new one: pinned again, and held to the boundary again, before it is
            // squashed — the screen above was of the commit before it.
            head = pinned_head(context)?;
            hold_to_the_boundary(
                context,
                compared,
                &head,
                context.title.as_deref(),
                Body::AsGiven,
            )?;
        }
        let head = head.as_str();
        // The message, its trailers and the issues it closes, from one reading of the
        // pinned commit's history: nothing writes between them, and a commit made to
        // the branch since it was screened is in none of them.
        let (subject, trailers, closing) = git::memoized(|| -> Result<_> {
            let (subject, trailers) = describe(context, compared, head)?;
            Ok((
                subject,
                trailers,
                closing_references(context, compared, head)?,
            ))
        })?;
        let message = compose_squash(&subject, &closing, &trailers);

        let scratch_parent = context.run_root.join(format!("publish-{}", ids::unique()));
        home::ensure_dir(&scratch_parent)?;
        let scratch = scratch_parent.join("worktree");
        git::worktree_add_detached(&context.repo, &scratch, compared)?;
        let landed = (|| -> Result<PublishOutcome> {
            let Some(sha) = git::merge_squash(&scratch, head, &message)? else {
                return Ok(PublishOutcome::NothingToPublish);
            };
            let hooked = gate_run::runs_pre_push(&scratch);
            let started = Moment::now();
            let pushed = publishing_push(
                context,
                &scratch,
                &format!("HEAD:refs/heads/{}", context.target.base()),
                &context.target.base().to_string(),
                Some(&sha),
                None,
                environment,
            )?;
            let ended = Moment::now();
            // The squash goes onto the base rather than onto the branch it landed,
            // so this push is the work being integrated whatever branch the payload
            // names.
            let kept = record_push(
                stream,
                &context.branch,
                &pushed,
                Some(&context.run_root),
                Phase::Integrate,
                None,
            )?;
            record_pre_push(stream, hooked, started, ended, &pushed);
            if !pushed.accepted() {
                // The tree this push was built in goes when this closure returns,
                // so the refusal must not send anybody to a path inside it.
                return Err(rejected(
                    &publishing(&context.branch),
                    &pushed,
                    &kept,
                    Some(&scratch_parent),
                ));
            }
            fast_forward_publication(publication, context.target.base())?;
            // The base received the squash when the push that put it there returned.
            let mut completed =
                object(json!({"identity": identity, "sha": sha, "base": context.target.base()}));
            gate_run::landed(&mut completed, Some(ended), &sha);
            // What the squash carried forward is what it closes.
            crate::closing::report(
                &mut completed,
                crate::closing::issues(&closing, gh::slug(&context.resolution.key).as_deref()),
            );
            stream.emit(EventKind::MergeCompleted, completed);
            stream.base_arrived(context.target.base(), &sha, &[context.branch.to_string()]);
            record_baselines(context, &sha, stream);
            Ok(PublishOutcome::Merged(Sha(sha)))
        })();
        git::worktree_remove(&context.repo, &scratch)?;
        let _ = std::fs::remove_dir_all(&scratch_parent);
        landed
    })();

    drop(turn);
    outcome
}

/// How a publication names the push it was refused, so the one refusal builder is
/// handed the same phrase from both of its call sites here.
fn publishing(branch: &Ref) -> String {
    format!("the publishing push of {branch:?}")
}

/// A push the merge path refused: what git said it was, everywhere the merge path's
/// own account of it can be read, and the end of that account.
///
/// [`Error::PushRejected`] rather than [`Error::GateFailed`]: the same exit code, and a
/// kind a caller can route on.
///
/// **The pointers are the point.** What the hook or the remote wrote is a run of the
/// repository's whole verification and does not belong inline, so `record_push`
/// stored it a moment earlier — as an artifact, and where the caller had a run root,
/// as a file that outlives the tree the publication was built in. This used to name
/// neither, and a refusal that reports git's three generic lines while the diagnosis
/// sits in two places nothing points at is a refusal an operator has to go searching
/// behind: one landing here cost an hour that way, to find four redundant comment
/// lines. So the failure names both, and each only where it exists.
///
/// It quotes an excerpt rather than the whole, because the whole is what the
/// pointers above are for; [`excerpt`] is where the bound and the end it is taken
/// from are reasoned about.
///
/// **A refusal that captured nothing is a different sentence.** There is no excerpt
/// to quote and no per-ref summary to name, so the two clauses above collapse into
/// prose that describes nothing — `rejected by the merge path: .` is what one
/// seventeen-minute publishing push was reported as, and its caller had to run the
/// whole gate again to learn anything. What is said instead is that the merge path
/// wrote nothing, and what the run itself reported: the exit status or the signal
/// that terminated the push, and any read of its pipes that stopped short. A
/// refusal that *did* capture output is reported exactly as it always was.
///
/// This is also what an *unclassified* rejection is reported as, deliberately: it
/// names the push and hands over git's own per-ref summary without deciding what
/// produced it. The fallback below it is for a failure that never reached a ref at
/// all — no credential, no remote — where git's last line is the whole answer.
///
/// `what` is the push, named as its own caller names it: the branch a publication
/// was landing, or the base a merge train advanced.
///
/// `removed` is the tree the push was built in where its caller removes that tree
/// before returning, and is what [`outliving`] scrubs the message of: every path
/// this refusal names has to be openable by the person reading it.
pub(crate) fn rejected(
    what: &str,
    pushed: &git::Pushed,
    kept: &Kept,
    removed: Option<&Path>,
) -> Error {
    let summary = pushed
        .refusal()
        .unwrap_or_else(|| pushed.output().lines().next_back().unwrap_or("").trim());
    // Said rather than left to be inferred. A refusal that names nowhere reads as one
    // that simply did not bother to; "there is nothing to go and read" and "there is,
    // and this failure has lost the address of it" are the same sentence to an
    // operator and different next moves. `record_push` has already said on stderr why
    // each store refused the bytes.
    let where_it_is = if kept.anywhere() {
        kept.evidence()
    } else {
        " What it wrote could not be stored anywhere, so the excerpt below is all that \
         survives of it."
            .to_owned()
    };
    let wrote = pushed.output().trim();
    let missing = host_prerequisite(wrote);
    let said = if wrote.is_empty() {
        String::new()
    } else {
        format!(
            " It said:\n{}",
            guidance::quoted_output(&excerpt(
                wrote,
                "the whole of it is where this refusal says"
            ))
        )
    };
    // The one case the sentence above cannot describe: nothing was captured, so
    // `summary` is empty and `said` is empty, and what an operator is handed reads
    // `rejected by the merge path: .` — which is how a seventeen-minute push was
    // reported, and why the whole gate had to be run again to learn anything about
    // it. The run's own account of itself is what is left, so it is said outright.
    if wrote.is_empty() && missing.is_none() {
        return Error::PushRejected {
            reason: outliving(
                &format!(
                    "{what} was rejected by the merge path, and the merge path wrote nothing: \
                     {diagnosis}.{where_it_is}",
                    diagnosis = diagnosis(pushed),
                ),
                removed,
            ),
        };
    }
    match missing {
        Some(missing) => Error::HostPrerequisite {
            reason: outliving(
                &format!(
                    "{what} was refused by the merge path because this host is missing a \
                     prerequisite: {missing}.{where_it_is}{said}",
                    missing = missing.trim_end_matches('.'),
                ),
                removed,
            ),
        },
        None => Error::PushRejected {
            reason: outliving(
                &format!("{what} was rejected by the merge path: {summary}.{where_it_is}{said}"),
                removed,
            ),
        },
    }
}

/// What the push's own run says about itself: how it ended, and any read of its
/// pipes that stopped short.
///
/// Both, and neither inferred from the other — a push terminated by a signal and a
/// push whose output this process could not read are different failures with
/// different next moves, and a push can be both. A refusal reaching here with no
/// diagnostics at all is one no `git push` produced, and says so rather than
/// claiming an ending nobody reported.
fn diagnosis(pushed: &git::Pushed) -> String {
    let Some(diagnostics) = pushed.diagnostics() else {
        return "nothing was recorded about how the push itself ended".to_owned();
    };
    let mut said = format!("the push {}", diagnostics.ended);
    if !diagnostics.read_failures.is_empty() {
        said.push_str(&format!(
            ", and its output could not be read whole ({})",
            diagnostics.read_failures.join("; "),
        ));
    }
    said
}

/// How a merge-path hook begins the one line saying a refusal is this host's rather
/// than the work's: a tool or a credential it needs is missing, and what follows the
/// marker says which and how to install it.
///
/// The contract's spelling, stated once. A hook prints it only for a failure that does
/// not depend on the tree being pushed, because the reader on the other side settles
/// such a refusal without sending anybody to change the work.
pub const HOST_PREREQUISITE_MARKER: &str = "onevcs: host-prerequisite:";

/// What a merge path's host-prerequisite line says is missing, where its output
/// carries one.
///
/// Read line by line, and the line has to *begin* with the marker — after the
/// `remote:` git puts before what a server-side hook printed — so a hook quoting the
/// marker in prose, or a test log mentioning it, is not read as one. A marker naming
/// nothing is not the line the contract describes, and the refusal is classified as
/// though it were absent.
fn host_prerequisite(output: &str) -> Option<&str> {
    output.lines().find_map(|line| {
        let line = line.trim();
        let line = line.strip_prefix("remote:").map_or(line, str::trim_start);
        line.strip_prefix(HOST_PREREQUISITE_MARKER)
            .map(str::trim)
            .filter(|missing| !missing.is_empty())
    })
}

/// The same refusal with every path into a tree that will not outlive this command
/// replaced by the fact that it did not.
///
/// A merge path keeps its own account where it runs — `.logs/nx.log` under the tree
/// the publishing push was built from is one real spelling — and says so in the
/// output quoted above. That tree is a scratch worktree removed before the command
/// returns, so the refusal named a path an operator opened and found nothing at,
/// while the same output sat under the publication's own retained gate logs, which
/// the sentence beside it already names. A path that is not there is worse than no
/// path: it is the one thing in a failure a reader trusts enough to go and open.
///
/// What is replaced is the whole path and not its prefix, because half of one still
/// reads as somewhere to look. Nothing else is touched — the preserved log and the
/// checkouts this names are under neither this tree nor any other that is going.
fn outliving(reason: &str, removed: Option<&Path>) -> String {
    let Some(removed) = removed else {
        return reason.to_owned();
    };
    let doomed = removed.display().to_string();
    if doomed.is_empty() {
        return reason.to_owned();
    }
    let mut left = reason;
    let mut answer = String::with_capacity(reason.len());
    while let Some(at) = left.find(&doomed) {
        answer.push_str(&left[..at]);
        let rest = &left[at..];
        // To the end of the path and no further: a path ends where the prose around
        // it resumes, and the sentence-final stop of the line it sits in is prose.
        let end = rest
            .find(|c: char| c.is_whitespace() || ENDS_A_PATH.contains(&c))
            .unwrap_or(rest.len());
        let end = rest[..end].trim_end_matches('.').len().max(doomed.len());
        answer.push_str(GONE);
        left = &rest[end..];
    }
    answer.push_str(left);
    answer
}

/// What a path is quoted or punctuated with once it is over, in the prose a merge
/// path writes around one.
const ENDS_A_PATH: [char; 6] = [')', '"', '\'', '`', ',', ';'];

/// What stands where such a path stood: not a path, and the reason it is not.
const GONE: &str = "(gone with the publication worktree this ran in)";

/// Why git turned a leased push down, when the lease is what it turned down.
///
/// The two are told apart because the operator's next move differs: one branch has
/// somebody else's work on it to reconcile with, and the other has nothing on the
/// host at all.
enum Declined {
    /// The branch is on the host at a commit this run never saw.
    Moved(git::ObjectId),
    /// The host has no branch of that name any more.
    Gone,
}

/// Whether git turned this push down *because the lease was stale*, decided from
/// what git and the remote report and never from the prose beside it.
///
/// Two structural facts have to agree, because neither alone is enough. git has to
/// have declined this very ref: its `--porcelain` line for the branch carries the
/// `!` flag, which rules out a push that failed before any ref was negotiated. And
/// the lease has to be genuinely stale: `--force-with-lease=<branch>:<seen>` is
/// declined exactly when the remote's value for the branch is not `<seen>`, so the
/// remote's own answer to "where is this branch" settles whether that is what
/// happened. A remote that will not say answers `None`, leaving the rejection
/// unclassified — assuming a stale lease from an answer nobody gave is the same
/// mistake as reading it out of a message a locale could translate.
fn declined_the_lease(
    context: &Context<'_>,
    pushed: &git::Pushed,
    replaced: &str,
    environment: &[(String, String)],
) -> Result<Option<Declined>> {
    if !pushed.refused_branch(&context.branch) {
        return Ok(None);
    }
    Ok(
        match git::remote_tip(&context.worktree, "origin", &context.branch, environment)? {
            git::RemoteTip::At(tip) if tip.as_str() == replaced => None,
            git::RemoteTip::At(tip) => Some(Declined::Moved(tip)),
            // The host no longer has the branch at all, which is not where this run
            // last saw it either — the lease named a commit, and git declines it
            // against a ref that is gone just as it does against one that moved.
            git::RemoteTip::Absent => Some(Declined::Gone),
            git::RemoteTip::Unknown => None,
        },
    )
}

/// Push the branch, open or adopt its change request, and ask the host to land it.
fn publish_as_change(
    context: &Context<'_>,
    stream: &mut Stream,
    subject: &str,
    head: &git::ObjectId,
    environment: &[(String, String)],
    push: Push,
) -> Result<PublishOutcome> {
    // Input, rejected at its boundary rather than half way through the watch below,
    // where the branch would already be on the remote and the refusal would read as a
    // merge path nobody could verify.
    refuse_an_unhosted_identity(&context.resolution.key)?;
    if let Some(reason) = &context.draft {
        if let Some(refusal) = refuse_a_draft_over_a_reviewed_change(context, reason) {
            return Err(refusal);
        }
    }
    // Every change policy watches its checks now, `change-open` included, so every one
    // is held to the knobs that bound the watch — before anything is pushed.
    context.checks_wait.effective()?;
    gh::checks_poll()?;
    crate::host::check_source_names_a_source()?;
    if !context.drafts.disabled {
        gh::draft_grace()?;
    }

    // A branch this publication replayed is not a descendant of the one the host has
    // for it — the change below's commits are gone from it — so the push replaces one
    // commit and no other, and git refuses it if the host is anywhere else. Every
    // other publication pushes as it always has: forward or not at all.
    let replacing = match &push {
        Push::Replacing { replaced } => Some(replaced.as_str()),
        Push::Forward => None,
    };
    if context.cancellation.is_cancelled() {
        return Err(cancelled_while(&format!(
            "it prepared {:?} and before anything was pushed",
            context.branch
        )));
    }
    // A publication of the same session again after the last one's push landed and
    // its host reads did not — the `pushed-unverified` ending, which a caller answers
    // by publishing again — finds nothing to push: the merge path already ruled on
    // this head, and origin still has it. Pushing again ran the `pre-push` gate a
    // second time and recorded a second `push` for one change.
    if replacing.is_none() && already_pushed(context, head) {
        eprintln!(
            "onevcs: {branch:?} is on origin at the head its last accepted push verified, \
             against the same {base:?} and the same verification inputs; it is not pushed again",
            branch = context.branch,
            base = context.target.base(),
        );
    } else {
        push_the_branch(context, stream, head, environment, replacing)?;
    }

    // Everything past here reads the *host*, and the push above has already reached
    // the remote: from this point a failure is a merge path this build could not
    // read rather than a publication that never landed. The commit is the one that
    // was pinned, screened and pushed — never the branch read again, which its worker
    // may have moved since, and whose new commits nothing screened or pushed.
    // A push the caller's cancellation stopped before the branch reached origin ended
    // the publication above. One that reached it — whether it returned on its own or
    // was stopped after the update landed — is answered here, saying so, before
    // anything on the host is opened or watched.
    if context.cancellation.is_cancelled() {
        return Err(cancelled_while(&format!(
            "its publishing push ran; {:?} is on origin at {head}",
            context.branch,
        )));
    }
    if let Some(adopt) = &context.adopt {
        return Ok(land_deferred(context, stream, adopt));
    }
    // The commit the watch decides *which* of the host's checks are about this
    // publication by is the one pinned and pushed, so the branch moving — or vanishing —
    // in the worktree after the push cannot point the watch at anything else.
    land_as_change(context, stream, subject, &Sha(head.to_string()))
        .map_err(|unread| unverified(context, Some(head.as_str()), unread))
}

/// What verifying the branch at `head` would read now: the base commit it is compared
/// against and every other input [`crate::verified::inputs`] names. `None` where any of
/// it cannot be read, which nothing may be taken as matching.
fn verification_at(context: &Context<'_>, head: &git::ObjectId) -> Option<crate::verified::Pushed> {
    let base = context.target.base();
    let base_commit = git::tip(&context.repo, &vcs::base_ref(&context.repo, base))?;
    let inputs = git::configured_hooks(&context.worktree)
        .and_then(|hooks| crate::verified::inputs(hooks.as_deref(), base, &context.provenance))
        .ok()?;
    Some(crate::verified::Pushed {
        identity: context.resolution.key.clone(),
        branch: context.branch.to_string(),
        tip: Sha(head.to_string()),
        base: base.to_string(),
        base_commit: Sha(base_commit),
        inputs,
    })
}

/// Whether the push this publication is about to make would only repeat the last one
/// the merge path accepted for this branch: the branch is at the tip that push
/// recorded, verification would read the same base commit and the same inputs, and
/// origin still has the branch at that tip.
///
/// Every way of not knowing answers `false`, which pushes as every publication always
/// has: no record, a record that differs in anything, inputs that cannot be read, an
/// origin that will not say where the branch is.
fn already_pushed(context: &Context<'_>, head: &git::ObjectId) -> bool {
    if !verification_at(context, head).is_some_and(|now| now.was_recorded()) {
        return false;
    }
    matches!(
        git::remote_tip(&context.worktree, "origin", &context.branch, &[]),
        Ok(git::RemoteTip::At(tip)) if tip == *head
    )
}

/// Run the publishing push of the branch, the `pre-push` hook included, and record it —
/// refusing a push the merge path did not accept, and naming a declined lease as the
/// branch having moved on the host.
///
/// What a publication's first push and a re-sync's push after a moved base both run, so
/// the two cannot come to record or refuse a push differently.
fn push_the_branch(
    context: &Context<'_>,
    stream: &mut Stream,
    head: &git::ObjectId,
    environment: &[(String, String)],
    replacing: Option<&str>,
) -> Result<()> {
    let hooked = gate_run::runs_pre_push(&context.worktree);
    let started = Moment::now();
    // The pinned commit onto the branch's name, never the branch itself: git resolves
    // a branch refspec when the push starts, and a commit made after the screen would
    // ride along with it.
    let pushed = publishing_push(
        context,
        &context.worktree,
        &format!("{head}:refs/heads/{}", context.branch),
        &context.branch,
        Some(head.as_str()),
        replacing,
        environment,
    )?;
    let ended = Moment::now();
    // The session's own branch, on its way to being proposed: the work being made.
    let kept = record_push(
        stream,
        &context.branch,
        &pushed,
        Some(&context.run_root),
        Phase::Development,
        Some(head.as_str()),
    )?;
    record_pre_push(stream, hooked, started, ended, &pushed);
    if pushed.accepted() {
        // What this push verified, so a publication of the same branch after a host read
        // that failed does not run the same verification over the same tree again.
        if let Some(verified) = verification_at(context, head) {
            verified.record();
        }
    }
    if !pushed.accepted() {
        // Which refusal this is depends on what git declined, and that is decided
        // from what git and the host *report* rather than from the sentence either
        // wrote. A declined lease means somebody else's commit is on this branch
        // while the work here is a replay that would have written over it. Every
        // other rejection of the same push is what it has always been — a
        // credential, a hook, or the host's own policy — and so is every rejection
        // this cannot tell apart: reading one of those as a branch that moved would
        // send an operator to reconcile histories that never diverged.
        let declined = match replacing {
            Some(replaced) => declined_the_lease(context, &pushed, replaced, environment)?,
            None => None,
        };
        let (Some(replaced), Some(declined)) = (replacing, declined) else {
            // The session's own worktree, which outlives this command: what it
            // wrote about itself stays readable.
            return Err(rejected(&publishing(&context.branch), &pushed, &kept, None));
        };
        let branch = &context.branch;
        let base = context.target.base();
        let command = guidance::command([
            "onevcs",
            "publish-branch",
            branch,
            "--repo",
            &context.resolution.publication.to_string_lossy(),
        ]);
        return Err(Error::SyncConflict {
            // What the host has instead is what the operator has to do something
            // about, so the refusal says which of the two it is rather than one
            // sentence that is only true of the commoner one.
            reason: match declined {
                Declined::Moved(tip) => format!(
                    "{branch:?} moved on the host since this run last had it at {replaced} — it \
                     is at {tip} now — and this publication replayed it onto {base:?}, so pushing \
                     would replace whatever was pushed there in between. Nothing was overwritten \
                     and the branch is retained. Reconcile the two — fetch {branch}, and replay \
                     or merge what the host has into it — and then land it with `{command}`",
                    tip = tip.as_str(),
                ),
                Declined::Gone => format!(
                    "{branch:?} is gone from the host, which this run last had at {replaced}, and \
                     this publication replayed it onto {base:?} — so the push would put a branch \
                     back that somebody deleted, out of a history nobody there has seen. Nothing \
                     was pushed and the branch is retained. Fetch {branch} so this run sees the \
                     host as it stands — every fetch here prunes — and then land it with \
                     `{command}`"
                ),
            },
        });
    }
    Ok(())
}

/// End a deferred publication once its push is accepted: the change request it adopts
/// is recorded as this publication's, and nothing at all is asked of the host.
///
/// The `change-opened` it records is the one a watched publication records, less the
/// author — which only the host could say — so `status`, `landing_status` and a later
/// deferred publication read this one's change request exactly as they read a watched
/// one's. Beside it, a `change-drafted` of kind `kept-for-review` whose `checks` is
/// `unchecked`: the draft's reason is now this publication's, which read no verdict.
fn land_deferred(context: &Context<'_>, stream: &mut Stream, adopt: &Url) -> PublishOutcome {
    let number = adopt
        .path_segments()
        .and_then(|mut segments| segments.nth(3))
        .unwrap_or_default()
        .to_owned();
    stream.emit(
        EventKind::ChangeOpened,
        object(json!({
            "url": adopt.to_string(),
            "host": "github",
            "id": number,
            "base": context.target.base().to_string(),
        })),
    );
    // A republication of a draft held for review records its own reason, and says it
    // read nothing of the checks: otherwise the reason the first publication recorded —
    // green, or awaiting checks — would go on standing for commits nothing watched.
    stream.emit(
        EventKind::ChangeDrafted,
        object(json!({
            "url": adopt.to_string(),
            "id": number,
            "base": context.target.base().to_string(),
            "kind": crate::status::KEPT_FOR_REVIEW,
            "checks": crate::status::ReviewChecks::Unchecked,
        })),
    );
    crate::standings::record_head(adopt, &context.branch);
    PublishOutcome::ChangeReviewDraftUnchecked(adopt.clone())
}

/// Run a publishing push the caller's cancellation can stop, and answer what it came to.
///
/// The cancellation is asked for as long as the push runs, its `pre-push` hook — the
/// repository's whole gate — included, and the first time it says so the push, the
/// hook and every process the hook started are stopped and reaped. Whether that came
/// in time is then asked of origin rather than assumed: where `remote_branch` is at
/// `pushing`, the update landed before the push was stopped, and the landing is kept
/// and reported as the accepted push it was — never claimed prevented, and never
/// undone. Anywhere else nothing reached it, and the publication ends as
/// [`FailureKind::Cancelled`] with the branch and the session left as every
/// cancellation leaves them. An origin that cannot say is reported as exactly that.
fn publishing_push(
    context: &Context<'_>,
    cwd: &Path,
    refspec: &str,
    remote_branch: &str,
    pushing: Option<&str>,
    replacing: Option<&str>,
    environment: &[(String, String)],
) -> Result<git::Pushed> {
    let stop = || context.cancellation.is_cancelled();
    let (output, teardown) =
        match git::push_replacing(cwd, refspec, "origin", replacing, environment, &stop)? {
            git::Pushing::Ran(pushed) => return Ok(pushed),
            git::Pushing::Stopped { output, teardown } => (output, teardown),
        };
    let branch = &context.branch;
    // What was stopped is said as it was: the whole tree only where its end was
    // confirmed, and otherwise that some of it may still be running, and why.
    let stopped = match &teardown {
        Ok(()) => {
            "the push, its pre-push hook and every process the hook started were stopped".to_owned()
        }
        Err(why) => format!(
            "the push was stopped, but that every process it and its pre-push hook started \
             went with it could not be confirmed ({why}), so some may still be running"
        ),
    };
    // An origin that cannot be asked is the third answer below, never a refusal: the
    // push was stopped either way, and what is owed is whether it landed.
    let tip = git::remote_tip(cwd, "origin", remote_branch, environment)
        .unwrap_or(git::RemoteTip::Unknown);
    match (tip, pushing) {
        (git::RemoteTip::At(tip), Some(pushing)) if tip.as_str() == pushing => {
            // The landing is the outcome; a tree that may outlive it is said beside it.
            if teardown.is_err() {
                eprintln!("onevcs: warning: {branch:?} reached origin, and then {stopped}");
            }
            Ok(git::Pushed::Accepted { output })
        }
        (git::RemoteTip::At(_) | git::RemoteTip::Absent, Some(_)) => {
            Err(cancelled_while(&format!(
                "the publishing push of {branch:?} ran; {stopped} before origin's \
                 {remote_branch:?} took it"
            )))
        }
        _ => Err(cancelled_while(&format!(
            "the publishing push of {branch:?} ran, and {stopped}; whether origin's \
             {remote_branch:?} took the update first could not be read, so read it on origin \
             before publishing again"
        ))),
    }
}

/// Refuse an identity that has no host at all, before anything is pushed.
///
/// Half of [`change_host`]'s question, and only that half: a **hosted** identity this
/// build has no implementation for is left until after the push, because there the
/// branch reaching the origin is not what is missing, and `edges.rs` holds that.
fn refuse_an_unhosted_identity(identity: &str) -> Result<()> {
    match change_host(identity) {
        Ok(_) | Err(Error::NotImplemented { .. }) => Ok(()),
        Err(no_host) => Err(no_host),
    }
}

/// A push that reached the remote and a merge path that could not then be read,
/// reported as the one thing it is rather than as a publication that failed.
///
/// This covers the answers nobody got. What passes through is every failure the
/// contract already fixes a kind for — [`Error::GateFailed`] included, which it fixes
/// for a host that took a merge and then reported it unperformed: that shares this
/// defect's shape, and re-pointing a meaning is an amendment somebody approves. A
/// conflict the host confirmed and a caller's cancellation pass through too: both are
/// answers, and neither is a merge path that could not be read.
fn unverified(context: &Context<'_>, pushed_at: Option<&str>, unread: Error) -> Error {
    match unread {
        verdict @ (Error::ChecksFailed { .. }
        | Error::ChecksUnsettled { .. }
        | Error::GateFailed { .. }
        | Error::NotImplemented { .. }
        | Error::SyncConflict { .. }
        | Error::Cancelled { .. }) => verdict,
        unread => Error::PushedUnverified {
            reason: format!(
                "{branch:?} is on origin{at} and the merge path could not be read: {said}. The \
                 work reached the remote, so re-publishing it would repeat what already landed \
                 there — {READ_THE_HOST}{landing}",
                branch = context.branch,
                at = pushed_at.map_or_else(String::new, |sha| format!(" at {sha}")),
                said = match gh::Unanswered::of(&unread) {
                    Some(unanswered) => format!(
                        "{}, through the whole of the watch's bound ({})",
                        unanswered.said, unanswered.detail
                    ),
                    None => unread.to_string(),
                },
                landing = landing_once_answered(context),
            ),
        },
    }
}

/// Where a `pushed-unverified` reason stops describing what happened and begins naming
/// how to land the branch — which [`relanded`] replaces once the branch is where the
/// next command will find it.
const READ_THE_HOST: &str = "read the change request on the host, and ";

/// `reason`, a `pushed-unverified` reason this module wrote for `context`, with its
/// landing command decided again now: a branch-keyed verb hands its branch back to the
/// checkout it read it from only after the publication has ended, and what `onevcs
/// status` names for the branch is decided by the copy that hand-back left there.
pub(crate) fn relanded(context: &Context<'_>, reason: &str) -> String {
    match reason.split_once(READ_THE_HOST) {
        Some((what, _)) => format!("{what}{READ_THE_HOST}{}", landing_once_answered(context)),
        None => reason.to_owned(),
    }
}

/// How to land a branch whose push reached the origin and whose merge path could not
/// be read, as `onevcs status` (the library's `work_status`) would name it for that branch: the verb its provenance
/// and its session decide, through the one decision that makes — never a verb the
/// branch then refuses.
fn landing_once_answered(context: &Context<'_>) -> String {
    let status = guidance::command(["onevcs", "status", &context.branch]);
    let next = crate::store::load().and_then(|registry| {
        crate::status::next_without_the_host(&registry, &context.resolution.key, &context.branch)
    });
    match next {
        Ok(crate::status::NextReport {
            command: Some(command),
            because,
        }) => format!("land the branch with `{command}` once the host answers ({because})"),
        Ok(crate::status::NextReport {
            command: None,
            because,
        }) => format!("`{status}` names no command that lands it now: {because}"),
        // llmlint: ignore[changed_behavior_has_e2e] the publication has just resolved this
        // identity and branch from the same registry, so no state the CLI can arrange makes
        // the read fail here; the branch is the fail-safe that keeps a refusal from naming a
        // verb nobody decided, and it names the command that decides it.
        Err(failure) => format!(
            "run `{status}` once the host answers for the command that lands it, which could \
             not be decided here: {failure}"
        ),
    }
}

/// Open or adopt the change request for a branch **already on the remote**, and ask
/// the host to land it.
///
/// Separate from the push above so that what every failure in here has in common is a
/// property of the function rather than a comment somebody has to keep true.
///
/// **The draft lifecycle** is here. A publication carrying no [`DraftReason`] opens its
/// change request as a draft while the pushed commit's required checks run, records
/// `change-drafted` with `kind: "awaiting-checks"`, and once they settle lifts or keeps
/// it by the policy's row of [`policy::GreenDraft`]: every change policy watches, and
/// the lift comes **before** the merge is armed or asked for, because a host will do
/// neither to a draft. Adopting a draft is the same — it is not lifted on the spot but
/// watched into a lift or a keep. Adopting a change the host holds ready never
/// re-drafts it: the lift is one-way. `drafts: {disabled: true}` opens ready and lifts
/// an adopted draft at once, as before the lifecycle.
fn land_as_change(
    context: &Context<'_>,
    stream: &mut Stream,
    subject: &str,
    pushed: &Sha,
) -> Result<PublishOutcome> {
    // The push has just landed, which is when the watch's bound begins: every request
    // the host does not answer from here is waited out inside it.
    let pushed_since = std::time::Instant::now();
    let slug = change_host(&context.resolution.key)?;
    let host = context.hosting.for_repo(&slug)?;
    let host = crate::patience::Patient::new(
        host.as_ref(),
        stream,
        context.cancellation,
        context.checks_wait.effective()?.value.get(),
        pushed_since,
    );
    // Who the host believes is calling travels with the change: a change request
    // opened by an identity nobody expected is the thing an operator reads this to
    // find out.
    let author = host.authenticated_user()?;
    let lifecycle = !context.drafts.disabled;

    // The head's change request whatever its base: one somebody moved onto another
    // parent is still this head's, and is moved back rather than joined by a second.
    let existing =
        crate::host::the_open_change_from(&host, &context.branch, context.target.base())?;
    // Whether the host already held this change request: with the lifecycle off,
    // that decides whether there can be a draft to lift, since a change this
    // publication just opened without a reason is one nobody drafted.
    let adopted = existing.is_some();
    let change = match existing {
        Some(change) => onto_the_resolved_base(context, &host, stream, change)?,
        // Asked immediately before the effect: a publication cancelled while it read the
        // host opens no change request.
        None if context.cancellation.is_cancelled() => {
            return Err(cancelled_while(&format!(
                "its publishing push ran and {:?} is on origin at {}, and no change request \
                 was opened",
                context.branch, pushed.0
            )))
        }
        None => host.open_change(ChangeSpec {
            head: context.branch.to_string(),
            base: context.target.base().to_string(),
            title: subject.to_owned(),
            // Exactly what the caller passed, or nothing. The caller is the layer
            // that knows what the change is for; this one only knows the branch,
            // and everything it could say from that the title already says.
            body: context.body.clone(),
            // The reason travels to the host so that the host can open it as a
            // draft, and no further: what the host renders of a draft is the state,
            // never the reason. The reason is recorded below, on the stream.
            draft: context.draft.clone(),
            // No reason, and the lifecycle on: a draft while the checks run.
            draft_awaiting_checks: lifecycle && context.draft.is_none(),
        })?,
    };
    record_boundary(context, &change, pushed);
    land_opened_change(context, stream, &host, &author, &change, adopted, pushed)
}

/// The change request a publication adopted, on the base the publication resolved.
///
/// A change already there is taken as it is. One somebody moved onto another parent —
/// by hand, or by a restack that retargeted it — is moved back in one write, carrying
/// the publication's description where it was given one, and is the same change request
/// afterwards: its number, its review and its draft state stay. A host that refuses the
/// move is the publication's refusal, and nothing is opened in its place, because a
/// second change request from the same head is the duplicate this exists to prevent.
fn onto_the_resolved_base(
    context: &Context<'_>,
    host: &dyn RemoteHost,
    stream: &mut Stream,
    change: ChangeRequest,
) -> Result<ChangeRequest> {
    let base = context.target.base().to_string();
    let base = base.as_str();
    if change.base == base {
        return Ok(change);
    }
    // llmlint: ignore[changed_behavior_has_e2e] a cancellation that lands between the
    // listing and this write has no instant a journey can arrange through the binary, and
    // waiting for one would make the journey a race. It is the rule every effect of a
    // publication follows (ask immediately before it), which the cancellation journeys in
    // `tests/e2e/publication_watch.rs` drive at the push; this applies it to the one
    // other write this path makes.
    if context.cancellation.is_cancelled() {
        return Err(cancelled_while(&format!(
            "its publishing push ran and {:?} is on origin, and {} was not moved from {:?} \
             onto {base:?}",
            context.branch, change.url, change.base
        )));
    }
    // Only the host's refusal is reworded: an unimplemented seam, a cancellation or a
    // missing prerequisite keeps its own kind, and with it its own exit code.
    host.retarget_change(&change.id, base, context.body.as_deref())
        .map_err(|refused| match refused {
            Error::Invalid { reason: refused } => crate::error::invalid(format!(
                "{url} is {branch:?}'s open change request, into {from:?}, and the host refused \
                 moving it onto {base:?}, which this publication resolved: {refused}. No other \
                 change request was opened for the branch: move {url} onto {base:?} on the host, \
                 or close it, then publish again",
                url = change.url,
                branch = context.branch,
                from = change.base,
            )),
            typed => typed,
        })?;
    stream.emit(
        EventKind::ChangeRetargeted,
        object(crate::standings::retargeted_payload(
            &change.url,
            &change.base,
            base,
            crate::standings::RetargetOutcome::Retargeted,
            context.body.is_some(),
        )),
    );
    Ok(ChangeRequest {
        base: base.to_owned(),
        ..change
    })
}

/// Resume a publication whose verification already passed, at its hosted checks.
///
/// What `publish-branch` hands a change request it found exactly at the boundary it
/// recorded (`verified.rs`): nothing is fetched, synced, or pushed, and the change is
/// taken from there by the same code a first publication runs once it has pushed and
/// opened one — the same outcomes, the same events, and a red check ending it as one
/// does there. It is an adopted change, because it is one: the host already held it.
pub(crate) fn resume(
    context: &Context<'_>,
    change: &ChangeRequest,
    pushed: &Sha,
    stream: &mut Stream,
) -> Result<PublishOutcome> {
    let _about = crate::usage::about(&context.resolution.key, Some(&context.branch));
    crate::host::within_one_operation(|| resume_within(context, change, pushed, stream))
}

fn resume_within(
    context: &Context<'_>,
    change: &ChangeRequest,
    pushed: &Sha,
    stream: &mut Stream,
) -> Result<PublishOutcome> {
    context.checks_wait.effective()?;
    gh::checks_poll()?;
    crate::host::check_source_names_a_source()?;
    if !context.drafts.disabled {
        gh::draft_grace()?;
    }
    // A resumed publication is an attempt of its own, whose one gate is the watch.
    stream.begin_attempt();
    // Held again, under this resumption's own scope: what it may land under — a title,
    // a body — is new, and the commits are screened once more for the same reason.
    let compared = format!("origin/{}", context.target.base());
    // llmlint: ignore-block[changed_behavior_has_e2e] uncovered: `verified::Boundary`
    // refuses a record whose tip is not a commit id before any resume reaches here, so
    // no journey can hand this one; the refusal keeps the screen typed to a commit.
    let head = git::ObjectId::parse(&pushed.0).ok_or_else(|| {
        crate::error::invalid(format!(
            "the verified head {:?} recorded for {:?} is not a commit id",
            pushed.0, context.branch
        ))
    })?;
    // llmlint: ignore-end[changed_behavior_has_e2e]
    hold_to_the_boundary(
        context,
        &compared,
        &head,
        context.title.as_deref(),
        Body::AsGiven,
    )?;
    // A first publication's push names the branch and the head on its stream, and that
    // is what resolves its change request's URL and its landing back to the work. A
    // resumed one pushes nothing and its stream may hold nothing else, so it names
    // them here, before anything is recorded against its change request.
    stream.emit(
        EventKind::PublicationResumed,
        object(json!({
            "branch": context.branch,
            "head": pushed.0,
            "base": context.target.base(),
            "change_url": change.url.to_string(),
        })),
    );
    let resumed_since = std::time::Instant::now();
    (|| -> Result<PublishOutcome> {
        let slug = change_host(&context.resolution.key)?;
        let host = context.hosting.for_repo(&slug)?;
        let host = crate::patience::Patient::new(
            host.as_ref(),
            stream,
            context.cancellation,
            context.checks_wait.effective()?.value.get(),
            resumed_since,
        );
        let author = host.authenticated_user()?;
        land_opened_change(context, stream, &host, &author, change, true, pushed)
    })()
    .map_err(|unread| unverified(context, Some(&pushed.0), unread))
}

/// Record the boundary a publication's verification passed at, once its change
/// request is open: the push that verified the branch has been accepted by the time
/// anything here runs. Best effort, as every record of something that already
/// happened is.
fn record_boundary(context: &Context<'_>, change: &ChangeRequest, pushed: &Sha) {
    let base = context.target.base();
    let Some(base_commit) = git::tip(&context.repo, &vcs::base_ref(&context.repo, base)) else {
        return;
    };
    let inputs = git::configured_hooks(&context.worktree)
        .and_then(|hooks| crate::verified::inputs(hooks.as_deref(), base, &context.provenance));
    let inputs = match inputs {
        Ok(inputs) => inputs,
        Err(failure) => {
            eprintln!(
                "onevcs: warning: what verified {branch:?} could not be read back, so publishing \
                 it again verifies it again: {failure}",
                branch = context.branch,
            );
            return;
        }
    };
    crate::verified::Boundary {
        identity: context.resolution.key.clone(),
        branch: context.branch.to_string(),
        tip: pushed.clone(),
        base: base.to_string(),
        base_commit: Sha(base_commit),
        inputs,
        change: change.id.clone(),
        change_url: change.url.clone(),
        // Carried over from the record this one replaces: publishing the same head again
        // starts none of the runs an interrupted publication was still waiting for.
        awaiting: watched(context, change, pushed).awaiting(),
    }
    .record();
}

fn watched<'a>(
    context: &'a Context<'_>,
    change: &'a ChangeRequest,
    pushed: &'a Sha,
) -> crate::verified::Watched<'a> {
    crate::verified::Watched {
        identity: &context.resolution.key,
        branch: &context.branch,
        tip: pushed,
        change: &change.id,
    }
}

/// Everything a change publication does once its change request is open on a pushed,
/// verified branch: watch its checks, lift or keep its draft, and land it under the
/// policy — one path for a first publication and for a resumed one.
fn land_opened_change(
    context: &Context<'_>,
    stream: &mut Stream,
    host: &dyn RemoteHost,
    author: &str,
    change: &ChangeRequest,
    adopted: bool,
    pushed: &Sha,
) -> Result<PublishOutcome> {
    let lifecycle = !context.drafts.disabled;
    stream.emit(
        EventKind::ChangeOpened,
        object(json!({
            "url": change.url.to_string(),
            "host": "github",
            "id": change.id.0,
            "base": change.base,
            "author": author,
        })),
    );

    if let Some(reason) = &context.draft {
        return hold_as_draft(context, host, change, reason, stream);
    }
    let drafted = if lifecycle {
        await_as_draft(host, change, stream)?
    } else {
        if adopted {
            lift_any_draft(host, change, stream)?;
        }
        false
    };

    let mut watcher = Watcher::new(context, host, change, pushed)?;
    if context.effective == MergePolicy::ChangeOpen {
        let green = policy::GreenDraft::of(context.effective, context.policy.approvals);
        // No merge is asked for, so the identity's merge queue is not taken: what
        // this waits for is the verdict a person reviews against, not a turn.
        if settle(&mut watcher, stream, drafted)? {
            if green == policy::GreenDraft::KeepForReview {
                // The verdict travels with the keep, so the record of a draft held
                // for review says what its own watch saw rather than leaving a reader
                // to find the settlement that preceded it.
                stream.emit(
                    EventKind::DraftKeptForReview,
                    object(json!({
                        "url": change.url.to_string(),
                        "id": change.id.0,
                        "base": change.base,
                        "checks": watcher
                            .verdict
                            .unwrap_or(crate::status::ReviewChecks::Passed),
                    })),
                );
                return Ok(PublishOutcome::ChangeReviewDraft(change.url.clone()));
            }
            lift_draft(host, change, stream)?;
        }
        return Ok(PublishOutcome::ChangeOpen(change.url.clone()));
    }

    // Everything automated is serialized against the identity, so two sessions of
    // one repository cannot ask the host to land two changes at once — and only that
    // is: the turn is taken once the change's checks have settled, outside it, so a
    // publication whose checks are still running never holds up one whose are green.
    let identity = lock::git_identity(&git::common_dir(&context.resolution.publication)?);
    let landing = Landing {
        context,
        host,
        change,
        identity: &identity,
        queues_on_elapse: context.effective == MergePolicy::ChangeAuto && !drafted,
    };
    // One bound covers every round, so a head re-synced again and again still ends.
    let since = watcher.started;
    let mut round = landing.round(watcher, stream, drafted)?;
    loop {
        let (pushed, armed) = match round {
            Round::Ended(outcome) => return Ok(outcome),
            Round::Again { pushed, armed } => (pushed, armed),
        };
        let mut watcher = Watcher::new(context, host, change, &pushed)?.since(since);
        watcher.armed = armed;
        // Whatever this change was, it is not a draft any more: a round ends in a
        // re-settlement only after the first one's settlement lifted it.
        round = landing.round(watcher, stream, false)?;
    }
}

/// One automated publication's landing, across the rounds it takes: what it lands, and
/// the identity whose merge turn serialises the merge.
struct Landing<'l, 'c> {
    context: &'l Context<'c>,
    host: &'l dyn RemoteHost,
    change: &'l ChangeRequest,
    identity: &'l str,
    /// Whether arming the merge on an elapsed wait records `merge-queued`: a ready
    /// `change-auto` change's, as it always has, because that policy hands the merge
    /// to the host's own clock and `status` reconciles a landing it asked for by it. A
    /// draft's and `change-direct`'s elapsed arming never recorded one, and still do not.
    queues_on_elapse: bool,
}

/// Where one round of an automated landing ended.
enum Round {
    Ended(PublishOutcome),
    /// What was settled no longer held under the merge turn, which was released without
    /// a merge: the change's checks settle again — outside the turn — on `pushed`.
    Again {
        /// The head the checks settle on next.
        pushed: Sha,
        /// Whether the host's merge is already armed on that head, by this
        /// publication's own wait for it.
        armed: bool,
    },
}

/// Why what a round settled no longer holds under the merge turn.
enum Moved {
    /// The host's branch is at another commit than the one whose checks settled.
    Head(git::ObjectId),
    /// The required checks on the settled head stopped letting it through: one is
    /// pending again, or red, or the host reports none about it any more.
    Checks,
    /// The base moved past what the change carries, and the host requires a change to
    /// be up to date with its base before it merges.
    Base(git::ObjectId),
}

impl Landing<'_, '_> {
    /// Settle the change's checks outside the merge turn, then take the turn,
    /// re-verify what settled, and merge — or release the turn without a merge where
    /// what settled no longer holds, answering the head to settle again.
    fn round(&self, mut watcher: Watcher<'_>, stream: &mut Stream, drafted: bool) -> Result<Round> {
        let Self { host, change, .. } = *self;
        let pushed = watcher.pushed.clone();
        // What is watched, and until when, follows the **merge policy** and nothing
        // else — least of all anything a repository *calls* its verification. Every
        // automated policy asks for a merge, so it waits for the checks the host says
        // block one first; a draft waits for its checks under either policy, because it
        // is lifted on their verdict and a host will neither merge a draft nor arm its
        // own merge on one.
        let settled = settle(&mut watcher, stream, drafted).and_then(|green_on_the_draft| {
            if green_on_the_draft {
                lift_draft(host, change, stream)?;
            }
            Ok(())
        });
        match settled {
            Ok(()) => {}
            // The wait elapsed with no required check red: the change is left armed to
            // merge itself where the host allows it, rather than stranded as a draft
            // nothing will lift. Arming asks for a merge, so it is done under the turn.
            Err(Error::ChecksUnsettled { reason }) if watcher.elapsed => {
                let turn = self.turn(stream)?;
                return self.on_elapse(&watcher, stream, reason, turn);
            }
            Err(other) => return Err(other),
        }

        let turn = self.turn(stream)?;
        if let Some(moved) = self.reverify(&mut watcher, stream)? {
            // Never settled again while the turn is held: another publication whose
            // checks are green lands meanwhile.
            drop(turn);
            // The merge stays armed where the head it was armed on is the one settled next.
            let armed = watcher.armed && matches!(moved, Moved::Checks);
            return self
                .resync(stream, &pushed, moved)
                .map(|pushed| Round::Again { pushed, armed });
        }
        stream.emit(EventKind::MergeQueued, self.queued(&turn));
        let watched = if self.context.effective == MergePolicy::ChangeAuto {
            await_the_merge(&mut watcher, stream)
        } else {
            merge_or_find_merged(
                host,
                change,
                &pushed,
                self.context.effective,
                self.context.cancellation,
            )
            .map(|merged| match merged {
                MergeOutcome::Merged(sha) => WatchEnded::Landed(sha),
                MergeOutcome::Queued => {
                    WatchEnded::Ended(PublishOutcome::Queued(change.url.clone()))
                }
                MergeOutcome::Open => {
                    WatchEnded::Ended(PublishOutcome::ChangeOpen(change.url.clone()))
                }
            })
        };
        match watched {
            Ok(WatchEnded::Landed(sha)) => self.landed(stream, &sha, turn).map(Round::Ended),
            Ok(WatchEnded::Ended(outcome)) => Ok(Round::Ended(outcome)),
            // The checks stopped letting it through while the host held the merge it was
            // armed for — on the head that settled, or because the host's branch moved
            // and its checks are now about another commit: either way they settle again
            // outside the turn, on the head the branch is at.
            Ok(WatchEnded::Resettle) => {
                drop(turn);
                let moved = match self.head_moved(&pushed)? {
                    Some(tip) => Moved::Head(tip),
                    None => Moved::Checks,
                };
                let armed = watcher.armed && matches!(moved, Moved::Checks);
                self.resync(stream, &pushed, moved)
                    .map(|pushed| Round::Again { pushed, armed })
            }
            Err(Error::ChecksUnsettled { reason }) if watcher.elapsed => {
                self.on_elapse(&watcher, stream, reason, turn)
            }
            Err(other) => Err(other),
        }
    }

    /// Take the identity's merge turn, recording the wait.
    fn turn(&self, stream: &mut Stream) -> Result<queue::Turn> {
        let turn = queue::turn(self.identity, self.context.cancellation)?;
        stream.emit(
            EventKind::LockWait,
            object(json!({
                "identity": self.identity,
                "elapsed": turn.waited.as_secs_f64(),
                "queue_position": turn.position,
            })),
        );
        stream.emit(
            EventKind::LockAcquired,
            object(json!({"identity": self.identity})),
        );
        Ok(turn)
    }

    /// The `merge-queued` payload: the change, asked to land under `turn`.
    fn queued(&self, turn: &queue::Turn) -> serde_json::Map<String, serde_json::Value> {
        object(json!({
            "identity": self.identity,
            "queue_position": turn.position,
            "url": self.change.url.to_string(),
        }))
    }

    /// End a round whose wait elapsed as [`arm_on_elapse`] decides, under the turn.
    fn on_elapse(
        &self,
        watcher: &Watcher<'_>,
        stream: &mut Stream,
        reason: String,
        turn: queue::Turn,
    ) -> Result<Round> {
        let elapsed = Elapsed {
            reason,
            already_armed: watcher.armed,
            awaiting: &watcher.awaiting_at_elapse,
            queued: self.queues_on_elapse.then(|| self.queued(&turn)),
        };
        match arm_on_elapse(
            self.host,
            self.change,
            watcher.pushed,
            stream,
            elapsed,
            self.context.cancellation,
        )? {
            WatchEnded::Landed(sha) => self.landed(stream, &sha, turn).map(Round::Ended),
            WatchEnded::Ended(outcome) => Ok(Round::Ended(outcome)),
            WatchEnded::Resettle => Ok(Round::Again {
                pushed: watcher.pushed.clone(),
                armed: watcher.armed,
            }),
        }
    }

    /// Re-verify, under the turn, what the round settled: the host's branch is still at
    /// the head whose checks settled, those checks still let it through, and — where the
    /// base moved past what the change carries — the host does not require a change to
    /// be up to date before it merges. `None` is all of that holding.
    ///
    /// The checks are read first and the branch after, so a push that lands between the
    /// two is seen as the moved head it is rather than as checks the host stopped
    /// reporting about the settled one.
    fn reverify(&self, watcher: &mut Watcher<'_>, stream: &mut Stream) -> Result<Option<Moved>> {
        let context = self.context;
        let reading = watcher.read(stream)?;
        let declared = watcher.declared().given(&reading);
        let through = match &reading.reported {
            Reported::About(checks) => {
                let about: Vec<&Check> = checks.iter().collect();
                lets_through(&standings(&about, &declared), &declared)
            }
            Reported::NotYet => false,
        };
        let pushed = &watcher.pushed.0;
        if let Some(tip) = self.head_moved(watcher.pushed)? {
            return Ok(Some(Moved::Head(tip)));
        }
        if !through {
            return Ok(Some(Moved::Checks));
        }
        let base = context.target.base();
        let base_tip = match git::remote_tip(&context.worktree, "origin", base, &[])? {
            git::RemoteTip::At(tip) => tip,
            git::RemoteTip::Absent | git::RemoteTip::Unknown => {
                return Err(crate::error::invalid(format!(
                    "where origin has {base:?} could not be read before {url} was merged, so \
                     whether it still carries its base is not known",
                    url = self.change.url,
                )))
            }
        };
        // A base commit the head carries is one this repository holds, so a tip it
        // cannot see is one the head does not carry.
        if git::known_to_reach(&context.repo, base_tip.as_str(), pushed)? {
            return Ok(None);
        }
        // A host that will not say is read as requiring it, which is what a sync of a
        // moved base reads it as too: merging the base is never the unsafe answer.
        if self.host.requires_up_to_date(base).unwrap_or(true) {
            return Ok(Some(Moved::Base(base_tip)));
        }
        Ok(None)
    }

    /// Where origin has the branch now, where that is not `pushed` — the head whose checks
    /// settled. A branch origin no longer has, or will not say where it has, is refused:
    /// nothing can show it is still what settled.
    fn head_moved(&self, pushed: &Sha) -> Result<Option<git::ObjectId>> {
        let context = self.context;
        match git::remote_tip(&context.worktree, "origin", &context.branch, &[])? {
            git::RemoteTip::At(tip) if tip.as_str() == pushed.0 => Ok(None),
            git::RemoteTip::At(tip) => Ok(Some(tip)),
            git::RemoteTip::Absent | git::RemoteTip::Unknown => {
                Err(crate::error::invalid(format!(
                    "where origin has {branch:?} could not be read before {url} was merged, so \
                 whether it is still at {pushed}, whose checks settled, is not known",
                    branch = context.branch,
                    url = self.change.url,
                    pushed = pushed.0,
                )))
            }
        }
    }

    /// Bring the branch to where it has to be for its checks to settle again, outside
    /// the turn, and answer the head they settle on.
    ///
    /// Checks that moved on the same head need nothing of the branch. A head the host's
    /// branch moved to is taken up where it carries the settled one — the branch is
    /// fast-forwarded to it — and a base that moved is merged in through the
    /// publication's own sync and pushed through its own push, the `pre-push` hook
    /// included. A resumed publication has no workspace of its own to sync in, so it
    /// ends there and says how to publish the branch again.
    fn resync(&self, stream: &mut Stream, pushed: &Sha, moved: Moved) -> Result<Sha> {
        let context = self.context;
        let url = &self.change.url;
        let because = match &moved {
            Moved::Checks => return Ok(pushed.clone()),
            Moved::Head(tip) => format!(
                "{branch:?} moved on the host from {from} to {tip} after its checks settled",
                branch = context.branch,
                from = pushed.0,
                tip = tip.as_str(),
            ),
            Moved::Base(tip) => format!(
                "{base:?} moved to {tip}, which {branch:?} at {from} does not carry, while its \
                 checks settled, and the host requires a change to be up to date with its base",
                base = context.target.base(),
                branch = context.branch,
                from = pushed.0,
                tip = tip.as_str(),
            ),
        };
        eprintln!("onevcs: {url} was not merged: {because}; its checks settle again first");
        if context.built == Built::Resumed {
            return Err(Error::SyncConflict {
                reason: format!(
                    "{because}, so {url} was not merged. This publication resumed a verified \
                     branch and has no workspace to sync it in — publish it again with `{}`",
                    guidance::command([
                        "onevcs",
                        "publish-branch",
                        &context.branch,
                        "--repo",
                        &context.resolution.publication.to_string_lossy(),
                    ]),
                ),
            });
        }
        if git::has_remote(&context.repo, "origin") {
            git::fetch(&context.repo, "origin")?;
            stream.emit(
                EventKind::Fetch,
                object(json!({"remote": "origin", "checkout": context.repo.display().to_string()})),
            );
        }
        if let Moved::Head(tip) = &moved {
            if !git::known_to_reach(&context.repo, &pushed.0, tip.as_str())? {
                return Err(Error::SyncConflict {
                    reason: format!(
                        "{because}, and {tip} does not carry {from}, so {url} was not merged and \
                         the branch is retained. Reconcile the two — fetch {branch}, and merge \
                         what the host has into it — and then land it with `{command}`",
                        from = pushed.0,
                        tip = tip.as_str(),
                        branch = context.branch,
                        command = guidance::command([
                            "onevcs",
                            "publish-branch",
                            &context.branch,
                            "--repo",
                            &context.resolution.publication.to_string_lossy(),
                        ]),
                    ),
                });
            }
            git::merge_ff_only(&context.worktree, tip.as_str())?;
        }
        let compared = vcs::base_ref(&context.repo, context.target.base());
        sync(context, stream, &compared, None)?;
        // llmlint: ignore-block[changed_behavior_has_e2e] uncovered: a worktree that will
        // not name the tip of the branch it has checked out, read the moment after `sync`
        // committed to it there. Nothing a journey can do between the two calls makes git
        // forget the branch; the refusal exists so a merge is never asked for at no head.
        let tip = git::pinned_commit(&context.worktree, &format!("refs/heads/{}", context.branch))
            .ok_or_else(|| {
                crate::error::invalid(format!(
                    "{:?} was synced and this worktree will not say which commit it is at",
                    context.branch
                ))
            })?;
        // llmlint: ignore-end[changed_behavior_has_e2e]
        // Held to the boundary whether or not a push follows: a head the host moved to
        // carries commits somebody else pushed, which this publication is about to ask
        // the host to merge, and nothing here screened them.
        hold_to_the_boundary(
            context,
            &compared,
            &tip,
            context.title.as_deref(),
            Body::AsGiven,
        )?;
        let on_origin = git::remote_tip(&context.worktree, "origin", &context.branch, &[])?;
        if !matches!(&on_origin, git::RemoteTip::At(at) if *at == tip) {
            let environment = merge_path::comparison_env("origin", context.target.base());
            push_the_branch(context, stream, &tip, &environment, None)?;
        }
        let pushed = Sha(tip.to_string());
        record_boundary(context, self.change, &pushed);
        Ok(pushed)
    }

    /// Everything a landing records once the host merged the change at `sha`, and the
    /// base synchronisation, still under `turn`, which is released once it is done.
    fn landed(&self, stream: &mut Stream, sha: &Sha, turn: queue::Turn) -> Result<PublishOutcome> {
        let Self {
            context,
            host,
            change,
            identity,
            ..
        } = *self;
        // When the base received it: the host's own merge time, and nothing where the
        // host cannot say. Never the moment this watch saw the merge, which is only
        // when somebody happened to ask, and never a time read from anywhere else.
        let landed_at = merge_time(host, change);
        // What the host said it closes, in the read that found it merged.
        let closes = crate::closing::heard_of(change.url.as_str())
            .map(crate::closing::Heard::issues)
            .unwrap_or_default();
        let mut merged = object(json!({"url": change.url.to_string(), "sha": sha.0}));
        gate_run::landed(&mut merged, landed_at, &sha.0);
        crate::closing::report(&mut merged, closes.clone());
        stream.emit(EventKind::ChangeMerged, merged);
        let mut completed = object(json!({"identity": identity, "sha": sha.0}));
        gate_run::landed(&mut completed, landed_at, &sha.0);
        crate::closing::report(&mut completed, closes);
        stream.emit(EventKind::MergeCompleted, completed);
        crate::verified::forget(&context.resolution.key, &context.branch);
        record_landing(context, sha);
        record_baselines(context, &sha.0, stream);
        let synchronised =
            fast_forward_publication(&context.resolution.publication, context.target.base());
        drop(turn);
        synchronised?;
        Ok(PublishOutcome::Merged(sha.clone()))
    }
}

/// Ask the host to merge the change, and where it refuses, whether it already has.
///
/// A change an earlier publication left armed is merged by the host on its own clock,
/// and that can happen between this publication's checks settling and its asking for
/// the merge — which the host then refuses, since there is nothing left to merge. So a
/// refusal is answered by the host's own record of the merge where it has one, and is
/// the refusal it was otherwise.
fn merge_or_find_merged(
    host: &dyn RemoteHost,
    change: &ChangeRequest,
    pushed: &Sha,
    policy: MergePolicy,
    cancellation: &dyn PublicationCancellation,
) -> Result<MergeOutcome> {
    match merge_at(host, change, pushed, policy, cancellation) {
        Ok(outcome) => Ok(outcome),
        Err(refused) => match host.merged_at(change) {
            Ok(Some(sha)) => Ok(MergeOutcome::Merged(sha)),
            _ => Err(refused),
        },
    }
}

/// Ask the host to merge `change` **at `pushed` and at no other head**, unless the
/// caller has cancelled.
///
/// The head is the commit this publication pinned, screened and pushed, handed to the
/// host as the one head it may merge: a branch somebody moved on the host after the
/// last read of it is refused by the host rather than merged, so content no screen
/// read cannot reach the base through this request. And a cancelled publication asks
/// for no merge at all — the cancellation is asked immediately before the effect.
fn merge_at(
    host: &dyn RemoteHost,
    change: &ChangeRequest,
    pushed: &Sha,
    policy: MergePolicy,
    cancellation: &dyn PublicationCancellation,
) -> Result<MergeOutcome> {
    if cancellation.is_cancelled() {
        return Err(cancelled_while(&format!(
            "{} was about to be merged at {}, and no merge was asked for",
            change.url, pushed.0
        )));
    }
    let at_head = ChangeRequest {
        head_sha: pushed.clone(),
        ..change.clone()
    };
    host.merge(&at_head, policy)
}

/// What a watch whose bound elapsed leaves for [`arm_on_elapse`] to decide on.
struct Elapsed<'w> {
    /// The `checks-unsettled` reason the bound's ending carries.
    reason: String,
    /// Whether the watch already armed the host's merge — `change-auto`'s merge watch.
    already_armed: bool,
    /// The skipped required checks that were still awaiting a run when the bound elapsed.
    awaiting: &'w Awaiting,
    /// The `merge-queued` payload recorded where this arms the merge — only where the
    /// publication records one for asking the host to land the change on its clock.
    queued: Option<serde_json::Map<String, serde_json::Value>>,
}

/// Where a `change-auto` or `change-direct` watch ended: the host merged the change at
/// a commit, or the publication ends here without a landing.
enum WatchEnded {
    /// The base received the change, at this commit.
    Landed(Sha),
    /// The publication ends with this outcome, and nothing landed.
    Ended(PublishOutcome),
    /// The required checks stopped letting the change through while the merge was
    /// awaited, and nothing landed: they settle again, outside the merge turn.
    Resettle,
}

/// What a `change-auto` or `change-direct` publication does when its wait for the
/// checks elapses with none of the required ones red: leave the change armed to merge
/// itself once they pass, where the host allows that.
///
/// Whether the repository allows auto-merge is asked **before anything is changed**,
/// so a host that does not allow it — or will not say — is left exactly as the
/// elapsed wait left it, a draft still a draft, and the refusal names why. One that
/// does has the draft awaiting its checks lifted (only that draft: a held or
/// release-awaiting one never reaches a watch) and then its merge armed, in that
/// order, since a host arms nothing on a draft. A merge `watch_the_merge` already
/// armed is not asked for again.
///
/// The publication ends as the `checks-unsettled` it always did, carrying the
/// [`ArmedMerge`] and saying the merge is armed, and `merge-armed` is recorded. A host
/// that merges at the moment it is armed — its checks passed in between — lands it
/// here, and the publication ends as any landing does.
///
/// A change one of whose skipped required checks still awaited a run when the wait elapsed
/// ([`Watcher::awaiting_a_run`]) is never lifted or armed: the host's auto-merge reads the
/// skip as satisfied, so it could merge before the run the lift starts replaces it. It is
/// left as it was, and the refusal names each such check. Any other skip is the host's own
/// verdict and holds nothing back.
fn arm_on_elapse(
    host: &dyn RemoteHost,
    change: &ChangeRequest,
    pushed: &Sha,
    stream: &mut Stream,
    elapsed: Elapsed<'_>,
    cancellation: &dyn PublicationCancellation,
) -> Result<WatchEnded> {
    let Elapsed {
        reason,
        already_armed,
        awaiting,
        queued,
    } = elapsed;
    if !awaiting.is_empty() {
        return Err(Error::ChecksUnsettled {
            reason: format!(
                "{reason}. Required check {skipped} concluded skipped, which the host's \
                 auto-merge would read as passed, so {url} is {left} — this publication lifted \
                 nothing and armed no merge for it",
                skipped = guidance::listed(&awaiting.keys().collect::<Vec<_>>()),
                url = change.url,
                left = if already_armed {
                    "left with the merge its watch had already armed"
                } else {
                    "left as it was"
                },
            ),
        });
    }
    if !already_armed {
        match host.allows_auto_merge() {
            Ok(true) => {}
            Ok(false) => {
                return Err(Error::ChecksUnsettled {
                    reason: format!(
                        "{reason}. The repository does not allow auto-merge, so {url} is left as \
                         it was — nothing lifted it or armed its merge; allow auto-merge on the \
                         repository, or publish the session again once its checks have passed",
                        url = change.url,
                    ),
                })
            }
            Err(unread) => {
                return Err(Error::ChecksUnsettled {
                    reason: format!(
                        "{reason}. Whether the repository allows auto-merge could not be read \
                         ({unread}), so {url} is left as it was — nothing lifted it or armed its \
                         merge; publish the session again once its checks have passed",
                        url = change.url,
                    ),
                })
            }
        }
        lift_any_draft(host, change, stream)?;
        if let Some(queued) = queued {
            stream.emit(EventKind::MergeQueued, queued);
        }
        if let MergeOutcome::Merged(sha) =
            merge_at(host, change, pushed, MergePolicy::ChangeAuto, cancellation)?
        {
            return Ok(WatchEnded::Landed(sha));
        }
    }
    stream.emit(
        EventKind::MergeArmed,
        object(json!({"url": change.url.to_string(), "head": pushed.0})),
    );
    Ok(WatchEnded::Ended(PublishOutcome::Failed {
        kind: FailureKind::ChecksUnsettled,
        reason: format!(
            "{}. Its merge is armed: the host lands {url} once its required checks pass, and \
             publishing the session again watches it",
            Error::ChecksUnsettled { reason },
            url = change.url,
        ),
        retained: None,
        armed: Some(ArmedMerge {
            change: change.url.clone(),
            head: pushed.0.clone(),
        }),
    }))
}

/// Whether the change a reasonless publication holds is a draft awaiting its checks,
/// recording it as one where it is.
///
/// Asked of the host rather than assumed from having asked for one, both for a change
/// this publication just opened — a host written before `draft_awaiting_checks`
/// opens it ready, and a ready change is watched as one — and for one it adopted,
/// whatever drafted it: a held draft, a release-awaiting one, or one an earlier red run
/// left awaiting its checks is watched into a lift or a keep rather than lifted on the
/// spot. A change the host holds **ready** is never asked to be a draft again, and
/// records nothing: lifting is one-way.
///
/// A host that was never taught to say whether it drafted anything has drafted
/// nothing this can lift, so it answers "not a draft" exactly as [`lift_any_draft`]
/// reads it; a host that could not say is a refusal.
fn await_as_draft(
    host: &dyn RemoteHost,
    change: &ChangeRequest,
    stream: &mut Stream,
) -> Result<bool> {
    match host.is_draft(change) {
        Ok(true) => {}
        Ok(false) | Err(Error::NotImplemented { .. }) => return Ok(false),
        Err(unreadable) => return Err(unreadable),
    }
    stream.emit(
        EventKind::ChangeDrafted,
        object(json!({
            "url": change.url.to_string(),
            "id": change.id.0,
            "base": change.base,
            "kind": AWAITING_CHECKS,
        })),
    );
    Ok(true)
}

/// The `kind` a `change-drafted` payload carries for a draft the lifecycle opened
/// while the checks run — the one kind that is no [`DraftReason`], because nobody
/// asked for it.
const AWAITING_CHECKS: &str = "awaiting-checks";

/// Hold a change request open as a draft, and record why.
///
/// The publication stops here under **every** change policy: a draft is unmergeable
/// in that state, so nothing below this asks the host to merge it, arms the host's
/// own merge on it, takes the identity's merge queue, or fast-forwards a base from
/// it. Which policy the identity publishes under decides what happens once the draft
/// is lifted, not what happens while it stands.
fn hold_as_draft(
    context: &Context<'_>,
    host: &dyn RemoteHost,
    change: &ChangeRequest,
    reason: &DraftReason,
    stream: &mut Stream,
) -> Result<PublishOutcome> {
    // Asked of the host rather than assumed from having said `--draft`, and the two
    // cases it separates are both real: a host whose `open_change` was written before
    // this field silently ignores it, and a change request already open for review is
    // one this crate will not put back into a draft — the seam has no method for it,
    // and inventing one would be a public item nobody approved. Either way the answer
    // is the same refusal, because either way the change on the host can land while
    // its caller believes it cannot.
    if !host.is_draft(change)? {
        return Err(already_open_for_review(context, change, reason));
    }
    // The publication record, and the only place the reason is written: see
    // [`DraftReason`].
    let mut payload = reason.fields();
    let fields = payload.as_object_mut().expect("the reason is an object");
    fields.insert("url".to_owned(), json!(change.url.to_string()));
    fields.insert("id".to_owned(), json!(change.id.0));
    fields.insert("base".to_owned(), json!(change.base));
    stream.emit(EventKind::ChangeDrafted, object(payload));
    Ok(PublishOutcome::ChangeDraft(change.url.clone()))
}

/// The refusal for a draft asked over a change request the host has open for review.
///
/// One sentence, two places: `hold_as_draft` reaches it once the change is adopted,
/// and the pre-push check below reaches it before anything is on the remote. A
/// refusal that read differently depending on which noticed first would be two rules
/// about one state.
fn already_open_for_review(
    context: &Context<'_>,
    change: &ChangeRequest,
    reason: &DraftReason,
) -> Error {
    crate::error::invalid(format!(
        "{url} is open for review on the host, and this publication asked for {asked}. A change \
         that is open can land, so reporting it as a draft would say the work is held back when \
         nothing is holding it. Lift nothing and publish {branch:?} without a draft, or close \
         that change request and publish again",
        url = change.url,
        asked = reason.asked_for(),
        branch = context.branch,
    ))
}

/// Refuse a draft over a change request the host already has open for review, before
/// anything reaches the remote.
///
/// The same question [`hold_as_draft`] asks after the change is adopted, asked at the
/// boundary as well — because everything past the publishing push is reported as a
/// merge path this build could not read, and this is not one of those. The merge path
/// ruled on the push perfectly well; what stopped the publication is a state the host
/// *answered*, and an operator told their push is unverified would go looking for a
/// failure that never happened.
///
/// **Only a definite answer refuses.** A host this build has no implementation for,
/// one that cannot be reached, and one that will not say whether a change is a draft
/// are each left exactly where they are met today — after the push, by the paths that
/// already handle them — so this can only ever move a refusal *earlier*, never invent
/// one. `hold_as_draft` stays the authoritative check for the same reason it existed
/// before this: a host may take `--draft` and open an ordinary change anyway.
fn refuse_a_draft_over_a_reviewed_change(
    context: &Context<'_>,
    reason: &DraftReason,
) -> Option<Error> {
    let host = change_host(&context.resolution.key)
        .ok()
        .and_then(|slug| context.hosting.for_repo(&slug).ok())?;
    // Any open change from the head, whatever its base, since that is the change this
    // publication would adopt — and several are a definite answer too, refused here
    // before the push rather than after it, naming each.
    let mut open =
        crate::host::open_changes_from(host.as_ref(), &context.branch, context.target.base())
            .ok()?;
    if open.len() > 1 {
        return Some(crate::host::several_open_from(&context.branch, &open));
    }
    let open = open.pop()?;
    match host.is_draft(&open) {
        Ok(false) => Some(already_open_for_review(context, &open, reason)),
        _ => None,
    }
}

/// Lift any draft on a change request, at once.
///
/// What `onevcs change ready` asks for, and what a publication carrying no
/// [`DraftReason`] does with a draft it adopts when the rules file says `drafts:
/// {disabled: true}` — the behaviour before the draft lifecycle. With the lifecycle
/// on, an adopted draft is watched into a lift or a keep instead (`await_as_draft`).
///
/// **Idempotent, because the host decides.** A change request that is not a draft is
/// asked for nothing, so a second publication after a lift makes no call and reports
/// exactly what the first one did.
///
/// Asked only of a change request the host already held. One this publication opened
/// moments ago, without a reason, is one nobody drafted — so a publication that
/// opens its own change request asks the host nothing extra, and every implementation
/// written against the earlier surface goes on publishing exactly as it did.
///
/// A host that cannot say is a host that was never taught to draft one, and it is
/// passed over rather than refused — `is_draft` is defaulted to
/// [`Error::NotImplemented`], so this is the answer every implementation written
/// against the earlier surface gives, and refusing it would break publications that
/// have nothing to do with drafts. The cost is bounded and safe in the one direction
/// that matters: a host that drafts a change and cannot be asked about it leaves the
/// draft standing, and a draft that stands is a change that does not land.
pub(crate) fn lift_any_draft(
    host: &dyn RemoteHost,
    change: &ChangeRequest,
    stream: &mut Stream,
) -> Result<()> {
    match host.is_draft(change) {
        Ok(true) => {}
        Ok(false) => return Ok(()),
        Err(Error::NotImplemented { .. }) => return Ok(()),
        Err(unreadable) => return Err(unreadable),
    }
    lift_draft(host, change, stream)
}

/// Ask the host to take a change it holds as a draft out of it, and record the lift.
///
/// The one place a lift is performed and recorded, whichever path decided on it: a
/// publication lifting on green checks or early, `onevcs change ready`, and a
/// publication under `drafts: {disabled: true}` lifting an adopted draft.
fn lift_draft(host: &dyn RemoteHost, change: &ChangeRequest, stream: &mut Stream) -> Result<()> {
    host.ready_for_review(change)?;
    stream.emit(
        EventKind::DraftLifted,
        object(json!({"url": change.url.to_string(), "id": change.id.0})),
    );
    Ok(())
}

/// Record the commit the host merged this change at, on the branch itself.
///
/// The most certain answer to "did this branch land": a landing that was *recorded*
/// rather than inferred from what the base happens to carry. The record is one
/// provenance trailer, `<prefix>Landed-Commit: <sha>`, under the same configured
/// prefix every other trailer this crate reads and writes uses — so a host that
/// spells its provenance differently reads its own landings and not somebody
/// else's. It goes on an otherwise empty commit, because the branch's content is
/// exactly what merged and a record that changed it would leave the branch
/// disagreeing with the base it has just reached.
///
/// Best effort, deliberately. The change has already merged by the time this runs,
/// and reporting the publication as failed because its own footnote could not be
/// written would be a worse lie than the missing line — the same rule the event
/// stream is written under. What went wrong is said on stderr, where the operator
/// running the command sees it.
fn record_landing(context: &Context<'_>, sha: &Sha) {
    if let Err(error) = write_landing(context, sha) {
        eprintln!(
            "onevcs: warning: {branch:?} merged at {merged}, and the landing was not recorded on \
             the branch: {error}",
            branch = context.branch,
            merged = sha.0,
        );
    }
    crate::decisions::refresh(&context.resolution.publication, &context.branch);
}

/// Record what each of this identity's **automated** release targets had at the
/// moment this change landed.
///
/// A baseline is what makes "has this change been released" answerable later: a
/// probe answering a strictly greater version afterwards is the release that
/// carries this work. It is captured here, at the landing, because a reading taken
/// any later cannot tell a release that carries this change from one that predates
/// it.
///
/// Nothing is probed for a human-step target, because there is nothing to probe —
/// what a landing starts for one of those is a wait a person ends. And nothing at
/// all happens for an identity with no release targets, which is every identity on
/// a host with no release-targets file.
///
/// Best effort, exactly as [`record_landing`] above is and for the same reason: the
/// change has already merged, and reporting the publication as failed because its
/// own baseline could not be captured would be a worse lie than the missing record.
fn record_baselines(context: &Context<'_>, sha: &str, stream: &mut Stream) {
    match crate::store::load() {
        Ok(registry) => {
            crate::release::record_baselines(&registry, &context.resolution.key, sha, stream)
        }
        Err(failure) => eprintln!(
            "onevcs: warning: the release baselines for {identity} at landing {sha} were not \
             captured: {failure}",
            identity = context.resolution.key,
        ),
    }
}

fn write_landing(context: &Context<'_>, sha: &Sha) -> Result<()> {
    let message = format!(
        "chore: record the landing of {branch}\n\n{key} {merged}",
        branch = context.branch,
        key = context.provenance.landed(),
        merged = sha.0,
    );
    if context.built == Built::Resumed {
        // Nothing was built for a resumed publication, so the branch's own checkout is
        // the repository it works in, and the record goes onto the branch there.
        git::commit_empty_on_branch(&context.repo, &context.branch, &message)?;
        return Ok(());
    }
    git::commit_empty(&context.worktree, &message)?;
    // The repository this publication worked in goes with its run root, so the
    // record has to reach the checkout that keeps the branch. Fast-forward only,
    // like every other hand-back here: a checkout holding work this run does not
    // have keeps it.
    if !git::copy_branch(&context.repo, &context.preserved_into, &context.branch)? {
        return Err(crate::error::invalid(format!(
            "the checkout {} would not take the branch, so nothing outside this run carries the \
             record",
            context.preserved_into.display()
        )));
    }
    Ok(())
}

/// How much of a verifier's log travels on the failure that names it.
///
/// Well under the envelope's own 4096-byte payload limit, because this is a
/// pointer to the evidence and not a second copy of it: the whole log is the
/// artifact the event beside it already carries, fetched with `onevcs artifact
/// cat`. One bound for both verifiers this crate reports on — a host's required
/// check and the repository's own merge path — because the reason is the same for
/// each: how long a verification's log runs is the verifier's business, and neither
/// failure is the place to carry the whole of one.
const LOG_EXCERPT: usize = 2048;

/// The end of a verifier's log, bounded at a line boundary.
///
/// The *end*, because a verification prints its diagnosis last and its setup first —
/// an excerpt taken from the top of a twenty-thousand-line log is the part nobody
/// needed. That is not a guess about CI: a merge path that refused a publication
/// here put its one finding in the last twelve lines of seventy-six thousand bytes,
/// and the bounded head that travelled on the `push` event was the toolchain warming
/// up. What was cut is marked, so a reader can tell an excerpt from a short log, and
/// `whole` says where the rest of it is — which the failure has already named.
fn excerpt(log: &str, whole: &str) -> String {
    let trimmed = log.trim_end();
    if trimmed.len() <= LOG_EXCERPT {
        return trimmed.to_owned();
    }
    let mut cut = trimmed.len() - LOG_EXCERPT;
    while cut < trimmed.len() && !trimmed.is_char_boundary(cut) {
        cut += 1;
    }
    let tail = &trimmed[cut..];
    let tail = tail.find('\n').map_or(tail, |at| &tail[at + 1..]);
    format!("[…earlier output omitted; {whole}…]\n{tail}")
}

/// What a host's answer about a change request says about **one commit**.
///
/// The publication path's whole defence against a verdict that is about the wrong
/// thing, and it is a type rather than a filter so the distinction cannot be
/// dropped by accident: "the host has said nothing about this commit yet" and "the
/// host says nothing blocks it" are the same empty list and opposite answers. A
/// caller reaches the checks only by having said which of the two it is holding.
///
/// A publication watches the commit it just pushed. The host attaches that commit's
/// checks seconds to minutes later, and until it does, the change request still
/// carries the *previous* head's — a red one of which used to end the publication
/// with a verdict that predated the check it claimed to have read.
enum Reported {
    /// What this answer holds about the commit: the checks the host attached to it,
    /// and the checks the host attached to no commit at all. Empty is an answer —
    /// the one a repository that declares no check gives — and it is only ever
    /// reached when the host reported no checks whatsoever.
    About(Vec<Check>),
    /// Every check the host reported names some *other* commit, so it has said
    /// nothing about this one. What a head pushed moments ago looks like.
    NotYet,
}

impl Reported {
    /// Read one host answer as what it says about `commit`.
    fn of(answered: Vec<Check>, commit: &Sha) -> Self {
        let reported = !answered.is_empty();
        let about: Vec<Check> = answered
            .into_iter()
            .filter(|check| is_about(check, commit))
            .collect();
        if about.is_empty() && reported {
            return Self::NotYet;
        }
        Self::About(about)
    }

    /// The checks that are about the commit, which is none of them until the host
    /// has said anything about it.
    fn checks(&self) -> &[Check] {
        match self {
            Self::About(checks) => checks,
            Self::NotYet => &[],
        }
    }
}

/// Whether one check is the host's answer *about* `commit`.
///
/// Two cases, and the second is why this is not equality: a check the host attached
/// to `commit` is about it, and so is a check the host named no commit for at all.
/// A host that will not say which head its checks belong to is a host whose checks
/// are read exactly as they were before any of them carried one — declining to
/// answer is not a reason to stall a publication until its bound. Only a check
/// naming some *other* commit is set aside.
///
/// Private, and it belongs here rather than on [`Check`]: it is this path's reading
/// of the host's answer, not a property of the answer, and the approved surface
/// declares the field and no method over it.
fn is_about(check: &Check, commit: &Sha) -> bool {
    check.head.as_ref().is_none_or(|head| head == commit)
}

/// One reading of the host, narrowed to the pushed commit, with whether the answer
/// came from the host's complete rollup.
struct Reading {
    reported: Reported,
    /// Whether the checks were read from the source that sees every check — which is
    /// what makes "none of them is required" the host's own answer that nothing is.
    complete: bool,
}

/// Which checks a repository requires before a merge, as far as the host said.
///
/// Three answers, never two: "none is required" is the one a draft may act on at once,
/// and it is only ever the host's **complete** answer. An incomplete or unreadable one
/// is [`Declared::Unknown`], which waits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Declared {
    /// The host answered, completely, that nothing is required.
    Nothing,
    /// The checks the host names as required, from every source that answered.
    Names(BTreeSet<String>),
    /// The host did not say — a source it could not read, or no answer at all — with
    /// why. What is required is then read off the checks' own `required` as they
    /// arrive, and a settlement read that way has to say so and why: by the manager's
    /// ruling on the amendment, such a green must never read as an ordinary complete
    /// answer.
    Unknown(String),
}

/// What the host says it requires before a merge into this change's base.
///
/// Asked once, before the draft's checks are watched, through the same seam the audit
/// reads. A host that was never taught to answer, or would not, has not said nothing
/// is required.
fn declared_required(host: &dyn RemoteHost, change: &ChangeRequest) -> Declared {
    match host.required_checks_on(&change.base) {
        Ok(answer) if answer.checks.is_empty() && answer.complete() => Declared::Nothing,
        Ok(answer) if !answer.checks.is_empty() => Declared::Names(answer.checks),
        Ok(answer) => Declared::Unknown(format!(
            "the host could not read {} for which checks a merge into {} requires",
            answer
                .unconsulted
                .keys()
                .map(|source| source.describe())
                .collect::<Vec<_>>()
                .join(" or "),
            change.base
        )),
        Err(refused) => Declared::Unknown(format!(
            "the host would not say which checks a merge into {} requires: {refused}",
            change.base
        )),
    }
}

impl Declared {
    /// This answer, sharpened by one reading: where the host would not say what it
    /// requires, a **complete** rollup reporting checks of which none is required is
    /// that same answer given another way — `gh pr checks --required`'s "no required
    /// checks reported" — and is read as it.
    fn given(&self, reading: &Reading) -> Declared {
        match &reading.reported {
            Reported::About(checks) => self.sharpened(checks, reading.complete),
            Reported::NotYet => self.clone(),
        }
    }

    /// [`given`](Declared::given), for checks already narrowed to the commit they are
    /// about: where the host would not say what it requires, a complete answer
    /// reporting checks of which none is required is its answer that nothing is.
    fn sharpened(&self, checks: &[Check], complete: bool) -> Declared {
        match self {
            Declared::Unknown(_)
                if complete && !checks.is_empty() && checks.iter().all(|check| !check.required) =>
            {
                Declared::Nothing
            }
            _ => self.clone(),
        }
    }

    pub(crate) fn requires(&self, check: &Check) -> bool {
        match self {
            Declared::Names(names) => names.contains(&check.name),
            Declared::Nothing => false,
            Declared::Unknown(_) => check.required,
        }
    }

    /// Why what is required is read off the host's own per-check marking, where it
    /// is — under [`Declared::Unknown`], and nowhere the host gave an answer — which is
    /// what a settlement then has to say it was read from.
    fn unread(&self) -> Option<&str> {
        match self {
            Declared::Unknown(because) => Some(because),
            Declared::Nothing | Declared::Names(_) => None,
        }
    }
}

/// The payload of one `change-check` record: what the check reports now, the status
/// the stream last recorded for it, and its address on the host — the one shape a
/// publication's watch and [`follow_checks`](crate::follow_checks) both write.
pub(crate) fn change_check_payload(
    check: &Check,
    from_status: Option<String>,
) -> serde_json::Map<String, serde_json::Value> {
    object(json!({
        "name": check.name,
        "required": check.required,
        "status": check.status,
        "from_status": from_status,
        "conclusion": check.conclusion,
        "state": check.state(),
        "started_at": check.started_at,
        "completed_at": check.completed_at,
        "url": check.url.as_ref().map(Url::as_str),
    }))
}

/// The verdict one reading's standing gives, by the rules every phase of the watch
/// reads a ready change's checks by — the one classifier a publication's watch and a
/// standings read both decide through, so the two cannot come to disagree.
///
/// A required check that concluded red is `Failed`, naming every one that did; a set
/// the host answered, completely, is empty is `NoneRequired`; a set every member of
/// which passed or was skipped is `Passed`, or `PassedWithSkipped` naming the skipped
/// ones, because a skipped check never reads as passed; and anything else — a declared
/// check with no run yet, one still running, one that ended with no verdict — is
/// `Pending`, naming each.
fn verdict_of(standing: &[Standing<'_>], declared: &Declared) -> ChecksVerdict {
    let named = |wanted: fn(Option<CheckState>) -> bool| -> Vec<String> {
        standing
            .iter()
            .filter(|standing| wanted(standing.state))
            .map(|standing| standing.name.clone())
            .collect()
    };
    let failed = named(|state| state == Some(CheckState::Failed));
    if !failed.is_empty() {
        return ChecksVerdict::Failed { failed };
    }
    if *declared == Declared::Nothing && standing.is_empty() {
        return ChecksVerdict::NoneRequired;
    }
    if lets_through(standing, declared) {
        let skipped = skipped_in(standing);
        return if skipped.is_empty() {
            ChecksVerdict::Passed
        } else {
            ChecksVerdict::PassedWithSkipped { skipped }
        };
    }
    ChecksVerdict::Pending {
        waiting: named(|state| {
            matches!(
                state,
                None | Some(CheckState::Pending | CheckState::NoVerdict)
            )
        }),
    }
}

/// The verdict of `checks` — every check the host reports on one commit — against
/// what the host declares a merge into the base requires, read the way the watch
/// reads one reading of them. `complete` is whether the checks came from the host's
/// whole rollup, which is what lets a rollup marking nothing required stand for a
/// declaration that could not be read.
pub(crate) fn checks_verdict(
    checks: &[Check],
    declared: &Declared,
    complete: bool,
) -> ChecksVerdict {
    let declared = declared.sharpened(checks, complete);
    let about: Vec<&Check> = checks.iter().collect();
    verdict_of(&standings(&about, &declared), &declared)
}

/// Whether `standing` lets the change through: every required check passed or was
/// skipped, over a set that is not empty unless the host answered, completely, that
/// nothing is required. A declared check with no run yet stands with no state, so it
/// holds the change; and where the declaration could not be read, an empty set is
/// the host having marked nothing required *yet* rather than its answer that nothing is.
fn lets_through(standing: &[Standing<'_>], declared: &Declared) -> bool {
    (*declared == Declared::Nothing || !standing.is_empty()) && satisfied(standing)
}

/// Where one required check stands in a reading: its name, the state its entries
/// add up to — `None` where the host reported none — and the entry that decided it.
struct Standing<'c> {
    name: String,
    state: Option<CheckState>,
    check: Option<&'c Check>,
}

/// Each required check's standing in `checks`.
///
/// The names come from the host's declaration where it made one, so a required
/// check it has not reported yet is *absent* rather than overlooked; otherwise from
/// the checks' own `required`. A name reported more than once — a run re-attached
/// after a lift, a run that ended with no verdict and was re-run — stands at the most
/// decisive of its entries: a red one fails it, a running one holds it, and a passed
/// one outranks a run that ended with no verdict or was skipped, which is how a later
/// green run of a check that was cancelled or skipped proceeds.
fn standings<'c>(checks: &[&'c Check], declared: &Declared) -> Vec<Standing<'c>> {
    let names: BTreeSet<String> = match declared {
        Declared::Names(names) => names.clone(),
        Declared::Nothing => BTreeSet::new(),
        Declared::Unknown(_) => checks
            .iter()
            .filter(|check| check.required)
            .map(|check| check.name.clone())
            .collect(),
    };
    let rank = |state: CheckState| match state {
        CheckState::Failed => 0,
        CheckState::Pending => 1,
        CheckState::Passed => 2,
        CheckState::NoVerdict => 3,
        CheckState::Skipped => 4,
    };
    names
        .into_iter()
        .map(|name| {
            let decided = checks
                .iter()
                .copied()
                .filter(|check| check.name == name)
                .min_by_key(|check| rank(check.state()));
            Standing {
                state: decided.map(Check::state),
                check: decided,
                name,
            }
        })
        .collect()
}

/// The standings' red one, where a required check concluded red.
fn red<'c>(standings: &[Standing<'c>]) -> Option<&'c Check> {
    standings
        .iter()
        .find(|standing| standing.state == Some(CheckState::Failed))
        .and_then(|standing| standing.check)
}

/// A publication watching one change request at one commit, across every phase of
/// its watch — the draft's, the one after an early lift, and the ready change's up to
/// the merge — so that each check transition is reported once and one bound covers
/// the whole of it.
///
/// Three ways out of any phase, and each one says which it was: the phase's own
/// ending, a **required** check concluding red ([`Error::ChecksFailed`], naming it and
/// quoting its log), or the bound elapsing ([`Error::ChecksUnsettled`], naming what was
/// still pending). A caller routing a failure has to be able to tell "CI said no" from
/// "nobody answered in an hour".
///
/// `pushed` is what the checks are read *about*, and it is the commit this run put on
/// the remote rather than the head the host reports for the change request — which is
/// the same value only once the host has noticed the push. [`Reported`] is where that
/// is decided, and everything past it — the stream, the red-check verdict, and the
/// bound's own sentence — sees only checks about `pushed`.
/// Where one check stood when it was last reported: its status, its conclusion, and
/// when the run started.
type Transition = (String, Option<String>, Option<String>);

struct Watcher<'a> {
    host: &'a dyn RemoteHost,
    change: &'a ChangeRequest,
    pushed: &'a Sha,
    /// Asked between readings, at least every [`CANCELLATION_GRAIN`], so a caller's
    /// cancellation ends any phase of the watch whatever the poll interval is.
    cancellation: &'a dyn PublicationCancellation,
    bound: std::time::Duration,
    poll: std::time::Duration,
    started: std::time::Instant,
    /// When the watch began on the pushed head, which is when its gate run started.
    began: Moment,
    /// Whether the watch's `gate-run` has been recorded, which it is once per watch:
    /// when the required checks settle, or when the watch ends on a red check or its
    /// bound — whichever comes first.
    gate_recorded: bool,
    /// What each execution of a check was last reported as, so only a transition is
    /// reported. Remembered per execution rather than per name, because two runs of one
    /// workflow on one commit report every check twice under the same names, and read
    /// by name each one's reading overwrote the other's on every poll — so every poll
    /// reported both again, and fetched each settled one's log again. Compared on the
    /// status, the conclusion *and* the run's start, because a run the host re-attaches
    /// after a lift can complete exactly as the skipped one had, and it is still a run
    /// of its own.
    reported: BTreeMap<Execution, Transition>,
    /// What each settled execution's log was stored as, so the refusal that names a red
    /// check quotes that execution's own log without fetching it a second time.
    logs: BTreeMap<Execution, crate::event::ArtifactId>,
    /// Whether `checks-settled` has been recorded, which it is once per watch.
    settled: bool,
    /// The verdict that `checks-settled` recorded — `passed` or `passed-with-skipped`
    /// — which a draft kept for review carries as what its watch knew of its checks.
    verdict: Option<crate::status::ReviewChecks>,
    /// Whether an early lift prints its warning line: the resolved
    /// `drafts.warn_on_early_lift`.
    warn_on_early_lift: bool,
    /// What the host declares a merge into the base requires — asked once per watch,
    /// by [`Watcher::declared`].
    declaration: Option<Declared>,
    /// Whether the watch ended because its bound elapsed, which is the one
    /// `checks-unsettled` a publication answers by arming the host's merge.
    elapsed: bool,
    /// Whether the host's own merge has been armed on the change by this watch.
    armed: bool,
    /// The skipped required checks still awaiting a run when the bound elapsed. The host's
    /// auto-merge reads a skipped required check as satisfied, so a watch that ends with
    /// one of these arms nothing.
    awaiting_at_elapse: Awaiting,
    /// When the host last answered `head_activity` with work in progress on the pushed
    /// head, which is reused until [`Watcher::reuse`] has passed since — and only that
    /// answer: an empty one, a refusal, or one about another commit is asked again.
    busy_since: Option<std::time::Instant>,
    /// How long such an answer is reused: [`gh::head_activity_reuse`].
    reuse: std::time::Duration,
    /// Where the runs this change awaits are recorded for a publication that resumes it.
    record: crate::verified::Watched<'a>,
    /// The draft-era runs of each check this change's early lift awaits, as recorded:
    /// what a publication that found the change already lifted has to wait for too.
    awaited: Vec<Check>,
}

impl<'a> Watcher<'a> {
    fn new(
        context: &'a Context<'_>,
        host: &'a dyn RemoteHost,
        change: &'a ChangeRequest,
        pushed: &'a Sha,
    ) -> Result<Self> {
        let record = watched(context, change, pushed);
        Ok(Self {
            warn_on_early_lift: context.drafts.warn_on_early_lift,
            host,
            change,
            pushed,
            cancellation: context.cancellation,
            bound: std::time::Duration::from_secs_f64(context.checks_wait.effective()?.value.get()),
            poll: std::time::Duration::from_secs_f64(gh::checks_poll()?),
            started: std::time::Instant::now(),
            began: Moment::now(),
            gate_recorded: false,
            reported: BTreeMap::new(),
            logs: BTreeMap::new(),
            settled: false,
            verdict: None,
            declaration: None,
            elapsed: false,
            armed: false,
            awaiting_at_elapse: Awaiting::new(),
            busy_since: None,
            reuse: std::time::Duration::from_secs_f64(gh::head_activity_reuse()?),
            awaited: record.awaiting(),
            record,
        })
    }

    /// Record the runs this change awaits, replacing what was recorded.
    fn await_runs(&mut self, runs: Vec<Check>) {
        if self.awaited != runs {
            self.record.await_runs(&runs);
            self.awaited = runs;
        }
    }

    /// What a lifted change still awaits, and the checks that count towards its verdict.
    ///
    /// Of `skipped`, the draft's skips of required checks, those no run among `checks`
    /// since the lift has replaced ([`Watcher::awaiting_a_run`]); and `checks` without a
    /// draft's skip of any of them, which is as though it were not there. `draft` is what
    /// the draft reported, which a run since the lift is told from.
    fn since_the_lift<'c>(
        &self,
        skipped: &[&Check],
        checks: &'c [Check],
        draft: &[Check],
    ) -> (Awaiting, Vec<&'c Check>) {
        let old_skip = |check: &Check| {
            check.state() == CheckState::Skipped && !ran_after_the_lift(check, draft)
        };
        // A run since the lift answers whatever it concluded, a skip included.
        let answering: Vec<&Check> = checks.iter().filter(|check| !old_skip(check)).collect();
        let awaiting = self.awaiting_a_run(skipped, &answering);
        let counted = checks
            .iter()
            .filter(|check| !(old_skip(check) && awaiting.contains_key(&check.name)))
            .collect();
        (awaiting, counted)
    }

    /// The ending of a lifted change whose checks started no run since the lift, with
    /// nothing on its head still running to start one.
    fn did_not_rerun(
        &mut self,
        stream: &mut Stream,
        standing: &[Standing<'_>],
        awaiting: &Awaiting,
        grace: std::time::Duration,
    ) -> Error {
        self.record_gate(stream, gate_run::Ruling::NoVerdict, standing);
        Error::ChecksUnsettled {
            reason: format!(
                "the required checks on {url} did not re-run after its draft was lifted: no \
                 run the host attached to {commit} after the lift appeared within {seconds}s \
                 and nothing on it is still running, while the runs from while it was a \
                 draft were skipped or never started, which is not a verdict{unrun}. \
                 {DRAFT_CI}; or run the checks by hand",
                url = self.change.url,
                commit = self.pushed.0,
                seconds = grace.as_secs_f64(),
                unrun = not_yet_run(awaiting),
            ),
        }
    }

    /// Of `skipped`, required checks the host reports skipped, the ones whose skip does not
    /// settle them yet, each with why. `ran` is every run that could have replaced one.
    ///
    /// The host counts a skipped required check as satisfied, and so does this watch,
    /// whatever the check was skipped for. The one exception is a check whose workflow runs
    /// again when a draft is marked ready for review: the run the lift starts decides it.
    /// Where the host cannot say whether it does, that run is awaited too, since the side
    /// a wrong answer must fall on is a change left waiting.
    ///
    /// Decided per workflow, never per name: several workflows can report one name, and a
    /// run of one says nothing of the job another has still to run. So a skip that awaits a
    /// run goes on awaiting it until one of `ran` is its own workflow's
    /// ([`Watcher::replaced`]).
    fn awaiting_a_run(&self, skipped: &[&Check], ran: &[&Check]) -> Awaiting {
        let at_the_push = ChangeRequest {
            head_sha: self.pushed.clone(),
            ..self.change.clone()
        };
        let mut awaiting = Awaiting::new();
        for check in skipped {
            let why = match self.host.reruns_on_ready(&at_the_push, check) {
                Ok(false) => continue,
                Ok(true) => "its workflow runs on `ready_for_review`, so the run a lift starts \
                             decides it"
                    .to_owned(),
                Err(unread) => format!(
                    "whether its workflow runs again on `ready_for_review` could not be read: {}",
                    cannot_say(&unread)
                ),
            };
            let only = skipped.iter().filter(|s| s.name == check.name).count() == 1;
            match self.replaced(&at_the_push, check, only, ran) {
                Ok(true) => {}
                Ok(false) => {
                    awaiting.entry(check.name.clone()).or_insert(why);
                }
                Err(unread) => {
                    awaiting.entry(check.name.clone()).or_insert(format!(
                        "{why}, and which workflow each run of it came from could not be read: {}",
                        cannot_say(&unread)
                    ));
                }
            }
        }
        awaiting
    }

    /// Whether one of `ran` is a run of the workflow behind `skip`, and so its answer.
    ///
    /// Where the host has no way to say which workflow a run came from, the name is all
    /// there is to match by: it is enough for the `only` skip of that name, and an `Err`
    /// for one of several, since nothing then says which of them the run answers. A read
    /// that failed is always an `Err`, so an outage never decides which workflow answered.
    fn replaced(
        &self,
        at_the_push: &ChangeRequest,
        skip: &Check,
        only: bool,
        ran: &[&Check],
    ) -> Result<bool> {
        let mut unread = None;
        for run in ran.iter().filter(|run| run.name == skip.name) {
            match self.host.same_workflow(at_the_push, skip, run) {
                Ok(Some(true)) => return Ok(true),
                Ok(Some(false)) => {}
                Ok(None) | Err(Error::NotImplemented { .. }) if only => return Ok(true),
                Ok(None) => {
                    unread = Some(Error::NotImplemented {
                        operation: "RemoteHost::same_workflow",
                    });
                }
                Err(error) => unread = Some(error),
            }
        }
        unread.map_or(Ok(false), Err)
    }

    /// This watch, bounded by a bound that began at `started` — a later round of one
    /// publication's landing, which one bound covers whole.
    fn since(mut self, started: std::time::Instant) -> Self {
        self.started = started;
        self
    }

    /// Whether anything on the pushed head is still running — the one test both of a
    /// draft's "nothing is coming" decisions are held to: the early lift, and the
    /// after-lift "did not re-run" ending. Its caller asks only once the grace window
    /// is over and everything else already says yes.
    ///
    /// First, **(a)**: a check the host reports about the pushed head, required or
    /// not, that has not completed — an Actions job, an app's check run, a commit
    /// status still `pending`. Only where none has is the host asked, **(b)**, whether
    /// work on that head is in progress with no check of its own yet: the gap between a
    /// `needs:`-gated aggregate's prerequisites finishing and its check run appearing,
    /// which a poll can land in. An answer naming work in progress is reused for
    /// [`Watcher::reuse`]; a refusal, or an answer about another commit, is no answer,
    /// and the decision is (a)'s alone.
    fn still_running(&mut self, reading: &Reading) -> bool {
        if reading
            .reported
            .checks()
            .iter()
            .any(|check| !check.settled())
        {
            return true;
        }
        if self
            .busy_since
            .is_some_and(|read| read.elapsed() < self.reuse)
        {
            return true;
        }
        let at_the_push = ChangeRequest {
            head_sha: self.pushed.clone(),
            ..self.change.clone()
        };
        let busy = self
            .host
            .head_activity(&at_the_push)
            .is_ok_and(|answer| answer.head == *self.pushed && !answer.in_progress.is_empty());
        self.busy_since = busy.then(std::time::Instant::now);
        busy
    }

    /// What the host declares it requires before a merge into this change's base:
    /// asked of the host the first time a phase of the watch needs it and remembered
    /// for the rest of the watch, so one watch reads every phase against one answer.
    fn declared(&mut self) -> Declared {
        self.declaration
            .get_or_insert_with(|| declared_required(self.host, self.change))
            .clone()
    }

    /// Ask the host once, narrow its answer to the pushed commit, and report every
    /// check that moved.
    fn read(&mut self, stream: &mut Stream) -> Result<Reading> {
        // What was consulted travels with the checks and is deliberately not acted
        // on here: a credential that can see only GitHub Actions still gates a merge
        // on what it *can* see, and a credential that could see nothing was a
        // refusal rather than an empty answer.
        let answered = self.host.change_checks(self.change)?;
        let complete = answered.complete();
        // Narrowed to the commit this publication pushed before anything is reported
        // or acted on, so a check the host attached to a head this run replaced
        // reaches neither the stream nor the verdict.
        let reported = Reported::of(answered.checks, self.pushed);
        for check in reported.checks() {
            let execution = check.execution();
            let now = (
                check.status.clone(),
                check.conclusion.clone(),
                check.started_at.clone(),
            );
            let previous = self.reported.get(&execution).cloned();
            if previous.as_ref() == Some(&now) {
                continue;
            }
            let mut artifacts = Vec::new();
            if check.settled() {
                // The log records what the check printed; `conclusion`, already read,
                // is what decides whether it blocks. So a host that will not hand
                // one over is reported the way a stream that cannot be written is —
                // on stderr, without failing the command over it. Asked only on a
                // transition of this execution's own reading, so a settled execution's
                // log is fetched once, and a fetch the host refused is not asked again
                // until that execution's reading changes.
                match self.host.check_log(self.change, check) {
                    Ok(id) => {
                        self.logs.insert(execution.clone(), id.clone());
                        artifacts.push(crate::event::ArtifactRef {
                            id: id.0,
                            kind: "log".to_owned(),
                            bytes: 0,
                        });
                    }
                    Err(error) => eprintln!(
                        "onevcs: warning: check {:?} on {} is recorded without its log: {error}",
                        check.name, self.change.url
                    ),
                }
            }
            stream.emit_result(
                EventKind::ChangeCheck,
                change_check_payload(check, previous.map(|(status, _, _)| status)),
                artifacts,
                crate::event::EmissionResult::Check {
                    required: self
                        .declaration
                        .as_ref()
                        .map_or(check.required, |declared| declared.requires(check)),
                    state: check.state(),
                },
            );
            self.reported.insert(execution, now);
        }
        Ok(Reading { reported, complete })
    }

    /// The refusal for a required check that concluded red, recording the watch's
    /// gate run as `failed`.
    fn failed(&mut self, stream: &mut Stream, standing: &[Standing<'_>], check: &Check) -> Error {
        self.record_gate(stream, gate_run::Ruling::Failed, standing);
        checks_failed(check, &self.logs)
    }

    /// Record, once, the watch's gate run: from when the watch began on the pushed
    /// head to now, with every required check as the host last reported it.
    fn record_gate(
        &mut self,
        stream: &mut Stream,
        verdict: gate_run::Ruling,
        standing: &[Standing<'_>],
    ) {
        if std::mem::replace(&mut self.gate_recorded, true) {
            return;
        }
        stream.emit_gate_run(&gate_run::Run {
            gate: Gate::RequiredChecks,
            started: self.began,
            ended: Moment::now(),
            verdict,
            checks: standing
                .iter()
                .map(|standing| gate_run::listed(&standing.name, standing.check))
                .collect(),
        });
    }

    /// Whether the bound on the whole watch has elapsed.
    fn out_of_time(&self) -> bool {
        self.started.elapsed() >= self.bound
    }

    /// Wait out one interval between readings, or end the watch as
    /// [`Error::Cancelled`] the moment the caller cancels it.
    fn pause(&self) -> Result<()> {
        pause_unless_cancelled(self.poll, self.cancellation, || {
            cancelled_while(&format!(
                "it watched {url} at {commit}",
                url = self.change.url,
                commit = self.pushed.0,
            ))
        })
    }

    /// The refusal for a change request the host confirms conflicts with its base,
    /// quoting what the host reported.
    fn conflicting(&self, reported: &str) -> Error {
        Error::SyncConflict {
            reason: format!(
                "{url} conflicts with its base {base:?}: the host reports it {reported}, so the \
                 merge it was armed to perform can never happen. The branch stays on its remote \
                 at {commit} and the change request stays open — merge {base} into the branch, \
                 resolve the conflict, and publish the session again",
                url = self.change.url,
                base = self.change.base,
                commit = self.pushed.0,
            ),
        }
    }

    /// The bound elapsed, naming what the host had not settled, and recording the
    /// watch's gate run as one that reached no verdict.
    ///
    /// `declared` is what `standing` was read against, so the sentence says which of
    /// the host's answers the standing came from, and `awaiting` is every skipped required
    /// check that still awaited a run, which the sentence names with why.
    fn unsettled(
        &mut self,
        stream: &mut Stream,
        reading: &Reading,
        standing: &[Standing<'_>],
        declared: &Declared,
        awaiting: Awaiting,
        awaited: &str,
    ) -> Error {
        self.elapsed = true;
        self.awaiting_at_elapse = awaiting;
        self.record_gate(stream, gate_run::Ruling::NoVerdict, standing);
        unsettled(
            self.change,
            self.pushed,
            &reading.reported,
            Requirement {
                standing,
                declared,
                awaiting: &self.awaiting_at_elapse,
            },
            self.bound,
            awaited,
        )
    }

    /// Record, once, that the required checks stopped blocking — `passed`, or
    /// `passed-with-skipped` naming the required checks that concluded skipped.
    ///
    /// `unread` is set where the draft's requirement was read from the host's own
    /// per-check `required` marking because its declaration could not be read — and
    /// then the record says so, in the payload's `requirement` and on stderr, so the
    /// settlement never reads as the host's ordinary complete answer. Omitted
    /// otherwise, so every other settlement's payload is the five fields it always was.
    ///
    /// The watch's gate run ends here too, with the same verdict, listing `standing` —
    /// every required check as this reading left it — and nothing is awaited any more.
    fn record_settled(
        &mut self,
        stream: &mut Stream,
        standing: &[Standing<'_>],
        unread: Option<&str>,
    ) {
        if std::mem::replace(&mut self.settled, true) {
            return;
        }
        self.await_runs(Vec::new());
        let skipped = skipped_in(standing);
        let ruled = gate_run::passed(!skipped.is_empty());
        let verdict = if skipped.is_empty() {
            crate::status::ReviewChecks::Passed
        } else {
            crate::status::ReviewChecks::PassedWithSkipped
        };
        self.verdict = Some(verdict);
        let mut payload = object(json!({
            "url": self.change.url.to_string(),
            "id": self.change.id.0,
            "head": self.pushed.0,
            "verdict": verdict,
            "skipped": skipped,
        }));
        if let Some(because) = unread {
            eprintln!(
                "onevcs: warning: the required checks on {url} were read from the host's own \
                 per-check marking, because the declaration could not be read: {because}. The \
                 host's merge path still rules on any merge",
                url = self.change.url,
            );
            payload.insert(
                "requirement".to_owned(),
                json!({"read_from": "host-marking", "because": because}),
            );
        }
        stream.emit_result(EventKind::ChecksSettled, payload, Vec::new(), ruled.into());
        self.record_gate(stream, ruled, standing);
    }
}

/// Wait until the change's required checks stop blocking, and answer whether it is
/// still a draft then.
///
/// A change that is not a draft is watched as it always was — [`settle_ready`]. A
/// draft is watched by the draft's rule, [`settle_draft`]: a skipped required check
/// on it has **not run**, and a draft none of whose required checks has run by the
/// grace window is lifted so that they can, after which it is a ready change whose
/// checks must run again. `true` means the checks came back green on the draft, which
/// is still standing for the caller to lift or keep.
fn settle(watcher: &mut Watcher<'_>, stream: &mut Stream, drafted: bool) -> Result<bool> {
    if drafted {
        settle_draft(watcher, stream)
    } else {
        settle_ready(watcher, stream).map(|()| false)
    }
}

/// Wait until every check the host requires has settled without blocking.
///
/// What a `change-direct` publication does before it asks the host to merge, and what
/// every ready change does before its policy's ending: this run performs the merge,
/// or reports the change as open, so an answer the host's own checks have already
/// refused is one to report rather than act past.
///
/// What is required is what the host **declares** — its rulesets and its branch
/// protection — so a required check that has not started yet holds the watch rather
/// than going unnoticed; only where that declaration could not be read is it read off
/// the checks' own marking, and then a settlement says so. A skipped required check
/// satisfies this, as it satisfies the host's own merge path — and the watch then
/// records `checks-settled` as `passed-with-skipped`, naming it, so the record says
/// what the host accepted rather than calling it green. A host whose complete answer
/// is that **nothing is required** is not a stall here: it has answered, and its
/// answer is that nothing blocks. A host that could not say, and has marked nothing
/// required, has not answered that, so it is waited on.
///
/// The one skip that does not satisfy it is one an earlier publication lifted this change's
/// draft awaiting ([`Watcher::awaited`]) and was interrupted before it saw run: that check
/// is waited for as [`settle_after_early_lift`] waits, its "did not re-run" ending included.
fn settle_ready(watcher: &mut Watcher<'_>, stream: &mut Stream) -> Result<()> {
    let declared = watcher.declared();
    let awaited = watcher.awaited.clone();
    let grace = if awaited.is_empty() {
        std::time::Duration::ZERO
    } else {
        std::time::Duration::from_secs_f64(gh::draft_grace()?)
    };
    let resumed = std::time::Instant::now();
    loop {
        let reading = watcher.read(stream)?;
        let declared = declared.given(&reading);
        // The recorded skips rather than the ones this reading lists, so a host that
        // drops the old run before it lists the new one still settles nothing.
        let skipped: Vec<&Check> = awaited
            .iter()
            .filter(|run| run.state() == CheckState::Skipped && declared.requires(run))
            .collect();
        let checks = reading.reported.checks();
        let (awaiting, counted) = watcher.since_the_lift(&skipped, checks, &awaited);
        let standing = standings(&counted, &declared);
        if matches!(reading.reported, Reported::About(_)) {
            // The verdict a standings read gives the same checks, through the same
            // function: pending waits, red fails, and every other verdict settles.
            match verdict_of(&standing, &declared) {
                ChecksVerdict::Pending { .. } => {}
                ChecksVerdict::Failed { .. } => {
                    if let Some(failed) = red(&standing) {
                        return Err(watcher.failed(stream, &standing, failed));
                    }
                }
                _ if !awaiting.is_empty() => {}
                _ => {
                    watcher.record_settled(stream, &standing, declared.unread());
                    return Ok(());
                }
            }
        }
        let rerun = checks.iter().any(|check| {
            awaited.iter().any(|run| run.name == check.name) && ran_after_the_lift(check, &awaited)
        });
        if !awaiting.is_empty()
            && !rerun
            && resumed.elapsed() >= grace
            && !watcher.still_running(&reading)
        {
            return Err(watcher.did_not_rerun(stream, &standing, &awaiting, grace));
        }
        // Otherwise the host has posted nothing about the commit this publication
        // pushed, or something it requires is still running or has not started. The
        // first is a clock and not an answer — the checks it *is* reporting belong to
        // a head this run replaced — so the watch keeps waiting rather than merging on
        // an emptiness that is really somebody else's verdict having been filtered out.
        if watcher.out_of_time() {
            let awaiting = if awaited.is_empty() {
                watcher.awaiting_a_run(&skips_behind(&standing, checks), &ran(checks))
            } else {
                awaiting
            };
            return Err(watcher.unsettled(
                stream,
                &reading,
                &standing,
                &declared,
                awaiting,
                "settled its required checks on",
            ));
        }
        watcher.pause()?;
    }
}

fn cannot_say(unread: &Error) -> String {
    match unread {
        Error::NotImplemented { .. } => "this host cannot say".to_owned(),
        unread => unread.to_string(),
    }
}

/// The required checks that concluded skipped, by name.
fn skipped_in(standing: &[Standing<'_>]) -> Vec<String> {
    standing
        .iter()
        .filter(|standing| standing.state == Some(CheckState::Skipped))
        .map(|standing| standing.name.clone())
        .collect()
}

/// The skipped required checks awaiting a run, by name, each with why its skip does not
/// settle it: [`Watcher::awaiting_a_run`]'s answer.
type Awaiting = BTreeMap<String, String>;

/// Every skipped run among `checks` of a required check in `standing`, one that passed in
/// another run included: that run may be another workflow's.
fn skips_behind<'c>(standing: &[Standing<'_>], checks: &'c [Check]) -> Vec<&'c Check> {
    checks
        .iter()
        .filter(|check| {
            check.state() == CheckState::Skipped
                && standing.iter().any(|standing| standing.name == check.name)
        })
        .collect()
}

fn ran(checks: &[Check]) -> Vec<&Check> {
    checks
        .iter()
        .filter(|check| check.state() != CheckState::Skipped)
        .collect()
}

/// Watch a draft's required checks until they are green on it, lifting it early where
/// none of them has run by the grace window. `true` is green on the draft; `false` is
/// a draft lifted early whose checks then ran green as a ready change's.
///
/// **Green on a draft** is every required check satisfied as the host counts it: passed, or
/// skipped, which settles it as `passed-with-skipped`. One skip is left out: a check whose
/// workflow runs again on `ready_for_review`, or cannot be read to say
/// ([`Watcher::awaiting_a_run`]), has not run yet. A draft where the only thing stopping
/// green is checks that have not run — absent, or awaiting that run — while **nothing on
/// its head is still running** ([`Watcher::still_running`])
/// is the draft-skipping repository: once the grace window elapses it is lifted,
/// `draft-lifted` and `draft-lifted-early` are recorded, one warning line is printed
/// unless `drafts.warn_on_early_lift` is off, and the watch goes on as
/// [`settle_after_early_lift`]. A required check that is absent because it is an
/// aggregate gated by `needs:` on jobs still running is the other thing absence looks
/// like, and that draft is held until the aggregate reports.
///
/// A host that says, completely, that nothing is required is green at once: no grace
/// window and no warning.
fn settle_draft(watcher: &mut Watcher<'_>, stream: &mut Stream) -> Result<bool> {
    let grace = std::time::Duration::from_secs_f64(gh::draft_grace()?);
    let declared = watcher.declared();
    loop {
        let reading = watcher.read(stream)?;
        let declared = declared.given(&reading);
        if declared == Declared::Nothing {
            watcher.record_settled(stream, &[], None);
            return Ok(true);
        }
        // Whether what is required is being read off the host's marking because the
        // declaration could not be read, which a settlement then has to say.
        let marked = declared.unread();
        let about: Vec<&Check> = reading.reported.checks().iter().collect();
        let standing = standings(&about, &declared);
        if let Some(failed) = red(&standing) {
            return Err(watcher.failed(stream, &standing, failed));
        }
        let skips = skips_behind(&standing, reading.reported.checks());
        let ran = ran(reading.reported.checks());
        let mut awaits = false;
        if !standing.is_empty() && satisfied(&standing) {
            awaits = !watcher.awaiting_a_run(&skips, &ran).is_empty();
            if !awaits {
                watcher.record_settled(stream, &standing, marked);
                return Ok(true);
            }
        }
        // `awaits` where one workflow passed a check another has still to run.
        let not_run = awaits
            || standing
                .iter()
                .any(|standing| matches!(standing.state, None | Some(CheckState::Skipped)));
        let running = standing.iter().any(|standing| {
            matches!(
                standing.state,
                Some(CheckState::Pending | CheckState::NoVerdict)
            )
        });
        // Nothing is known to be required and nothing reported is marked required: a
        // host that will not say what a merge needs. That is never read as "none", so
        // it is not green at once — it waits the grace window. Then, where checks ran
        // on the draft and none of them awaits the run a lift starts, the host's own
        // marking is the answer, exactly as a ready change's watch reads it; where nothing
        // ran, or something awaits that run, only a lift can show what runs.
        let unseen = matches!(declared, Declared::Unknown(_)) && standing.is_empty();
        let grace_elapsed = watcher.started.elapsed() >= grace;
        let about = reading.reported.checks();
        if unseen
            && grace_elapsed
            && !about.is_empty()
            && watcher
                .awaiting_a_run(
                    &about
                        .iter()
                        .filter(|check| check.state() == CheckState::Skipped)
                        .collect::<Vec<_>>(),
                    &ran,
                )
                .is_empty()
        {
            watcher.record_settled(stream, &standing, marked);
            return Ok(true);
        }
        if grace_elapsed && !running && (not_run || unseen) && !watcher.still_running(&reading) {
            let snapshot = reading.reported.checks().to_vec();
            let awaiting = watcher.awaiting_a_run(&skips, &ran);
            let awaited: Vec<String> = standing
                .iter()
                .filter(|standing| {
                    standing.state.is_none() || awaiting.contains_key(&standing.name)
                })
                .map(|standing| standing.name.clone())
                .collect();
            // Before the lift, so an interruption between the two still leaves a resumed
            // publication knowing what the lift was for.
            watcher.await_runs(
                snapshot
                    .iter()
                    .filter(|check| awaiting.contains_key(&check.name))
                    .cloned()
                    .collect(),
            );
            lift_early(watcher, stream, &awaited, grace)?;
            return settle_after_early_lift(watcher, stream, &declared, &snapshot, grace)
                .map(|()| false);
        }
        if watcher.out_of_time() {
            let awaiting = watcher.awaiting_a_run(&skips, &ran);
            return Err(watcher.unsettled(
                stream,
                &reading,
                &standing,
                &declared,
                awaiting,
                "settled its required checks on",
            ));
        }
        watcher.pause()?;
    }
}

/// What to do about CI that does not run a draft's required checks, as the early-lift
/// warning and the after-lift ending both say it: the fix first, then why it needs no
/// trigger, then the one case a trigger is for and what it costs.
const DRAFT_CI: &str = "Run the required checks on drafts: their results attach to the head \
     commit, so onevcs then keeps the change a draft until they are green, and a workflow that \
     runs on drafts needs no `ready_for_review` trigger — adding one only starts a second full \
     run on every lift. Only a workflow that skips its required jobs on drafts needs \
     `ready_for_review` to run them after a lift, at the cost of one more run per lift";

/// Lift a draft whose required checks had not run on it, and say so.
fn lift_early(
    watcher: &mut Watcher<'_>,
    stream: &mut Stream,
    awaited: &[String],
    grace: std::time::Duration,
) -> Result<()> {
    let change = watcher.change;
    lift_draft(watcher.host, change, stream)?;
    let warned = watcher.warn_on_early_lift;
    if warned {
        eprintln!(
            "onevcs: warning: {url} was lifted out of its draft before its required checks ran \
             on it ({awaited} had not run within {seconds}s, and nothing on its head was still \
             running), which is what a workflow that skips drafts looks like. It is watched as \
             a ready change from here. {DRAFT_CI}. Set `drafts: {{warn_on_early_lift: false}}` \
             in the rules file to silence this",
            url = change.url,
            awaited = if awaited.is_empty() {
                "the host named none".to_owned()
            } else {
                guidance::listed(awaited)
            },
            seconds = grace.as_secs_f64(),
        );
    }
    stream.emit(
        EventKind::DraftLiftedEarly,
        object(json!({
            "url": change.url.to_string(),
            "id": change.id.0,
            "base": change.base,
            "awaited": awaited,
            "grace_seconds": grace.as_secs_f64(),
            "warned": warned,
        })),
    );
    Ok(())
}

/// Whether `check` is a run the host attached after the lift, rather than the run of
/// that check it reported on the draft — `snapshot`.
///
/// Decided by the run's own identity as the host reports it, never by what it
/// concluded or where it stands: a re-run a workflow starts on `ready_for_review` can
/// conclude `skipped` exactly as the draft's run did, and it is still a run. So a check
/// the draft never reported is new, and one it did report is new only where the host
/// reports a start for it that no draft-era run of that check had — running or settled
/// alike. One reporting no start, or the draft's own start, is the draft's — which is
/// the side a wrong answer must fall on, since a draft-era skip read as a post-lift one
/// is a merge nothing verified. A re-run queued without a start yet therefore counts
/// once the host says it has started.
fn ran_after_the_lift(check: &Check, snapshot: &[Check]) -> bool {
    let earlier: Vec<&Check> = snapshot
        .iter()
        .filter(|seen| seen.name == check.name)
        .collect();
    if earlier.is_empty() {
        return true;
    }
    check.started_at.as_ref().is_some_and(|started| {
        earlier
            .iter()
            .all(|seen| seen.started_at.as_ref() != Some(started))
    })
}

/// Watch a change lifted early until a run the host attached **after** the lift
/// settles its required checks.
///
/// What was reported while it was a draft is `snapshot`. A required check's skip from it is
/// satisfied, as the host counts it, unless its workflow runs again on
/// `ready_for_review` or cannot be read to say ([`Watcher::awaiting_a_run`]): that check
/// needs a run of that same workflow the host attached since the lift — told from the
/// draft's by [`ran_after_the_lift`] — so the host still showing the old skip in the moment before the
/// run appears settles nothing. Where no required check has a run since within another
/// grace window, and nothing on the head is still running ([`Watcher::still_running`]), it
/// ends [`Error::ChecksUnsettled`] saying they did not re-run, naming each one awaited and
/// why. While the draft's own workflow is still going it waits, bounded by the check wait:
/// a required check that workflow creates later was absent from `snapshot`, so it is a
/// post-lift run. A skipped required check from a post-lift run satisfies the watch, and
/// every skip that does is recorded as `passed-with-skipped`.
fn settle_after_early_lift(
    watcher: &mut Watcher<'_>,
    stream: &mut Stream,
    declared: &Declared,
    snapshot: &[Check],
    grace: std::time::Duration,
) -> Result<()> {
    let lifted = std::time::Instant::now();
    let from_the_draft = |check: &Check| !ran_after_the_lift(check, snapshot);
    loop {
        let reading = watcher.read(stream)?;
        let checks = reading.reported.checks();
        let everything: Vec<&Check> = checks.iter().collect();
        let draft_skipped: Vec<&Check> = skips_behind(&standings(&everything, declared), checks)
            .into_iter()
            .filter(|skip| from_the_draft(skip))
            .collect();
        let (awaiting, counted) = watcher.since_the_lift(&draft_skipped, checks, snapshot);
        let standing = standings(&counted, declared);
        if let Some(failed) = red(&standing) {
            return Err(watcher.failed(stream, &standing, failed));
        }
        let rerun = checks.iter().any(|check| {
            !from_the_draft(check)
                && (standing.is_empty() || standing.iter().any(|s| s.name == check.name))
        });
        if awaiting.is_empty() && (rerun || !draft_skipped.is_empty()) && satisfied(&standing) {
            watcher.record_settled(stream, &standing, declared.unread());
            return Ok(());
        }
        if !rerun && lifted.elapsed() >= grace && !watcher.still_running(&reading) {
            return Err(watcher.did_not_rerun(stream, &standing, &awaiting, grace));
        }
        if watcher.out_of_time() {
            // One awaiting its run is named even though its skip is not in `standing`: the
            // host's auto-merge would read that skip as satisfied.
            return Err(watcher.unsettled(
                stream,
                &reading,
                &standing,
                declared,
                awaiting,
                "settled its required checks on",
            ));
        }
        watcher.pause()?;
    }
}

fn not_yet_run(awaiting: &Awaiting) -> String {
    if awaiting.is_empty() {
        return String::new();
    }
    let named: Vec<String> = awaiting
        .iter()
        .map(|(check, why)| format!("{check:?}: {why}"))
        .collect();
    format!(
        ". Not yet run: {}. Re-run each one's workflow on the ready change, or publish a new \
         commit",
        named.join("; ")
    )
}

/// A skip counts because the host's own merge lets one through.
fn satisfied(standing: &[Standing<'_>]) -> bool {
    standing.iter().all(|standing| {
        matches!(
            standing.state,
            Some(CheckState::Passed | CheckState::Skipped)
        )
    })
}

/// Arm the host's own merge on a change whose required checks settled green and were
/// re-verified under the merge turn, and watch until the host performs it.
///
/// What this waits for under the turn is the merge itself: the checks let the change
/// through when it is armed, so the host merges promptly. Only required checks may end
/// it, and a check that stops letting the change through ends it as
/// [`WatchEnded::Resettle`] — the turn is released and the checks settle again outside
/// it, the merge left armed for the host to perform once they pass — or, red, as
/// [`Error::ChecksFailed`].
///
/// A change request the host confirms **conflicts** with its base ends it too, as
/// [`Error::SyncConflict`], at the first reading that says so: the base moved under the
/// armed merge and the host can never perform it, so waiting out the bound would only
/// report later what is known now. Its branch and its change request are left as they
/// are for the session to resolve. A mergeability the host has not computed yet is
/// never read as a conflict.
fn await_the_merge(watcher: &mut Watcher<'_>, stream: &mut Stream) -> Result<WatchEnded> {
    let declared = watcher.declared();
    loop {
        if !watcher.armed {
            let armed = merge_or_find_merged(
                watcher.host,
                watcher.change,
                watcher.pushed,
                MergePolicy::ChangeAuto,
                watcher.cancellation,
            )?;
            watcher.armed = true;
            if let MergeOutcome::Merged(sha) = armed {
                return Ok(WatchEnded::Landed(sha));
            }
        }
        if let Some(sha) = watcher.host.merged_at(watcher.change)? {
            return Ok(WatchEnded::Landed(sha));
        }
        // Asked after the merge, so a change the host landed is never reported as a
        // conflict it had before it landed. A host that has not computed it yet is
        // waited on like any other "not yet", and one that was never taught to answer
        // has said nothing, which is no conflict.
        match watcher.host.mergeability(watcher.change) {
            Ok(Mergeability::Conflicting { reported }) => {
                return Err(watcher.conflicting(&reported))
            }
            // Every other state, any added later included, is not a confirmed conflict.
            Ok(_) | Err(Error::NotImplemented { .. }) => {}
            Err(unreadable) => return Err(unreadable),
        }
        watcher.pause()?;
        let reading = watcher.read(stream)?;
        let declared = declared.given(&reading);
        let Reported::About(checks) = &reading.reported else {
            return Ok(WatchEnded::Resettle);
        };
        let about: Vec<&Check> = checks.iter().collect();
        let standing = standings(&about, &declared);
        if let Some(failed) = red(&standing) {
            return Err(watcher.failed(stream, &standing, failed));
        }
        if !lets_through(&standing, &declared) {
            return Ok(WatchEnded::Resettle);
        }
        if watcher.out_of_time() {
            // These checks have already settled, so a skip among them is accepted and awaits
            // nothing.
            return Err(watcher.unsettled(
                stream,
                &reading,
                &standing,
                &declared,
                Awaiting::new(),
                "merged",
            ));
        }
    }
}

/// A required check that concluded red, named, with everywhere its evidence is and
/// a bounded excerpt of what it printed.
///
/// The excerpt is on the failure itself rather than only in the artifact beside it,
/// because a caller routing this failure — or a person reading stderr — otherwise
/// learns only that a check called `gate` failed and has to go and fetch the log by
/// hand to find out why. A log this crate could not read back is simply not quoted:
/// an excerpt naming the reason there is no excerpt would read as the check's own
/// output.
///
/// The other two are *pointers*, and they are here because the excerpt is bounded
/// and this failure is usually read by whatever gets dispatched next: where the
/// check is on the host, so a person can open it, and the artifact this watch
/// already stored the whole log as, with the command that prints it. A retry handed
/// the word `checks-failed` and nothing else has to rediscover both.
fn checks_failed(check: &Check, logs: &BTreeMap<Execution, crate::event::ArtifactId>) -> Error {
    // The red execution's own log, never a namesake's: a passing run of the same check
    // on the same commit is another execution with a log of its own.
    let stored = logs.get(&check.execution());
    let said = stored
        .and_then(|id| stream::read_artifact(&id.0).ok())
        .map(|log| excerpt(&log, "the whole log is the check's artifact"))
        .filter(|log| !log.trim().is_empty())
        .map(|log| format!(" It said:\n{}", guidance::quoted_output(&log)))
        .unwrap_or_default();
    let at = check
        .url
        .as_ref()
        .map(|url| format!(" It ran at {url}."))
        .unwrap_or_default();
    let evidence = stored
        .map(|id| {
            format!(
                " Its whole log is artifact {id} — `{command}`.",
                id = id.0,
                command = guidance::command(["onevcs", "artifact", "cat", &id.0]),
            )
        })
        .unwrap_or_default();
    Error::ChecksFailed {
        reason: format!(
            "required check {:?} concluded {}.{at}{evidence}{said}",
            check.name,
            check
                .conclusion
                .as_deref()
                .unwrap_or("without a conclusion"),
        ),
    }
}

/// What a watch read the required checks against when its bound elapsed: each
/// required check's standing, and the declaration that standing was read by.
struct Requirement<'s, 'c> {
    standing: &'s [Standing<'c>],
    declared: &'s Declared,
    awaiting: &'s Awaiting,
}

/// The bound elapsed, naming what the host had not settled.
///
/// It names them because the alternative is what the bound used to do: stop after
/// an hour with a sentence that reads the same whether one check is still running,
/// the repository declares none, or the host has simply never landed the change.
/// Those are three different next moves.
///
/// Every name comes from the watch's own standing, never from the reported checks
/// alone: a check the host declares required and has not started is the one most
/// worth naming, and the reported checks are exactly where it is missing. So a
/// sentence saying every required check settled is one the standing says, and a
/// sentence saying the host declared none is one only its complete answer says.
fn unsettled(
    change: &ChangeRequest,
    pushed: &Sha,
    reported: &Reported,
    requirement: Requirement<'_, '_>,
    bound: std::time::Duration,
    awaited: &str,
) -> Error {
    if let Reported::NotYet = reported {
        // A fourth ending, and the one that must not read as any of the three below:
        // the host answered, and everything it said was about a head this run
        // replaced. "Nothing blocks the merge" is what that used to look like.
        return Error::ChecksUnsettled {
            reason: format!(
                "the host had not {awaited} {url} within {seconds}s; it has reported no check at \
                 all on {commit}, the commit this publication pushed — every check it does report \
                 is attached to some other commit",
                url = change.url,
                seconds = bound.as_secs_f64(),
                commit = pushed.0,
            ),
        };
    }
    let Requirement {
        standing,
        declared,
        awaiting,
    } = requirement;
    let pending: Vec<String> = standing
        .iter()
        .filter_map(|standing| match standing.state {
            Some(CheckState::Pending) => Some(format!("{:?}", standing.name)),
            None => Some(format!("{:?} (no run yet)", standing.name)),
            _ => None,
        })
        .collect();
    let no_verdict: Vec<String> = standing
        .iter()
        .filter(|standing| standing.state == Some(CheckState::NoVerdict))
        .map(|standing| {
            format!(
                "{:?}: {}",
                standing.name,
                standing
                    .check
                    .and_then(|check| check.conclusion.as_deref())
                    .unwrap_or("unknown")
            )
        })
        .collect();
    let named = if !pending.is_empty() {
        let verdicts = if no_verdict.is_empty() {
            String::new()
        } else {
            format!("; completed with no verdict: {}", no_verdict.join(", "))
        };
        format!("still unsettled: {}{verdicts}", pending.join(", "))
    } else if !no_verdict.is_empty() {
        format!("completed with no verdict: {}", no_verdict.join(", "))
    } else if !awaiting.is_empty() {
        format!(
            "skipped on the draft, so not run on it: {}",
            guidance::listed(&awaiting.keys().collect::<Vec<_>>())
        )
    } else if standing.is_empty() {
        match declared {
            Declared::Nothing => "the host declared no required check on it at all".to_owned(),
            _ => "it has marked no check required on it".to_owned(),
        }
    } else {
        "every required check it declared had settled".to_owned()
    };
    // Where the host's declaration could not be read, what is required was read off
    // its marking, and a reader deciding what to do next has to know the standing
    // above may be missing a required check the host simply has not reported yet.
    let read_from = declared
        .unread()
        .map(|because| {
            format!(
                ". Which checks it requires could not be read, so they were read from the \
                 checks it marked required: {because}"
            )
        })
        .unwrap_or_default();
    // llmlint: ignore[names_match_behavior] one fixed kind for the bound's three endings.
    Error::ChecksUnsettled {
        reason: format!(
            "the host had not {awaited} {url} within {seconds}s; {named}{read_from}{unrun}",
            url = change.url,
            seconds = bound.as_secs_f64(),
            unrun = not_yet_run(awaiting),
        ),
    }
}

/// Record the push that executed the repository's `pre-push` hook as one gate run,
/// where it did execute one.
///
/// The run is the push itself — it starts when the push starts and ends when it
/// returns — so whatever git and the remote spend around the hook is in it too:
/// that is how long the gate held the publication. Accepted is `passed`, and a
/// refusal is `failed` whoever refused it, because the push is what was refused.
/// A push with no hook to run records nothing: there was no local gate.
pub(crate) fn record_pre_push(
    stream: &mut Stream,
    hooked: bool,
    started: Moment,
    ended: Moment,
    pushed: &git::Pushed,
) {
    if !hooked {
        return;
    }
    stream.emit_gate_run(&gate_run::Run {
        gate: Gate::PrePush,
        started,
        ended,
        verdict: if pushed.accepted() {
            gate_run::Ruling::Passed
        } else {
            gate_run::Ruling::Failed
        },
        checks: Vec::new(),
    });
}

/// When the host says a change request merged, where it says so in a form this
/// crate can read.
fn merge_time(host: &dyn RemoteHost, change: &ChangeRequest) -> Option<Moment> {
    host.merge_time(change)
        .ok()
        .flatten()
        .and_then(|spelled| Moment::reported(&spelled))
}

/// Record one publishing push, and what it wrote.
///
/// **Unconditionally**, which is the point of this function. The publishing push is
/// where the repository's own `pre-push` hook rules on the change, so what git and
/// that hook wrote is the verdict as well as the only account of why a push was
/// refused — and it lives in a pipe until the process ends. Preserving it only where
/// the rules named `gate: {kind: pre-push}` meant no repository on a host whose
/// rules named commands: what a policy calls its verification cannot decide whether
/// a failure is diagnosable.
///
/// Storing it is best effort: the push has already happened, so a state root that
/// would not take the bytes says so on stderr rather than turning a push git
/// accepted into a publication that failed.
///
/// Every publishing push in this crate goes through here — the merge train's push of
/// its advanced base included, because that push is where the hook rules on a train.
/// One producer, so a second one cannot come to emit a thinner `push` event than the
/// contract says a push verdict is.
///
/// `preserve_under` is the run root whose per-branch directory keeps a copy that
/// outlives the tree the push was built in, and is `None` for a caller whose scratch
/// workspace is removed when it returns — there the stored artifact is what persists,
/// and a copy under a directory about to go would only look like evidence.
///
/// `phase` is which branch this push updated, which is the one thing about a push
/// that its own payload cannot say: `branch` here names the work being published,
/// and a `local-direct` squash and a merge train both push that work onto the *base*
/// under it. So the caller that made the push says whether it was the session's own
/// branch — the work being made, [`Phase::Development`] — or another, which is that
/// work being integrated.
pub(crate) fn record_push(
    stream: &mut Stream,
    branch: &Ref,
    pushed: &git::Pushed,
    preserve_under: Option<&Path>,
    phase: Phase,
    head: Option<&str>,
) -> Result<Kept> {
    let output = pushed.output();
    let stored = stream::store_artifact("log", output);
    let kept = preserve_under.map(|root| merge_path::preserve_log(root, branch, output));
    for error in [
        stored.as_ref().err(),
        kept.as_ref().and_then(|kept| kept.as_ref().err()),
    ]
    .into_iter()
    .flatten()
    {
        eprintln!(
            "onevcs: warning: the push of {branch:?} is recorded without what it wrote: {error}"
        );
    }
    let artifact = stored.ok();
    let mut payload = object(json!({
        "branch": branch,
        "remote": "origin",
        "accepted": pushed.accepted(),
        "output": output,
    }));
    if let Some(Ok(preserved)) = &kept {
        payload.insert(
            "preserved_log".to_owned(),
            json!(preserved.display().to_string()),
        );
    }
    // The commit a push of the branch's own name put there, which is the head a change
    // request opened from it carries — and what a retirement later asks the branch's
    // content to be contained in. Only the push of the branch itself names one: a push
    // of the base under it lands a commit no change request is opened from.
    if let Some(head) = head {
        payload.insert("head".to_owned(), json!(head));
    }
    let evidence = Kept {
        artifact: artifact
            .as_ref()
            .map(|stored| crate::event::ArtifactId(stored.id.clone())),
        preserved: match kept {
            Some(Ok(preserved)) => Some(preserved),
            Some(Err(_)) | None => None,
        },
    };
    stream.push_result(
        phase,
        payload,
        artifact.into_iter().collect(),
        pushed.accepted(),
    );
    Ok(evidence)
}

/// Where a recorded push's output can be read once the push is over.
///
/// Handed back rather than only written, because the refusal that reports a push
/// the merge path turned down is read by whoever has to diagnose it — and until it
/// named these, an operator was told three lines of git's generic message while the
/// whole verification sat in two places nothing pointed at. An hour went on
/// rediscovering four redundant comment lines that way.
///
/// Either may be absent and both may be: the artifact is missing where the state
/// root would not take the bytes, and the preserved copy where the caller had no
/// run root to outlive its tree or the write failed. A refusal that has neither
/// must say there is nothing to read rather than name a place that holds nothing.
pub(crate) struct Kept {
    /// The artifact the whole output was stored as, fetched with `onevcs artifact
    /// cat`.
    artifact: Option<crate::event::ArtifactId>,
    /// The file under the run root that outlives the tree the push was built in.
    preserved: Option<PathBuf>,
}

impl Kept {
    /// For a push outside any publication: no `push` event names the artifact, so the
    /// refusal has to.
    pub(crate) fn as_artifact(output: &str) -> Self {
        Self {
            artifact: stream::store_artifact("log", output)
                .ok()
                .map(|stored| crate::event::ArtifactId(stored.id)),
            preserved: None,
        }
    }

    /// Where the whole of what the push wrote can be read, as a refusal says it.
    ///
    /// Both when both are there, because they answer different questions: the
    /// artifact survives the run root being reaped and is fetched through this
    /// crate's own CLI, and the preserved file is a path an operator can open
    /// directly, beside every other attempt on the same branch.
    fn evidence(&self) -> String {
        let artifact = self.artifact.as_ref().map(|id| {
            format!(
                "artifact {id} — `{command}`",
                id = id.0,
                command = guidance::command(["onevcs", "artifact", "cat", &id.0]),
            )
        });
        let preserved = self
            .preserved
            .as_ref()
            .map(|path| format!("preserved at {}", path.display()));
        match (artifact, preserved) {
            (Some(artifact), Some(preserved)) => {
                format!(" Its whole output is {artifact}, and {preserved}.")
            }
            (Some(one), None) | (None, Some(one)) => format!(" Its whole output is {one}."),
            // Both stores refused the bytes, and each said why on stderr as it
            // happened. Naming neither is the point: a path that holds nothing sends
            // an operator to look at it.
            (None, None) => String::new(),
        }
    }

    /// Whether the output was kept anywhere at all.
    fn anywhere(&self) -> bool {
        self.artifact.is_some() || self.preserved.is_some()
    }
}

/// The publication checkout must be clean and on its root branch before anything
/// is published onto it; a safety clone never makes an arbitrary active branch the
/// fast-forward target.
fn require_publication_checkout_ready(publication: &Path, base: &str) -> Result<()> {
    let current = git::current_branch(publication)?;
    if current != base {
        return Err(Error::Invalid {
            reason: format!(
                "the publication checkout {} has {current:?} checked out, not the base {base:?}; \
                 it is never worked in and only ever fast-forwarded",
                publication.display()
            ),
        });
    }
    if git::is_dirty(publication)? {
        return Err(Error::Invalid {
            reason: format!(
                "the publication checkout {} is dirty; it is never worked in",
                publication.display()
            ),
        });
    }
    Ok(())
}

/// Advance the publication checkout, and only ever forwards.
pub fn fast_forward_publication(publication: &Path, base: &str) -> Result<()> {
    if !git::has_remote(publication, "origin") {
        return Ok(());
    }
    git::fetch(publication, "origin")?;
    if git::current_branch(publication)? != base {
        return Ok(());
    }
    git::merge_ff_only(publication, &format!("origin/{base}"))
}

/// The host slug a change request is opened against, or the reason there is none.
///
/// Two different failures, deliberately not collapsed: a local identity has no
/// host at all and is asking for the wrong policy, while a hosted identity on a
/// host this build does not speak for is asking for an implementation that has not
/// arrived. The second is the seam `Error::NotImplemented` exists for.
pub(crate) fn change_host(identity: &str) -> Result<String> {
    if let Some(slug) = gh::slug(identity) {
        return Ok(slug);
    }
    let hosted = identity.split('/').count() == 3;
    if hosted {
        return Err(Error::NotImplemented {
            operation: "RemoteHost for a host other than github.com",
        });
    }
    Err(Error::Invalid {
        reason: format!(
            "identity {identity:?} is not a hosted repository, so it cannot publish a change \
             request; a local identity publishes with local-direct"
        ),
    })
}

/// One publication commit message: the subject, then whatever it must carry
/// forward.
pub fn compose_message(subject: &str, trailers: &[String]) -> String {
    if trailers.is_empty() {
        subject.to_owned()
    } else {
        format!("{subject}\n\n{}", trailers.join("\n"))
    }
}

/// The issue-closing references the commits a squash lands carry, each once.
///
/// Read from the branch's own commits past what it lands on, which after the sync is
/// exactly the set the squash folds into one; see [`closing`](crate::closing) for why
/// these lines, and only these, outlive the squash.
fn closing_references(
    context: &Context<'_>,
    compared: &str,
    history: &str,
) -> Result<Vec<Closing>> {
    let commits = git::log_messages(&context.repo, compared, history)?;
    Ok(crate::closing::references(
        commits.iter().map(|commit| commit.message.as_str()),
    ))
}

/// A squash's message: the subject, the issue-closing lines its commits carried, then
/// the trailers — so a branch with no closing lines lands exactly as
/// [`compose_message`] composes it.
pub(crate) fn compose_squash(subject: &str, closing: &[Closing], trailers: &[String]) -> String {
    if closing.is_empty() {
        return compose_message(subject, trailers);
    }
    let lines: Vec<String> = closing.iter().map(Closing::line).collect();
    compose_message(&format!("{subject}\n\n{}", lines.join("\n")), trailers)
}

/// The policy a run publishes under, once the rules and any `--policy` have both
/// had their say.
pub fn effective_policy(resolved: &Policy, requested: Option<MergePolicy>) -> Result<MergePolicy> {
    match requested {
        Some(requested) => policy::narrow(resolved, requested),
        None => Ok(resolved.publication),
    }
}

/// The exit code an error reports, as the contract fixes them.
pub fn exit_code(error: &Error) -> u8 {
    FailureKind::of(error).exit_code()
}

/// A session's own record, once publication has decided what it publishes onto.
pub fn preserved_change_base(record_base: &Ref, recorded: Option<&Ref>) -> Ref {
    recorded.unwrap_or(record_base).clone()
}

/// A change request this host opened, stopped watching, and may meet again.
///
/// Everything the question below is asked from, read out of the records this host
/// already holds rather than derived a second way: the event stream's own
/// `change-opened`, and the branch as some copy of it here stands. One value rather
/// than seven arguments, for the reason [`Advance`](crate::status) is one.
pub(crate) struct Watched<'a> {
    /// The identity the work belongs to.
    pub identity: &'a str,
    /// The branch that carries it.
    pub branch: &'a str,
    /// Where a human reads the change request, as `change-opened` recorded it.
    pub url: &'a Url,
    /// The host's own identifier for it, as `change-opened` recorded it.
    pub id: &'a str,
    /// The branch it targets, as `change-opened` recorded it.
    pub base: &'a str,
    /// The commit this host last saw the branch at, which is the head the change
    /// request was opened from.
    pub head: &'a str,
    /// A repository holding that commit, where whether the head the host reports
    /// merging carries it is asked.
    pub repo: &'a Path,
    /// The stream that recorded it being opened, which is where a landing found
    /// after that publication ended is recorded.
    pub stream: Option<&'a str>,
}

/// Ask the host **once** whether a change request this host stopped watching has
/// merged since, and record the landing where it has.
///
/// A `change-auto` publication watches the host for a fixed span and closes
/// [`ChecksUnsettled`](FailureKind::ChecksUnsettled) when that span runs out. The
/// merge often happens seconds later, and nothing afterwards asks: the landing tiers
/// read stored records and the base's history, a `status` deliberately never fetches,
/// and the host is asked only which change requests are *open* — where a merged one
/// is simply absent. So a change request merged five seconds after its last required
/// check went on reading `closed without landing`, and the next attempt republished
/// work the base already carried.
///
/// The question is asked of exactly one state and asked once per read: a change
/// request this host recorded, which it asked the host to land, and for which no
/// landing is recorded — which is what a `checks-unsettled` close leaves behind.
/// [`RemoteHost::merged_head`] answers it: a merge is recorded only where its reported
/// head carries the branch's content. A merge at an older head, an open or
/// closed-unmerged change request, and every refusal leave the record as it stands.
///
/// What a recorded landing then gets is what a witnessed one gets, through the one
/// function that gives it: the publication checkout fast-forwarded, each automated
/// target's baseline captured at the landing commit, and the merge recorded on the
/// stream that opened the change. The caller recomputes from that record, which is
/// what puts the landing into the same read rather than into the next one.
pub(crate) fn reconcile_late_merge(
    registry: &crate::registry::Registry,
    watched: &Watched<'_>,
    hosting: &dyn Hosting,
    observing: Option<&Stream>,
) -> Option<crate::landed::RecordedLanding> {
    // Never a change request of another repository: the host is asked about the one
    // repository this identity is, and a number there names nothing elsewhere.
    if !crate::status::names_repository(watched.url.as_str(), watched.identity) {
        return None;
    }
    let _about = crate::usage::about(watched.identity, Some(watched.branch));
    let host = hosting
        .for_repo(&change_host(watched.identity).ok()?)
        .ok()?;
    let change = ChangeRequest {
        id: crate::host::ChangeId(watched.id.to_owned()),
        url: watched.url.clone(),
        head_sha: Sha(watched.head.to_owned()),
        base: watched.base.to_owned(),
    };
    let merged = host.merged_head(&change).ok()??;
    record_late_merge_observed(
        registry,
        watched,
        &merged,
        merge_time(host.as_ref(), &change),
        observing,
    )
}

/// When the host says a change request this host stopped watching merged — the
/// landing time a late merge is recorded with, which is the host's and never the
/// moment a later read asked. For a caller that already holds the host.
pub(crate) fn late_merge_time(host: &dyn RemoteHost, change: &ChangeRequest) -> Option<Moment> {
    merge_time(host, change)
}

/// Record a merge the host reported for a change request this host stopped watching,
/// the way [`reconcile_late_merge`] records the one it finds — for a caller that asked
/// the host itself, because it has to tell a refusal from "not merged". Answers the
/// landing where it was recorded, and `None` where it could not be, for the reason
/// [`warn_unreconciled`] gives.
///
/// `landed_at` is when the host says it merged, and `None` where the host could not
/// say — never the time of this read, nor one read from anywhere but the host.
pub(crate) fn record_late_merge(
    registry: &crate::registry::Registry,
    watched: &Watched<'_>,
    merged: &crate::host::MergedChange,
    landed_at: Option<Moment>,
) -> Option<crate::landed::RecordedLanding> {
    record_late_merge_observed(registry, watched, merged, landed_at, None)
}

fn record_late_merge_observed(
    registry: &crate::registry::Registry,
    watched: &Watched<'_>,
    merged: &crate::host::MergedChange,
    landed_at: Option<Moment>,
    observing: Option<&Stream>,
) -> Option<crate::landed::RecordedLanding> {
    // A merge proves this branch's work landed only where the change request is in the
    // identity's own repository and the head the host merged carries everything the
    // branch holds. Anything else is recorded as nothing: a landing written for it is
    // what every later read would take as the branch's.
    let carried = crate::status::names_repository(watched.url.as_str(), watched.identity)
        && git::carries_content_of(watched.repo, &merged.head.0, watched.head).unwrap_or(false);
    if !carried {
        return None;
    }
    let (head, commit) = (
        git::ObjectId::parse(&merged.head.0)?,
        git::ObjectId::parse(&merged.commit.0)?,
    );
    let merged_commit = &merged.commit;
    let located = match crate::release::for_repository(registry, watched.identity) {
        Ok(located) => located,
        // Best effort throughout, as every part of recording a landing after the
        // fact is: the change has merged whatever this host can write about it, and
        // refusing the read that found it would be the worse answer.
        Err(failure) => return warn_unreconciled(watched, &merged_commit.0, &failure),
    };
    let mut stream = match Stream::releases(watched.identity) {
        Ok(stream) => stream,
        Err(failure) => return warn_unreconciled(watched, &merged_commit.0, &failure),
    };
    if let Some(parent) = observing {
        stream.inherit_operation(parent);
    }
    let _ = crate::release::reconcile_landing(
        registry,
        &located,
        watched.branch,
        watched.stream.map(crate::release::LandingStream::Opened),
        crate::release::Landing {
            commit: &merged_commit.0,
            head: Some(head.as_str()),
            at: landed_at,
            found: crate::release::Found::OnTheHost,
        },
        watched.url,
        &mut stream,
    );
    Some(crate::landed::RecordedLanding {
        commit,
        head: Some(head),
        change: Some(watched.url.clone()),
    })
}

/// Say on stderr that a merge the host reported could not be recorded here, and
/// answer as though it had not been found.
///
/// Answering `None` is the point: the caller goes on to decide the landing from the
/// records as they stand, which is what they still say. Reporting the merge without
/// having recorded it would leave a read answering `landed` that the next read,
/// reading the same records, answers `closed` — one landing, two answers.
fn warn_unreconciled<T>(
    watched: &Watched<'_>,
    commit: &str,
    failure: &dyn std::fmt::Display,
) -> Option<T> {
    eprintln!(
        "onevcs: warning: the host reports {url} merged at {commit}, and this host could not \
         record that landing for {branch} ({failure}); `onevcs status {branch}` still answers \
         from what is recorded",
        url = watched.url,
        branch = watched.branch,
    );
    None
}

/// Take up a merge the host performed after a publication of this branch stopped
/// watching for it, before this one decides what there is to publish.
///
/// The third of the three reads that meet such a change request, and it asks through
/// the *same* path the other two ask through — `status`'s landing read — so a
/// publication and a status cannot come to two answers about one change request.
/// What that read does with a merge the host reports is recorded on
/// [`reconcile_late_merge`]: the landing is written, the publication checkout is
/// fast-forwarded, and each automated target's baseline is captured at the merge
/// commit. The fetch below then brings the merge into this publication's own
/// comparison, which is what answers `nothing to publish` instead of opening a
/// second change request for work already on the base.
///
/// Best effort, and deliberately silent about its own failures: everything it could
/// establish is established again by the comparison this publication is about to
/// make, and a publication refused because a question about the host could not be
/// asked would be a worse answer than one that simply asks nobody.
fn take_up_a_late_merge(context: &Context<'_>, stream: &Stream) {
    let Ok(registry) = store::load() else {
        return;
    };
    // One landing read, remembered within itself as `status`'s own is.
    let _ = git::memoized(|| {
        crate::status::landing_of_within_observed(
            &registry,
            &context.branch,
            Some(&context.resolution.key),
            Some(context.hosting),
            stream.in_operation().then_some(stream),
        )
    });
}
