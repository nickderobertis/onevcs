//! What became of one piece of work.
//!
//! `recoverable` answers what is *unpublished*, and nothing answered what was
//! *proposed*, whether it *landed*, or how its checks went — so an agent asking
//! that question left this boundary for `gh pr list` and `gh pr checks`, and a
//! planner that consulted only the absence of an open change request concluded that
//! a change already squash-merged to `main` had never been published. This is the
//! one place those are answered together.
//!
//! Three things decide the shape of what it reports.
//!
//! **Landing is read off content, never off ancestry or off the host.** Publication
//! squashes, so a branch that landed is an ancestor of nothing afterwards and its
//! commits are in the base under no name they kept. What is true of it is that the
//! base already carries what it changed, which is the same question
//! [`crate::vcs::collect`] excludes a branch on — and the reason that exclusion was
//! illegible from outside is that nobody could ask about *one* branch.
//!
//! **Where a branch is comes from one search.** [`crate::workspace::checkouts_of`]
//! is the list `recover` and `publish-branch` locate a branch through, run clones
//! included, so a branch a verb can land is a branch this can report on.
//!
//! **The host is asked, and a host that cannot be reached is reported rather than
//! raised.** Everything above is answerable offline; the host adds what a change
//! request is doing now. A status that failed because a network call did leaves an
//! operator with none of the answer, which is the thing they came here for.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::{Date, Month, Time};
use url::Url;

use crate::error::{Error, Result};
use crate::event::{ArtifactId, EventKind, Line};
use crate::git::ObjectId;
use crate::host::{ChangeId, CheckSource, CheckState, Hosting};
use crate::landed::{self, Landed};
use crate::preserve::{ALREADY_ON_ORIGIN, PUSHED};
use crate::publish::{self, DraftReason};
use crate::recovery_cache::{self, Found};
use crate::registry::Registry;
use crate::releases::TargetName;
use crate::rules::{Approvals, MergePolicy};
use crate::session::{Lifecycle, Liveness, OnOrigin, Provenance, SessionHolder};
use crate::stack_base::StackParent;
use crate::store::{self, Resolution};
use crate::workspace::{Ref, Token};
use crate::{gh, git, guidance, home, policy, provenance, stream, vcs, workspace};

/// The version of the object `onevcs status --json` writes.
///
/// A report leaves this process and is read by whatever consumes the command, which
/// makes it a stored contract like the registry document and the rules file — and
/// like those it *says* which shape it is, rather than leaving a consumer to infer
/// that from which keys it can find. It is deliberately not a migration boundary:
/// nothing in this build reads a report back, so the number is what a consumer
/// branches on and there is no older shape here to read.
///
/// `2` is `publication.landed` — whether the work reached the base, which tier of
/// history decided that, and the commit that is the evidence — and the eighth
/// `publication.state`, `maybe-landed`, which is the answer a version 1 report had
/// no room for and reported as `landed` on an inference.
///
/// `3` is the rules gate going away. `identity.gate` was the rules file's `gate:`
/// and there is no such key any more; the top-level `gate` was the last verdict a
/// gate this crate ran had recorded, and this crate runs none. What replaces the
/// second is `merge_path`: the same question — was this work judged, what did the
/// judgement say, and where is what it wrote — asked of the verifier that actually
/// rules on it, which for a publishing push is the repository's own `pre-push`
/// hook. `identity.gate` has no replacement, because the identity's *own* detected
/// bar is a different field on a different document and `onevcs repos
/// --audit-gates` is what reports merge-path coverage.
///
/// `4` is `publication.draft`: the reason a change request was opened as a **draft**
/// and has not been taken out of one. It is the readback of the record the draft
/// amendment puts that reason in — the session's own event stream — and this report
/// is where it is rendered, because nothing else in this crate reads a stream back
/// for a person. A change nobody drafted, and one whose draft has since been lifted,
/// both omit the field: "there is no reason holding this back" is the same answer
/// either way, and the *reason* is only ever the one currently holding it.
///
/// `5` is the fourth landing answer, `in-part`, and the ninth `publication.state`
/// derived from it, `landed-in-part`.
///
/// `6` is `identity.workflow` and `identity.repo_type` going away. Both were the
/// registry's inferences from whether the origin had a host, settable by nothing,
/// and every decision they made is the resolved publication policy's now — which the
/// report already carries as `publication.merge_policy`, beside the
/// `identity.approvals` that carries the review requirement. A consumer that read
/// `workflow` to tell a local landing from a hosted one reads `merge_policy`:
/// `local-direct` is the local one.
///
/// `7` is the held draft. `publication.draft` gains the reason's `kind` —
/// `awaiting-release` or `held` — because a draft is held for one of two reasons now
/// and a consumer routes on which; `publication.held_as_draft` is what the *host*
/// says, where it could be asked, beside what this host's record says; and
/// `publication.described` is the last description written to the change request
/// through `change describe`, which is the one write to a change request's prose
/// after it exists and was recorded nowhere a person could read it.
///
/// `8` is `branch.on_origin`: where `onevcs preserve` put this branch on its
/// identity's origin, and the commit the origin carries it at. It is the readback of
/// the `branch-preserved` record, and this report is where it is rendered for the same
/// reason `publication.draft` is — nothing else in this crate reads a stream back for a
/// person. A branch nothing has preserved omits the field, and being on the origin
/// changes nothing about what `next` says lands the work: a preserved branch is kept,
/// not published.
///
/// `9` is `retired`: the readback of the `branch-retired` record of a branch nothing
/// on this host holds any more — its class, the proof it was retired on, which verb
/// or moment acted, and when. A branch retired `retirable` reads as landed, with the
/// retirement as the evidence, because a proof that it held nothing beyond its base
/// is the answer to whether its work is there. A branch nobody retired omits the
/// field, as every absent field of this report is omitted.
///
/// `10` is two readings the draft lifecycle needs. Every check in `checks` carries
/// `state` — `passed`, `failed`, `skipped`, `pending` or `no-verdict` — so a skipped
/// check reads as skipped rather than as whatever a reader made of its conclusion;
/// and `publication.draft` may be `{"kind": "awaiting-checks"}`, the draft a
/// publication opened while its required checks run, which carries no reason because
/// nobody asked for it.
///
/// `11` is a `retired` that may read `class: "keep"` under `mode: "discard"`: a branch
/// `onevcs reclaim --discard` deleted while it still held work nothing landed. Its
/// shape is unchanged; the bump is for a reader that took any `retired` for a landing,
/// which a discarded branch never is.
///
/// `12` is `branch.stack_base`: the parents a branch named in the stack-base namespace
/// carries, each at the newest head merged, read off the `Stack-Base` trailers of its
/// own history. A stack base is never landed itself, so `next` names no landing verb
/// for one, and a branch that is not a stack base omits the field. With it,
/// `branch.base` became the base the branch is judged against — the one the session
/// that cut it recorded, as its publication resolves it now, and the root only where no
/// session recorded one — rather than always the root, so a change drafted on a stack
/// base, or stacked on the change below, is measured by its own commits.
///
/// `13` is `publication.draft` reading `{"kind": "kept-for-review", "checks": …}`: a
/// draft held for a person's review under `change-open` with approvals required, which
/// read as `awaiting-checks` for as long as it stood. `checks` is what the publication
/// that last held it knew of its required checks — `passed` or `passed-with-skipped`
/// from its watch, or `unchecked` where it deferred their verdict — so a republished
/// draft reports its own publication rather than the first one's.
///
/// Every change to what the object carries bumps this in the same change that
/// updates the checked-in goldens under `crates/onevcs/tests/golden/`, which
/// `tests/e2e/accounting.rs` holds to this command's own output byte for byte.
pub const REPORT_VERSION: u32 = 13;

/// A schema version this build reads, checked where a report is read.
///
/// The check is in the conversion, as it is for every other validated value in this
/// crate: a report declaring a version this build does not know does not deserialize
/// at all, rather than deserializing into something a reader then has to remember to
/// question. That matters more here than for most, because the whole purpose of the
/// number is to be *acted on* — a consumer that read a v2 document as a v1 one would
/// be reading fields that moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
pub struct ReportVersion(u32);

impl ReportVersion {
    /// The version this build writes.
    pub fn current() -> Self {
        ReportVersion(REPORT_VERSION)
    }
}

impl TryFrom<u32> for ReportVersion {
    type Error = String;

    fn try_from(value: u32) -> std::result::Result<Self, Self::Error> {
        if value == REPORT_VERSION {
            Ok(ReportVersion(value))
        } else {
            Err(format!(
                "a status report declares version {value}; this build reads version \
                 {REPORT_VERSION}"
            ))
        }
    }
}

impl From<ReportVersion> for u32 {
    fn from(version: ReportVersion) -> Self {
        version.0
    }
}

/// Everything `onevcs` knows about one piece of work.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    /// The schema version this object is written at, so a consumer reads a shape it
    /// was told rather than one it guessed.
    pub version: ReportVersion,
    /// The reference as it was asked for, and how it was read.
    #[serde(rename = "ref")]
    pub reference: Reference,
    /// The identity the work belongs to, and the policy its rules resolve to.
    pub identity: IdentityReport,
    /// The session that holds or held the branch, when one is recorded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionReport>,
    /// The branch itself: who has it, what it carries, and what it records.
    pub branch: BranchReport,
    /// What was proposed for it, and whether that landed.
    pub publication: PublicationReport,
    /// The retirement of a branch nothing on this host holds any more, as its record
    /// says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired: Option<RetiredReport>,
    /// What the host says its checks are doing, or why it could not be asked.
    pub checks: ChecksReport,
    /// The last thing this work's merge path said about it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merge_path: Option<MergePathReport>,
    /// The command that advances the work, or why none does.
    pub next: NextReport,
    /// Anything this report could not read, so a gap is stated rather than left to
    /// look like an answer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// The reference, and which of the four spellings it turned out to be.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Reference {
    /// What was typed.
    pub given: String,
    /// How it resolved.
    pub kind: RefKind,
}

/// Which spelling a reference was read as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RefKind {
    /// A change request's URL.
    ChangeUrl,
    /// A session token.
    SessionToken,
    /// A branch name.
    Branch,
    /// A commit.
    Commit,
}

/// The identity, and what its rules resolve to for this repository.
///
/// How the identity publishes is not here twice: `publication.merge_policy` is the
/// resolved publication, and it is the one fact that says whether work lands locally
/// or through the host. The review requirement is `approvals`, the other field the
/// rules resolve.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IdentityReport {
    /// The identity key.
    pub key: String,
    /// The checkout publication fast-forwards, never works in.
    pub publication_checkout: PathBuf,
    /// Whether the rules require approvals.
    pub approvals: Approvals,
}

/// The session that holds or held the branch.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionReport {
    /// The token every session-keyed command takes.
    pub token: Token,
    /// Whether it is open or closed.
    pub state: Lifecycle,
    /// Whether the process that opened it is still there.
    pub liveness: Liveness,
    /// The base the branch was cut from.
    pub base: Ref,
    /// The per-run clone.
    pub clone: PathBuf,
    /// The worktree the change was made in.
    pub worktree: PathBuf,
}

/// The branch: everywhere it is, what it is ahead of, and what it records.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BranchReport {
    /// The branch name.
    pub name: Ref,
    /// The base it is compared against: the one the session that cut it recorded, as
    /// its publication resolves it now, and the identity's root where no session
    /// recorded one.
    pub base: Ref,
    /// The change base a preserved commit recorded, for a stacked change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change_base: Option<Ref>,
    /// Every checkout and per-run clone holding it, in search order.
    pub holders: Vec<Holder>,
    /// How many commits it has that the base does not. Absent where nothing on
    /// this host holds the branch, which is not the same as none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ahead: Option<usize>,
    /// What its provenance says. Absent for the same reason `ahead` is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provenance: Option<BranchProvenance>,
    /// Where `onevcs preserve` put the branch on its identity's origin, when it has,
    /// read back from this host's own record of that preservation.
    ///
    /// On the branch section rather than the publication's, because it is a fact about
    /// where the branch *is* and not about what was proposed for it: a preserved branch
    /// is unpublished, and `publication.state` says so beside this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_origin: Option<OnOrigin>,
    /// What `onevcs stack-base` merged into this branch, where its name makes it a
    /// stack base.
    ///
    /// Read off the `Stack-Base` trailers of the branch's own history, so it answers on
    /// a host that never saw the branch assembled. A branch that is not one omits it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack_base: Option<StackBaseReport>,
}

/// A stack base: a branch merging several parents onto a root, which is drafted
/// against and never landed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StackBaseReport {
    /// Every parent a stack-base merge brought in, in the order each was first
    /// merged, at the newest head merged — a parent a later assembly dropped because
    /// it landed included, since its merge is still in the branch's history.
    pub parents: Vec<StackParent>,
}

/// One repository holding the branch, and what that repository is.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Holder {
    /// Where it is.
    pub path: PathBuf,
    /// Which kind of repository this identity keeps work in.
    pub kind: HolderKind,
    /// The session whose run clone this is, when it is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<Token>,
}

/// Which of the three places an identity keeps a branch this holder is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HolderKind {
    /// The checkout publication fast-forwards.
    PublicationCheckout,
    /// Another checkout registered for this identity.
    RegisteredCheckout,
    /// A per-run clone, which is where work a run stopped in the middle of lives.
    RunClone,
}

/// What a branch's provenance says about how its work came to be there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BranchProvenance {
    /// Every step finished.
    Complete,
    /// A step did not finish, and no verified recovery has cleared it.
    IncompleteUnattested,
    /// A step did not finish, and a recovery attested that verification cleared it.
    IncompleteAttested,
}

/// What was proposed for the work, and whether it reached the base.
///
/// Read through the conversion below, which is where the one thing these two fields
/// could disagree about is settled: a document whose `state` says the work landed
/// and whose `landed` says it did not — or the other way about — does not
/// deserialize at all, rather than becoming a report a reader has to remember to
/// question. The number that says which shape a report is exists to be *acted on*,
/// and so does this.
// llmlint: ignore[invalid_states_unrepresentable] the two cannot be one field: `state` is
// the word this report has always carried and `landed` is the three-answer version of it,
// and a consumer branching on either is why both are written. The report is a *document*
// before it is a type — nothing in this build constructs one but `run`, which derives the
// word from the answer in one place — so the boundary that can be held is the one where a
// report is read, and it refuses a document whose two halves disagree.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(try_from = "AnyPublication")]
pub struct PublicationReport {
    /// Where the work has got to, which is the landing below and what the host says
    /// about a change request, in one word.
    pub state: Landing,
    /// Whether the work reached the base, and what says so.
    ///
    /// Not a second answer beside [`state`](Self::state) — it is the answer `state`
    /// is derived from, so the two cannot disagree — but the fuller one: it carries
    /// the tier that decided it and the commit that is the evidence, and it has a
    /// third value `state` had no room for.
    pub landed: Landed,
    /// The change request, when one is recorded or open.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change_url: Option<String>,
    /// Why the change request is open as a **draft**, where this host's own record
    /// says it is one and nothing has lifted it since.
    ///
    /// The readback of where the draft amendment puts that reason: the session's
    /// event stream, and nowhere else — a draft change request on the host says that
    /// it is one and never why, so without this an operator holding only the host
    /// can see the work is held back and not what is holding it.
    ///
    /// Omitted for a change nobody drafted **and** for one whose draft was lifted,
    /// which are the same answer to the question this field asks: there is no reason
    /// holding this change back now. What was drafted and then lifted is still in the
    /// stream, which is what `onevcs events` is for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft: Option<StandingDraft>,
    /// Whether the host is holding the change request as a draft right now, as the
    /// host itself answered.
    ///
    /// Beside [`draft`](Self::draft) rather than folded into it, because the two are
    /// two facts: this host's record says why a draft was opened, and the host says
    /// whether one stands. Omitted where the host could not be asked, or would not
    /// say — never `false` for either, since "not a draft" is what lets a change be
    /// asked to merge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held_as_draft: Option<bool>,
    /// The last description written to the change request through `onevcs change
    /// describe`, where one was.
    ///
    /// The readback of `change-described`: when it was written, the artifact the
    /// body was stored as, and the title where the description replaced it. A change
    /// request nobody described after opening it omits the field.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub described: Option<DescribedReport>,
    /// The policy this identity's rules publish under.
    pub merge_policy: MergePolicy,
}

/// A branch's retirement, as the `branch-retired` record says it.
///
/// Its fields are private and it is made in two places, both of which hold the one
/// rule between them: [`RetiredReport::of`], from a record `RetiredRecord::read`
/// already refused unless the class, the proof and the mode agree, and the conversion
/// below, which refuses a document where they do not. So a report of a branch retired
/// as holding nothing beyond its base always names its proof, and one reclaimed as
/// superseded never does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "AnyRetired")]
pub struct RetiredReport {
    /// Which class it was retired as.
    class: crate::retire::RetirementClass,
    /// What proved it held nothing beyond its base; absent for a branch reclaimed as
    /// superseded or discarded as kept, the two classes retired without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    proof: Option<crate::retire::RetirementProof>,
    /// Which verb or moment acted: `verb`, `session-close`, `sweep` or `pass`.
    trigger: crate::retire::Trigger,
    /// What it acted under: `retire`, `reclaim`, `discard` or `automatic`.
    mode: crate::retire::Acting,
    /// When, as the event stream stamped it.
    at: Stamp,
    /// The commit the branch was deleted at.
    tip: crate::host::Sha,
}

/// A retirement report as a document spells it, before its fields are held to each
/// other.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnyRetired {
    class: crate::retire::RetirementClass,
    #[serde(default)]
    proof: Option<crate::retire::RetirementProof>,
    trigger: crate::retire::Trigger,
    mode: crate::retire::Acting,
    at: Stamp,
    tip: crate::host::Sha,
}

impl TryFrom<AnyRetired> for RetiredReport {
    type Error = String;

    fn try_from(any: AnyRetired) -> std::result::Result<Self, Self::Error> {
        let retirable = any.class == crate::retire::RetirementClass::Retirable;
        if !any.mode.permits_class(any.class) || retirable != any.proof.is_some() {
            return Err(format!(
                "a retirement as {} under {} {} a proof, which no retirement is",
                any.class.as_str(),
                any.mode.as_str(),
                if any.proof.is_some() {
                    "with"
                } else {
                    "without"
                },
            ));
        }
        Ok(RetiredReport {
            class: any.class,
            proof: any.proof,
            trigger: any.trigger,
            mode: any.mode,
            at: any.at,
            tip: any.tip,
        })
    }
}

impl RetiredReport {
    /// The report of one record, where its stamp is one this report can carry.
    fn of(record: &crate::retire::RetiredRecord) -> Option<Self> {
        Some(RetiredReport {
            class: record.class(),
            proof: record.proof().cloned(),
            trigger: record.trigger(),
            mode: record.mode(),
            at: Stamp::try_from(record.at().to_owned()).ok()?,
            tip: record.tip().clone(),
        })
    }

    /// The landing a retirement answers with: landed, on the evidence of its proof,
    /// for a branch retired as holding nothing beyond its base; nothing for one
    /// reclaimed or discarded, whose differences were thrown away rather than landed.
    ///
    /// The commit it names is the one on the base the work reached — what a release is
    /// compared against — found by [`landed_on_base`], and the proof's own commit only
    /// where nothing on the base can be found for it.
    fn landed(&self, on_base: Option<String>) -> Option<Landed> {
        let proof = self.proof.clone()?;
        (self.class == crate::retire::RetirementClass::Retirable).then(|| Landed::Yes {
            evidence: landed::LandingEvidence::Retired {
                commit: crate::host::Sha(on_base.unwrap_or_else(|| proof.commit().to_owned())),
                proof,
            },
        })
    }
}

/// The commit on the base a retired branch's work reached, read from what this host
/// recorded and from the base's own history in the checkout every publication
/// fast-forwards: a landing recorded for it, the base commit naming the branch commit
/// its recorded landing proof names, the base commit naming its merged change request,
/// or — for content the base already carried — the base commit it was compared against.
fn landed_on_base(
    resolution: &Resolution,
    base: &Ref,
    streams: &[Recorded],
    work: &Work,
    session: Option<&str>,
    proof: Option<&crate::retire::RetirementProof>,
) -> Option<String> {
    let publication = resolution.publication.as_path();
    let tip = vcs::base_ref(publication, base);
    let recorded = recorded_for(streams, &work.identity, &work.branch, session);
    if let Some(landing) = recorded.landing {
        if git::known_to_reach(publication, landing.commit.as_str(), &tip).unwrap_or(false) {
            return Some(landing.commit.as_str().to_owned());
        }
    }
    let mentioning = |needle: &str| git::first_commit_mentioning(publication, &tip, needle);
    match proof? {
        crate::retire::RetirementProof::RecordedLanding { commit } => mentioning(&commit.0),
        crate::retire::RetirementProof::MergedChangeRequest { change_url, .. } => {
            let number = change_url
                .as_str()
                .trim_end_matches('/')
                .rsplit('/')
                .next()?;
            mentioning(&format!("(#{number})")).or_else(|| mentioning(change_url.as_str()))
        }
        crate::retire::RetirementProof::ContentIdentical { base_commit } => {
            Some(base_commit.0.clone())
        }
    }
}

/// The retirement a report about this work carries: the newest one recorded, where
/// nothing on this host holds the branch any more. A name re-cut since is new work,
/// and its old retirement says nothing about it.
fn retired_now(streams: &[Recorded], work: &Work, holders: &[Holder]) -> Option<RetiredReport> {
    if !holders.is_empty() {
        return None;
    }
    retirement_of(streams, &work.identity, &work.branch)
        .as_ref()
        .and_then(RetiredReport::of)
}

/// One description written to a change request after it was opened, as the stream
/// recorded it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DescribedReport {
    /// When it was written, as the event stream stamped it.
    pub at: Stamp,
    /// The artifact the body was stored as, readable with `onevcs artifact cat`.
    /// Absent where the write was recorded without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artifact: Option<ArtifactId>,
    /// The title the description replaced the change request's with, where it did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// One preservation of one branch, as the stream recorded it.
///
/// The branch travels with it because a record is matched to the branch a reader asked
/// about, and the two halves of the answer travel together because either alone is
/// useless: a remote with no commit does not say whether *this* work is there, and a
/// commit with no remote does not say where.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PreservedRecord {
    /// The branch it put on the origin, held to being a name git would accept where the
    /// stream was read.
    branch: Ref,
    /// Where it went, and the commit the origin carries it at.
    on_origin: OnOrigin,
}

/// A publication section as a document spells it, before the two answers in it have
/// been held to each other.
///
/// The same fields, and it exists only so that the check above has something to run
/// on: serde gives a conversion the whole value or nothing, and what has to be
/// checked here is one field against another.
#[derive(Deserialize)]
struct AnyPublication {
    state: Landing,
    landed: Landed,
    #[serde(default)]
    change_url: Option<String>,
    #[serde(default)]
    draft: Option<StandingDraft>,
    #[serde(default)]
    held_as_draft: Option<bool>,
    #[serde(default)]
    described: Option<DescribedReport>,
    merge_policy: MergePolicy,
}

impl TryFrom<AnyPublication> for PublicationReport {
    type Error = String;

    fn try_from(value: AnyPublication) -> std::result::Result<Self, Self::Error> {
        // A document is input, and the reason is the one field of this section that a
        // *person* reads off a line. So it is held to the publication's own rule
        // rather than to a restatement of it: a reason no publication could have
        // carried is not one this report reads back, for the reason the two landing
        // answers below cannot disagree — the number exists to be acted on, and a
        // document half-read is how a consumer acts on a field it never saw.
        if let Some(reason) = &value.draft {
            reason.checked().map_err(|refusal| refusal.to_string())?;
        }
        // The word and the answer are one decision, and a document is where the two
        // could come apart. What holds them together is `fixed_word` — the same
        // derivation `run` writes the word from — so this is the one rule read from
        // both ends rather than a second statement of it. An answer a record decided
        // fixes the word outright and is held to exactly that word; the two the
        // comparison gives fix none, because which of the remaining words applies is
        // the host's and this host's own record's to say.
        let fixed = fixed_word(&value.landed);
        let claims_a_record = matches!(value.state, Landing::Landed | Landing::LandedInPart);
        if (fixed.is_some() || claims_a_record) && fixed != Some(value.state) {
            return Err(format!(
                "a report says the work is {state:?} and that history decided {landed:?}; those \
                 are two answers to one question",
                state = spell_landing(value.state),
                landed = spell_landed(&value.landed),
            ));
        }
        Ok(PublicationReport {
            state: value.state,
            landed: value.landed,
            change_url: value.change_url,
            draft: value.draft,
            held_as_draft: value.held_as_draft,
            described: value.described,
            merge_policy: value.merge_policy,
        })
    }
}

/// Where one piece of work has got to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Landing {
    /// The base carries this branch's content: the change reached it, however it
    /// was merged.
    Landed,
    /// A change request is open and the host has been asked to land it once its
    /// checks pass.
    Queued,
    /// A change request is open, awaiting whatever its policy waits for.
    Open,
    /// A change request was opened and is no longer open, and the base does not
    /// carry the work.
    #[serde(rename = "closed-without-landing")]
    Closed,
    /// A change request was opened, and the host could not be asked what became
    /// of it.
    Published,
    /// A landing this branch's work reached the base at is recorded, and the branch
    /// has gone on since: part of it is on the base and part of it is not.
    ///
    /// Not `Landed`, because there is work left to publish; not `Unpublished`,
    /// because the base carries what the landing carried and a consumer waiting on
    /// its release can be answered.
    LandedInPart,
    /// The base carries everything this branch changed, and nothing in history
    /// records that it reached it — neither a landing, nor a change request's
    /// number, nor a landing trailer. Consistent with a landing nobody here
    /// recorded, and with somebody else having made the same change.
    MaybeLanded,
    /// The branch has nothing the base does not already carry.
    NothingToPublish,
    /// Nothing has been proposed for this branch.
    Unpublished,
}

/// What the host reports about the change request's checks.
///
/// One or the other, never both halves of each: a section carrying an answer *and*
/// the reason there is none could report "could not look" as "nothing blocks this",
/// which is the one thing that turns an unverified merge into one that looks verified.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum ChecksReport {
    /// The host answered, with these checks and from these sources. Empty is an
    /// answer: a change request with no checks on it, or none open at all.
    Reported {
        /// One entry per check the host reports.
        checks: Vec<CheckReport>,
        /// Which of the host's sources the answer was read from.
        sources: Vec<CheckSource>,
    },
    /// The host could not be asked, and this is why. The whole reason this section
    /// degrades rather than failing the command: an unreachable host is a gap in
    /// the answer, and the rest of the answer is still true.
    Unavailable {
        /// What the host, the credential, or `gh` itself said.
        because: String,
    },
}

/// One check, as the host reports it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckReport {
    /// The check's name.
    pub name: String,
    /// Where it is, in the host's own vocabulary.
    // llmlint: ignore[invalid_states_unrepresentable] this is `Check::status` passed
    // through, and the approved contract fixes that field as `String` and enumerates no
    // value set for it — the vocabulary differs per host, which is the thing this crate
    // exists to abstract, and it is recorded as open question 1 in
    // docs/inferred-surface.md for the planner to settle across the three repositories.
    // An enum here would decide that question locally *and* disagree with the type this
    // value is copied from.
    pub status: String,
    /// How it ended, once it has.
    // llmlint: ignore[invalid_states_unrepresentable] the other half of the same open
    // question, for the same reason: `Check::conclusion` is `Option<String>` because the
    // contract names the field and fixes no conclusion vocabulary. Absent means the check
    // has not concluded, which is the one state this report does narrow.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conclusion: Option<String>,
    /// Which of the five states [`Check::state`](crate::Check::state) classifies it
    /// in — `skipped` apart from `passed`, which is the distinction a reader of the
    /// raw conclusion used to have to draw for itself, and drew wrongly.
    pub state: CheckState,
    /// Whether it blocks the merge.
    pub required: bool,
}

/// The last thing this work's merge path said about it, and where it said it.
///
/// A publishing push is where the merge path rules on a change — git runs the
/// repository's `pre-push` hook there, and its verdict arrives as that push's
/// output and nowhere else — so the `push` event is what this is read from.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MergePathReport {
    /// What it ruled.
    pub verdict: Verdict,
    /// The preserved log, which outlives the tree the publication was built in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log: Option<PathBuf>,
    /// The session stream that recorded it.
    pub recorded_by: String,
}

/// What a merge path said about the work it was handed.
///
/// Two verdicts and a third for an event this build cannot read: a `push` that
/// recorded no `accepted` said nothing about the change, and reporting that as a
/// refusal would name a merge path that never refused anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    /// It accepted the change.
    Pass,
    /// It refused the change.
    Fail,
    /// The event named no verdict this build reads.
    Unrecorded,
}

/// The command that advances the work, or why none does.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NextReport {
    /// The exact invocation, quoted so that running it as printed runs it over
    /// the same arguments.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Why that is the next step, or why there is none.
    pub because: String,
}

/// One piece of work: the identity it belongs to and the branch that carries it.
struct Work {
    /// The identity key.
    // llmlint: ignore[invalid_states_unrepresentable] an identity key is a `String`
    // everywhere this crate spells one — the registry document's own map key,
    // `Recoverable::identity`, `SessionRecord::identity` — so a newtype here would
    // disagree with the types the contract fixes. Every value that reaches this came out
    // of a registry `store::resolve` accepted, which is where a key is decided.
    identity: String,
    /// The branch that carries it, as git's own parser accepted it.
    branch: Ref,
}

/// What this host's own streams recorded about one piece of work.
///
/// Latest-first by the envelope's own timestamp rather than by the order the
/// streams happened to be listed in: a branch published twice has two records of
/// itself, and the newer one is the one somebody is asking about.
///
/// One reader rather than one per caller, because what these records *decide* is a
/// landing: `status` renders it and `release status` compares a release against it,
/// and two readings of the same streams would be two answers about one branch.
struct Told {
    change_url: Option<String>,
    /// The reason a draft is standing right now, which is the newest `change-drafted`
    /// with nothing that lifted it since — across every stream of this branch, not
    /// only the one that drafted it. The publication that lifts a draft is a *later*
    /// one carrying no reason, and a branch-keyed verb writes its own stream, so the
    /// draft and the lift routinely sit in two different records of one branch.
    draft: Option<StandingDraft>,
    /// The newest `change-described` across every stream of this branch.
    described: Option<DescribedReport>,
    /// Where the newest `branch-preserved` of *this* branch put it on its origin.
    on_origin: Option<OnOrigin>,
    asked_the_host_to_land: bool,
    merge_path: Option<MergePathReport>,
    recorded: landed::Recorded,
    /// The newest `change-opened` across every stream of this branch, whole — which
    /// is what addresses the change request to the host on a later read.
    opened: Option<Opened>,
    /// The stream that recorded that `change-opened` — the newest one, where several
    /// did — which is where a landing discovered after that publication ended is
    /// written, so the next read finds it as a recorded landing.
    change_stream: Option<String>,
}

/// What a `change-opened` event recorded about the change request it opened.
///
/// The URL is what a person reads and what this crate stores; the id is how the
/// host is addressed about it afterwards, and the base is the branch it targets.
/// Read back together, because a change request is addressed by all three or by
/// none — see [`Told::opened`].
#[derive(Debug, Clone)]
struct Opened {
    /// Where a human reads it.
    url: String,
    /// The host's own identifier for it, where the stream recorded one.
    id: Option<String>,
    /// The branch it targets, where the stream recorded one.
    base: Option<String>,
}

fn from_streams(streams: &[Recorded], work: &Work, session: Option<&str>) -> Told {
    let relevant = relevant_streams(streams, &work.identity, &work.branch, session);
    let opened = latest(
        relevant
            .iter()
            .filter_map(|record| record.opened_for(&work.identity)),
    );
    let change_url = opened.as_ref().map(|opened| opened.url.clone());
    Told {
        draft: standing_draft(&relevant),
        described: latest(
            relevant
                .iter()
                .filter_map(|record| record.described.clone()),
        ),
        on_origin: preserved_in(&relevant, &work.branch),
        asked_the_host_to_land: relevant.iter().any(|record| record.asked_the_host_to_land),
        merge_path: latest(
            relevant
                .iter()
                .filter_map(|record| record.merge_path.clone()),
        ),
        recorded: landed::Recorded {
            landing: latest(
                relevant
                    .iter()
                    .filter_map(|record| record.landing_for(&work.identity)),
            ),
            // Parsed rather than passed through, for the same reason: the report
            // prints this URL and the decision *compares* it, and a value that is no
            // URL names no change request to look for.
            change: change_url.as_deref().and_then(|url| Url::parse(url).ok()),
        },
        change_url,
        opened,
        change_stream: newest(relevant.iter().filter_map(|record| {
            record.opened_for(&work.identity).map(|opened| Stamped {
                at: opened.at,
                value: record.token.clone(),
            })
        }))
        .map(|stamped| stamped.value),
    }
}

/// The reason a draft is standing over this branch right now, or none.
///
/// Two records decide it and both are stamped, because they are written by two
/// different publications: `change-drafted` says a change was opened as one and why —
/// or `draft-kept-for-review`, written later by the same publication, says green checks
/// left it one for a person's review, which replaces the reason in the order that
/// stream wrote them — and `draft-lifted` says a later publication took it out. Which is newer is the
/// answer, so a lift is compared against the draft it answers rather than assumed to
/// follow it in the order the streams happened to be listed in — a branch drafted by
/// a session and lifted by `publish-branch` has the two in *different* streams, and
/// reading only the drafting one would report a reason nothing is holding.
///
/// Within one stream the order is the stream's own: a draft record written after a
/// lift has already forgotten that lift when it is read, so this compares only what
/// separate streams recorded.
///
/// A lift stamped at the same moment as a draft clears it. The two cannot be
/// simultaneous — a lift answers a draft the host was already holding — so an equal
/// stamp is a clock that could not tell them apart, and reporting a reason that may
/// already be spent is the direction that sends somebody to wait for a release that
/// has arrived.
fn standing_draft(relevant: &[&Recorded]) -> Option<StandingDraft> {
    let drafted = newest(relevant.iter().filter_map(|record| record.draft.clone()))?;
    let lifted = relevant
        .iter()
        .filter_map(|record| record.lifted.clone())
        .max();
    match lifted {
        Some(lifted) if lifted >= drafted.at => None,
        _ => Some(drafted.value),
    }
}

/// Which of this branch's sessions answers for it, and which of them must not.
///
/// A branch outlives the run that cut it, so several sessions can hold a copy of one
/// name — and until a retried session said which session continued it, nothing told
/// the copy the work went on in from the copy it was taken over from. Both were
/// asked, and the *least* certain answer won: a superseded clone holding commits
/// nobody published reported "there is work here and nothing says it landed" for a
/// change that had merged.
struct Answering {
    /// The newest session of the chain, whose evidence is the branch's.
    session: Option<workspace::Record>,
    /// The sessions something superseded, whose copies of the branch answer for
    /// nothing.
    superseded: BTreeSet<String>,
    /// Why nothing may be concluded, where a chain of this branch's sessions is one
    /// this host cannot follow to an end.
    broken: Option<String>,
}

/// The session that holds or held one piece of work, followed to its newest retry.
///
/// Every session of the branch is followed, not just the one a preference picked:
/// a chain is broken by a hop that is missing, crosses identities, or closes on
/// itself, and which record a reader happened to start from must not decide whether
/// it notices. An open session still wins where two chains end apart, which is the
/// preference this always had.
fn answering(work: &Work) -> Result<Answering> {
    Ok(answering_among(work, workspace::all()?))
}

/// [`answering`], over records the caller already read.
fn answering_among(work: &Work, records: Vec<workspace::Record>) -> Answering {
    let held: Vec<workspace::Record> = records
        .into_iter()
        .filter(|record| record.identity == work.identity && record.branch == work.branch)
        .collect();
    let mut broken = None;
    let mut ends = Vec::new();
    for record in &held {
        match workspace::newest(record) {
            Ok(end) => ends.push(end),
            Err(why) => {
                broken.get_or_insert(why);
            }
        }
    }
    Answering {
        session: ends
            .into_iter()
            .max_by_key(|record| record.state == Lifecycle::Open),
        superseded: held
            .iter()
            .filter(|record| record.retried_by.is_some())
            .map(|record| record.token.to_string())
            .collect(),
        broken,
    }
}

/// The copies of a branch whose answer about it is still that branch's.
///
/// A superseded session's clone is left exactly where the run stopped, and what it
/// holds is the work that was taken over rather than the work that went on. It is
/// still a place the branch is — the report says so — and it is no longer a place
/// the branch is *decided* from.
fn carrying<'a>(holders: &'a [Holder], superseded: &BTreeSet<String>) -> Vec<&'a Holder> {
    holders
        .iter()
        .filter(|holder| {
            holder
                .session
                .as_ref()
                .is_none_or(|token| !superseded.contains(&token.to_string()))
        })
        .collect()
}

/// The base a branch is judged against: the one the session answering for it recorded
/// (`vcs::session_base`) — a stack base, for a change drafted on one — and `root` only
/// where no session recorded one, or where nothing here can name the one it did.
///
/// The rule `recoverable` lists a branch by, so the two reports measure one branch
/// against one base.
fn own_base(
    resolution: &Resolution,
    root: Ref,
    answering: &Answering,
    carrying: &[&Holder],
) -> Ref {
    answering
        .session
        .as_ref()
        .map(vcs::session_base)
        .filter(|own| {
            *own != root
                && (vcs::base_commit(&resolution.publication, own).is_some()
                    || (!carrying.is_empty()
                        && carrying
                            .iter()
                            .all(|holder| vcs::names_a_base(&holder.path, own))))
        })
        .unwrap_or(root)
}

/// What one landing read judges its copies under: where this identity keeps its
/// authoritative checkout, which object store may be lent, the base and the work, what
/// this host recorded about it, and the session records read once for the whole
/// answer.
///
/// One value rather than seven arguments, because every caller of [`judge`] assembles
/// exactly this and the list had grown past reading.
struct Judging<'a> {
    resolution: &'a Resolution,
    lent: Option<&'a Path>,
    base: &'a Ref,
    work: &'a Work,
    recorded: &'a landed::Recorded,
    trailers: &'a provenance::Trailers,
    /// Which run each clone belongs to, for naming a copy git will not read.
    sessions: &'a [workspace::Record],
}

/// Ask every copy of the branch this host holds whether the work landed.
///
/// Each is asked through `lent` — the object store of the checkout every publication
/// fast-forwards — so a copy that has not fetched since a landing is still asked
/// about a base that carries it, rather than about the one it last saw.
///
/// Answers every verdict it reached, and beside them every copy git would not read.
fn judge(
    holders: &[&Holder],
    under: &Judging<'_>,
) -> (Vec<(PathBuf, String, Landed)>, Vec<String>) {
    let current = vcs::base_commit(&under.resolution.publication, under.base);
    let mut judged = Vec::new();
    let mut unread = Vec::new();
    for holder in holders {
        let asked = git::Asked::borrowing(&holder.path, under.lent);
        let compared = vcs::judged_against(asked, under.base, current.as_ref());
        let work = recovery_cache::begin(&holder.path, &under.work.branch, &compared);
        // A copy git will not read is one this read goes on without. It is a *copy*
        // of the work, not the work — every other copy still holds the branch, and
        // the records that decide a landing are not in it at all — so a torn one is
        // a finding beside the answer rather than the end of it.
        match landed::decide(
            asked,
            &compared,
            current.as_ref(),
            &under.work.branch,
            under.recorded,
            under.trailers,
        ) {
            Ok(verdict) => {
                work.end(Found::finished(verdict.is_landed()));
                judged.push((holder.path.clone(), compared, verdict));
            }
            Err(failure) => unread.push(unreadable(
                &holder.path,
                &failure.to_string(),
                under.sessions,
            )),
        }
    }
    (judged, unread)
}

/// Which copy of a branch answers the landing question, and what it answered.
///
/// The one a landing accounts for least. A branch does not stop when it lands — a
/// session continuing a name that already means something commits onto the same
/// branch — so where two copies disagree, the copy still holding work is the one
/// whose answer is true of the *work*. Each tier already guards its own answer that
/// way: a copy reads anything but `yes` exactly when it carries something no record
/// covers. Ranking the four and taking the least certain is what carries that guard
/// across copies, so a spent run clone's landing cannot answer for a checkout holding
/// commits nobody published — the one direction this must never fail in. Ties go to
/// the first holder.
///
/// `in-part` ranks under `yes` and over the two the comparison gives, which is the
/// same ordering read as *how much of the branch a landing accounts for*: none of it,
/// then some of it, then all of it. So a copy still holding work wins over one whose
/// landing covers everything, and a copy that at least found the landing wins over
/// one that found nothing.
fn carrier_of(judged: &[(PathBuf, String, Landed)]) -> Option<&(PathBuf, String, Landed)> {
    judged.iter().min_by_key(|(_, _, verdict)| match verdict {
        Landed::No => 0,
        Landed::Unknown => 1,
        Landed::InPart { .. } => 2,
        Landed::Yes { .. } => 3,
    })
}

/// Ask the host once whether a change request a `checks-unsettled` close stopped
/// watching has merged since, and take a landing it reports into *this* read.
///
/// The state it is asked of is the state that close leaves: this host recorded a
/// change request for the branch, it asked the host to land it, and no landing is
/// recorded for it. A branch nobody proposed, one nothing was asked to land, and one
/// whose landing is already on the record all pass straight through — so the question
/// is one host call on one read, and no read makes it twice.
///
/// Three things have to be recorded for the host to be addressed at all: the change
/// request's URL, the host's identifier for it, and the branch it targets — all three
/// out of the one `change-opened` event. The head is the commit some copy of the
/// branch here stands at, which is what this host last pushed as the change's head.
/// Anything missing leaves the record exactly as it stands, which is also what an
/// open or closed-unmerged change request leaves.
///
/// What it writes into `told` is the landing itself, so the tiers below run against
/// it: [`landed::decide`]'s first tier reads exactly this record, and the publication
/// checkout that the reconciliation fast-forwarded is the store every copy is asked
/// through. That is the whole of "recomputed from that state" — the state, the word,
/// and the planner guidance all come out of the one pass that found it.
fn reconcile_late_merge(
    registry: &Registry,
    work: &Work,
    told: &mut Told,
    carrying: &[&Holder],
    hosting: &dyn Hosting,
    observing: Option<&crate::stream::Stream>,
) {
    if told.recorded.landing.is_some() || !told.asked_the_host_to_land {
        return;
    }
    let (Some(opened), Some(url)) = (told.opened.as_ref(), told.recorded.change.as_ref()) else {
        return;
    };
    let (Some(id), Some(base)) = (opened.id.as_deref(), opened.base.as_deref()) else {
        return;
    };
    // A superseded clone's copy is not asked: what it holds is the work that was
    // taken over, and the head of the change request is the head of the work that
    // went on. `carrying` is that distinction, already made for the tiers.
    let Some((repo, head)) = carrying.iter().find_map(|holder| {
        git::tip(&holder.path, &work.branch).map(|tip| (holder.path.as_path(), tip))
    }) else {
        return;
    };
    let merged = publish::reconcile_late_merge(
        registry,
        &publish::Watched {
            identity: &work.identity,
            branch: &work.branch,
            url,
            id,
            base,
            head: &head,
            repo,
            stream: told.change_stream.as_deref(),
        },
        hosting,
        observing,
    );
    // Through the conversion that decides what an object id is, for the reason every
    // other commit this module takes from outside goes through it: the value is
    // handed to git as a revision, and one that is not an id names no commit.
    told.recorded.landing = merged;
}

/// Where a reference's work stands in history, for a caller that needs the landing
/// and nothing else.
///
/// The same decision `run` reports, reached through the same helpers and the same
/// tiers, and decided from history alone. The host is asked exactly one question
/// before those tiers run and none after — whether a change request a
/// `checks-unsettled` close stopped watching has merged since — and a caller with
/// no [`Hosting`] to hand asks even that of nobody.
pub(crate) struct LandingOf {
    /// The resolvable work reference the caller supplied.
    pub reference: String,
    /// The identity the work belongs to.
    pub identity: String,
    /// The branch that carries it.
    pub branch: Ref,
    /// Whether it reached the base, and what says so.
    pub landed: Landed,
    /// The copy that answered, which is where the landing commit can be read.
    pub carrier: Option<PathBuf>,
    /// The object store that copy was asked through, which is where the landing
    /// commit is when the copy itself never fetched it. A caller that goes on to
    /// *read* that commit has to ask the same way this did, or it reads a landing
    /// this answer just established as one no repository holds.
    pub lent: Option<PathBuf>,
    /// The stream that recorded this branch's change request being opened — the
    /// newest one, where several did — which is where a landing discovered after that
    /// publication ended is recorded, so the next read finds it as a recorded landing.
    pub change_stream: Option<String>,
    /// Every copy of this identity's work that git would not read, and what it said
    /// about each.
    ///
    /// The landing beside them was decided from the copies that *did* answer, which
    /// is the point: a caller acting on it has the answer and the gap both, and can
    /// say which. A caller that sequences a release against this decides for itself
    /// whether an undecided answer beside a torn clone is one to act on.
    pub unreadable: Vec<String>,
}

pub(crate) fn landing_of(
    registry: &Registry,
    reference: &str,
    hosting: Option<&dyn Hosting>,
) -> Result<LandingOf> {
    landing_of_within(registry, reference, None, hosting)
}

/// The landing of one reference, narrowed to the repository a caller named.
///
/// [`landing_of`] is this with no repository, which is what every caller that has
/// only a reference asks. The narrowed form exists because one branch name can belong
/// to two identities, and a caller that knows which one it means should not be refused
/// for an ambiguity it has already resolved.
pub(crate) fn landing_of_within(
    registry: &Registry,
    reference: &str,
    repo: Option<&str>,
    hosting: Option<&dyn Hosting>,
) -> Result<LandingOf> {
    landing_of_within_observed(registry, reference, repo, hosting, None)
}

pub(crate) fn landing_of_within_observed(
    registry: &Registry,
    reference: &str,
    repo: Option<&str>,
    hosting: Option<&dyn Hosting>,
    observing: Option<&crate::stream::Stream>,
) -> Result<LandingOf> {
    landing_asking(
        registry,
        reference,
        repo,
        Asking {
            late_merge: hosting,
            attesting: hosting,
        },
        observing,
    )
}

/// The landing of one reference, asking a host only whether a change request no stream
/// here records landed — never about a late merge, which is a record this host writes.
///
/// What `release acknowledge` asks: it records what a *person* says carries a landing,
/// against the landing already on the record or the one the repository's host attests.
pub(crate) fn landing_attested(
    registry: &Registry,
    reference: &str,
    hosting: &dyn Hosting,
) -> Result<LandingOf> {
    landing_asking(
        registry,
        reference,
        None,
        Asking {
            late_merge: None,
            attesting: Some(hosting),
        },
        None,
    )
}

/// Which questions a landing read may put to a host, each `None` where it puts none.
struct Asking<'h> {
    /// Whether a change request a `checks-unsettled` close stopped watching has merged.
    late_merge: Option<&'h dyn Hosting>,
    /// Whether a change request no stream here records merged into its base.
    attesting: Option<&'h dyn Hosting>,
}

fn landing_asking(
    registry: &Registry,
    reference: &str,
    repo: Option<&str>,
    asking: Asking<'_>,
    observing: Option<&crate::stream::Stream>,
) -> Result<LandingOf> {
    // Resolved before anything is searched, so a repository this host does not know is
    // refused as the unregistered repository it is rather than silently widening the
    // question to every identity there is.
    let scope = repo
        .map(|repo| store::resolve(registry, repo).map(|resolution| resolution.key))
        .transpose()?;
    workspace::listed_once(|| {
        let streams = spike_streams(registry, &[reference], scope.as_deref())?;
        landing_among(
            &mut Grounds::new(registry, &streams),
            reference,
            scope.as_deref(),
            asking,
            observing,
        )
    })
}

/// Spike: the streams that can answer for `references`, under the design asked for.
///
/// The narrowed designs hold for a reference that names a branch, or a session and so its
/// branch. A URL or a commit can be answered by any stream, so either is given every one.
fn spike_streams(
    registry: &Registry,
    references: &[&str],
    scope: Option<&str>,
) -> Result<Vec<Recorded>> {
    use crate::spike::Design;
    let design = crate::spike::design();
    crate::spike::within("streams", || {
        let every = || recorded_streams_remembered(&mut Vec::new()).map(|(streams, ..)| streams);
        match design {
            Design::Today => return recorded_streams(&mut Vec::new()),
            Design::Remembered | Design::RememberedSet => return every(),
            Design::Indexed | Design::Kept => {}
        }
        let sessions = workspace::all_shared()?;
        let mut wanted = BTreeSet::new();
        for reference in references {
            if reference.contains("://")
                || (reference.len() >= 7 && reference.chars().all(|c| c.is_ascii_hexdigit()))
            {
                return every();
            }
            match sessions.iter().find(|record| *record.token == **reference) {
                Some(record) => {
                    wanted.insert((record.identity.clone(), record.branch.to_string()));
                }
                None => wanted.extend(
                    identities(registry, scope)
                        .into_iter()
                        .map(|identity| (identity, (*reference).to_owned())),
                ),
            }
        }
        match design {
            Design::Indexed => recorded_streams_about(Some(&wanted), &sessions),
            _ => streams_kept_about(&wanted, &sessions),
        }
    })
}

/// The landing of each reference, every one narrowed to the one repository named.
///
/// What [`crate::landing_statuses`] answers. The registry is the caller's one load,
/// the repository is resolved once — the spelling named, and the identity it belongs
/// to, each once however many references ask for it ([`store::resolving_once`]) — the
/// streams are read once, and what every
/// reference of the identity is judged against — the rules' trailers, the base, the
/// sessions on record and the store every copy borrows — is read once
/// ([`Grounds`]); each reference is then decided by the same [`landing_among`] a
/// read of that reference alone runs. A refusal that is about one reference is that
/// reference's answer, never the batch's: the batch refuses only for what every one
/// of its references would have been refused for — a repository nobody registered,
/// or a state root with no location.
pub(crate) fn landings_within(
    registry: &Registry,
    references: &[&str],
    repo: &str,
) -> Result<Vec<Result<Landed>>> {
    store::resolving_once(registry, || {
        let scope = store::resolve(registry, repo)?.key;
        workspace::listed_once(|| {
            let streams = spike_streams(registry, references, Some(&scope))?;
            let mut grounds = Grounds::new(registry, &streams);
            Ok(crate::spike::within("landings:decide", || {
                landings_among(&mut grounds, references, &scope)
            }))
        })
    })
}

fn landings_among(
    grounds: &mut Grounds<'_>,
    references: &[&str],
    scope: &str,
) -> Vec<Result<Landed>> {
    references
        .iter()
        .map(|reference| {
            landing_among(
                grounds,
                reference,
                Some(scope),
                Asking {
                    late_merge: None,
                    attesting: None,
                },
                None,
            )
            .map(|landing| landing.landed)
        })
        .collect()
}

/// What one landing read takes from this host's state before it asks about any one
/// piece of work, read at most once however many pieces it is asked about.
///
/// A read of one reference builds these fresh, so it reads its own state; a read of
/// several shares them. The session records it holds are also the ones the newest
/// record of the work is chosen from, so one read reads them once. Nothing that
/// failed is kept: the next reference asks again and meets the same refusal its own
/// read would have met.
struct Grounds<'r> {
    registry: &'r Registry,
    streams: &'r [Recorded],
    /// Each identity's ground, keyed by the identity, once one reference reached it.
    identities: std::collections::BTreeMap<String, Ground>,
}

/// What every reference of one identity is judged against.
struct Ground {
    resolution: Resolution,
    trailers: provenance::Trailers,
    base: Ref,
    /// The one reading of this host's records for the whole answer: which copies hold
    /// the branch is decided from it, and so is which run a copy git will not read
    /// belonged to.
    sessions: std::sync::Arc<Vec<workspace::Record>>,
    /// The store every copy is asked through, read once: it is the checkout every
    /// publication fast-forwards, so a landing's evidence is in it whether or not the
    /// copy holding the branch has fetched since.
    lent: Option<PathBuf>,
}

impl<'r> Grounds<'r> {
    fn new(registry: &'r Registry, streams: &'r [Recorded]) -> Self {
        Grounds {
            registry,
            streams,
            identities: std::collections::BTreeMap::new(),
        }
    }

    fn of(&mut self, identity: &str) -> Result<&Ground> {
        if !self.identities.contains_key(identity) {
            let resolution = store::resolve(self.registry, identity)?;
            let (file, _) = policy::load(self.registry)?;
            let trailers = provenance::from_rules(&file);
            let base = Ref::from_git(git::default_branch(&resolution.publication, "origin")?);
            // A listing this host cannot read refuses here rather than turning into a
            // finding that says nobody owns the torn clone.
            let sessions = match crate::spike::design() {
                crate::spike::Design::Today => std::sync::Arc::new(workspace::all()?),
                _ => workspace::all_shared()?,
            };
            let lent = git::objects_dir(&resolution.publication).ok();
            self.identities.insert(
                identity.to_owned(),
                Ground {
                    resolution,
                    trailers,
                    base,
                    sessions,
                    lent,
                },
            );
        }
        Ok(&self.identities[identity])
    }
}

fn landing_among(
    grounds: &mut Grounds<'_>,
    reference: &str,
    within: Option<&str>,
    asking: Asking<'_>,
    observing: Option<&crate::stream::Stream>,
) -> Result<LandingOf> {
    let hosting = asking.late_merge;
    let registry = grounds.registry;
    let streams = grounds.streams;
    // Kept apart from the stream notes: what this hands its caller is the list of
    // *copies* git would not read, and a caller deciding whether an undecided landing
    // is safe to act on is asking about those and nothing else.
    let mut unreadable = Vec::new();
    let Resolved { work, attested, .. } = resolve(
        registry,
        reference,
        streams,
        within,
        asking.attesting,
        &mut unreadable,
    )?;
    let _reads = crate::checkout_reads::identity(&work.identity)?;
    let Ground {
        resolution,
        trailers,
        base,
        sessions,
        lent,
    } = grounds.of(&work.identity)?;
    let holders = holders_of(registry, resolution, &work.branch, sessions)?;
    let of_the_work = sessions
        .iter()
        .filter(|record| record.identity == work.identity && record.branch == work.branch)
        .cloned()
        .collect();
    let answering = answering_among(&work, of_the_work);
    let held_by = answering
        .session
        .as_ref()
        .map(|record| record.token.to_string());
    let mut told = from_streams(streams, &work, held_by.as_deref());
    let change_stream = told.change_stream.clone();
    let carrying = carrying(&holders, &answering.superseded);
    let base = own_base(resolution, base.clone(), &answering, &carrying);
    hold_landing_to_base(&mut told, &resolution.publication, &base);
    // Before the tiers are asked, because a landing it records is one tier 1 then
    // answers from — which is what puts a late merge into *this* read rather than
    // into the next one. It takes no host where the caller has none to give.
    if let Some(hosting) = hosting {
        reconcile_late_merge(registry, &work, &mut told, &carrying, hosting, observing);
    }
    let (judged, unread) = judge(
        &carrying,
        &Judging {
            resolution,
            lent: lent.as_deref(),
            base: &base,
            work: &work,
            recorded: &told.recorded,
            trailers,
            sessions,
        },
    );
    unreadable.extend(unread);
    let carrier = carrier_of(&judged);
    let retired = retired_now(streams, &work, &holders).and_then(|report| {
        let session = answering
            .session
            .as_ref()
            .map(|record| record.token.to_string());
        let on_base = landed_on_base(
            resolution,
            &base,
            streams,
            &work,
            session.as_deref(),
            report.proof.as_ref(),
        );
        report.landed(on_base)
    });
    // A retired branch has no copy left to read its landing commit out of, and the one
    // repository that holds that commit is the checkout every publication
    // fast-forwards — so that is the copy that answers for it.
    let decided = carrier.map(|(_, _, verdict)| verdict.clone());
    let carrier = match (carrier, &retired, &attested) {
        (Some((repo, _, _)), _, _) => Some(repo.clone()),
        (None, Some(_), _) | (None, None, Some(_)) => Some(resolution.publication.clone()),
        (None, None, None) => None,
    };
    let decided = decided.or(retired);
    let decided = match &attested {
        Some(attested) => Some(attested.over(decided)),
        None => decided,
    };
    Ok(LandingOf {
        reference: reference.to_owned(),
        identity: work.identity.clone(),
        branch: work.branch.clone(),
        // A chain this host cannot follow says nothing about the branch, and the
        // caller that reads this compares a *release* against the landing it names —
        // so an answer from whichever record still read would sequence an upgrade
        // behind a release of work that may never have landed.
        landed: match answering.broken.is_some() {
            true => Landed::Unknown,
            false => decided.unwrap_or(Landed::Unknown),
        },
        carrier,
        lent: lent.clone(),
        change_stream,
        unreadable,
    })
}

/// One piece of work's report.
///
/// Read through the same per-invocation memo `recoverable` reads through, because it
/// asks the same questions the same way: the landing decision is
/// [`landed::decide`] either way, and this one puts it to every copy of the branch
/// it can find. What the memo removes is the repetition, not a question — a read
/// whose arguments, directory and environment match one already made inside this
/// call is answered from that one, and anything that is not a read empties it.
pub fn run(registry: &Registry, reference: &str, hosting: &dyn Hosting) -> Result<Report> {
    git::memoized(|| workspace::listed_once(|| reported(registry, reference, None, hosting)))
}

/// The next step `onevcs status` (`work_status`) names for `branch` of `identity`, decided from what
/// this host holds and asking the code host nothing — what a publication that could
/// not read its host after its push tells its operator to run, through the very
/// decision `work_status` makes, so the two cannot name different verbs.
pub(crate) fn next_without_the_host(
    registry: &Registry,
    identity: &str,
    branch: &str,
) -> Result<NextReport> {
    /// A host that is never asked: the reason it gives is the section's answer.
    struct Unasked;
    impl Hosting for Unasked {
        fn for_repo(&self, _slug: &str) -> Result<Box<dyn crate::host::RemoteHost>> {
            Err(crate::error::invalid(
                "the host was not asked, because it had just not answered the publication"
                    .to_owned(),
            ))
        }
    }
    git::memoized(|| reported(registry, branch, Some(identity), &Unasked)).map(|report| report.next)
}

fn reported(
    registry: &Registry,
    reference: &str,
    within: Option<&str>,
    hosting: &dyn Hosting,
) -> Result<Report> {
    let mut notes = Vec::new();
    let streams = match crate::spike::design() {
        crate::spike::Design::Today => {
            crate::spike::within("streams", || recorded_streams(&mut notes))?
        }
        _ => spike_streams(registry, &[reference], within)?,
    };
    let Resolved {
        work,
        kind,
        attested,
    } = resolve(
        registry,
        reference,
        &streams,
        within,
        Some(hosting),
        &mut notes,
    )?;

    let resolution = store::resolve(registry, &work.identity)?;
    let _reads = crate::checkout_reads::identity(&resolution.key)?;
    let (file, source) = policy::load(registry)?;
    let trailers = provenance::from_rules(&file);
    let normalized = store::normalize(&resolution.identity.origin);
    let resolved = policy::resolve(&file, &source, &normalized, &resolution.publication)?;
    // Named by git itself, off the remote's own advertised head, so it is a branch
    // name git's parser has already accepted.
    let base = Ref::from_git(git::default_branch(&resolution.publication, "origin")?);

    // The one reading of this host's records for the whole answer: which copies hold
    // the branch is decided from it, and so is which run a copy git will not read
    // belonged to. A listing this host cannot read refuses here rather than turning
    // into a finding that says nobody owns the torn clone.
    let sessions = workspace::all()?;
    let holders = holders_of(registry, &resolution, &work.branch, &sessions)?;
    // The store every copy is asked through, read once: it is the checkout every
    // publication fast-forwards, so a landing's evidence is in it whether or not the
    // copy holding the branch has fetched since.
    let lent = git::objects_dir(&resolution.publication).ok();
    let answering = answering(&work)?;
    let session = answering.session.clone().map(|record| SessionReport {
        token: record.token.clone(),
        state: record.state,
        liveness: SessionHolder::from(record.clone()).liveness,
        base: record.base.clone(),
        clone: record.clone.clone(),
        worktree: record.worktree.clone(),
    });

    let held_by = session.as_ref().map(|session| session.token.to_string());
    let mut told = from_streams(&streams, &work, held_by.as_deref());
    let carrying = carrying(&holders, &answering.superseded);
    let base = own_base(&resolution, base, &answering, &carrying);
    hold_landing_to_base(&mut told, &resolution.publication, &base);
    // Before the tiers, so a merge the host performed after this host stopped
    // watching is decided *in* this read: it becomes a recorded landing, the word
    // below is the word a record fixes, and the next step is recomputed from it.
    reconcile_late_merge(registry, &work, &mut told, &carrying, hosting, None);
    let change_url = told
        .change_url
        .clone()
        .or_else(|| attested.as_ref().map(|attested| attested.url.to_string()));
    let draft = told.draft.clone();
    let described = told.described.clone();
    let on_origin = told.on_origin.clone();
    let asked_the_host_to_land = told.asked_the_host_to_land;
    let merge_path = told.merge_path.clone();

    let (judged, unread) = judge(
        &carrying,
        &Judging {
            resolution: &resolution,
            lent: lent.as_deref(),
            base: &base,
            work: &work,
            recorded: &told.recorded,
            trailers: &trailers,
            sessions: &sessions,
        },
    );
    notes.extend(unread);
    let carrier = carrier_of(&judged);
    let retired = retired_now(&streams, &work, &holders);

    let mut ahead = None;
    let mut branch_provenance = None;
    let mut change_base = None;
    let mut stack_base = None;
    // Absent is its own answer: nothing this identity keeps work in holds the branch,
    // so nothing here has seen the history that would decide it.
    let mut verdict = None;
    if let Some((repo, compared, decided)) = carrier {
        let repo = git::Asked::borrowing(repo, lent.as_deref());
        ahead = Some(git::log_messages(repo, compared, &work.branch)?.len());
        branch_provenance = Some(judge_provenance(repo, compared, &work.branch, &trailers)?);
        // Read back out of a commit the repository carries, so it is input: a value
        // that is not a branch name is no change base, and the branch-keyed verbs
        // refuse one by name where they are the ones about to act on it.
        change_base = provenance::recorded_change_base(repo, compared, &work.branch, &trailers)?
            .and_then(|recorded| Ref::try_from(recorded).ok());
        if crate::stack_base::is_stack_base(&work.branch) {
            let parents =
                provenance::stack_parents(repo, compared, &work.branch, &base, &trailers)?;
            stack_base = Some(StackBaseReport {
                parents: parents
                    .into_iter()
                    .map(|merge| StackParent {
                        branch: merge.branch.into(),
                        head: merge.head,
                    })
                    .collect(),
            });
        }
        verdict = Some(decided.clone());
    }
    // A branch nothing holds any more has no copy to decide it from, and one retired
    // as holding nothing beyond its base is answered by the proof it was retired on.
    if verdict.is_none() {
        verdict = retired.as_ref().and_then(|report| {
            let session = answering
                .session
                .as_ref()
                .map(|record| record.token.to_string());
            report.landed(landed_on_base(
                &resolution,
                &base,
                &streams,
                &work,
                session.as_deref(),
                report.proof.as_ref(),
            ))
        });
    }
    // A change request no stream here records is answered by what its host attests,
    // wherever nothing here found the landing itself.
    if let Some(attested) = &attested {
        verdict = Some(attested.over(verdict));
    }
    // …and a chain of retries this host cannot follow overrides whatever a copy of
    // the branch said. Undecidable rather than decided, in both directions: a `no`
    // here is a paste-ready publication under work that may already have landed, and
    // a `yes` is work nobody published being reported as finished. The note is what
    // an operator repairs.
    if let Some(why) = &answering.broken {
        notes.push(format!(
            "{why}. What became of {branch:?} is therefore not decided from any of them",
            branch = work.branch,
        ));
        verdict = Some(Landed::Unknown);
    }

    let host = crate::spike::within("status:host", || Ok::<_, Error>(match &answering.session {
        // Work a session holds is asked about *that session's* change request — the
        // one `publish` would open or adopt for it and `change show` answers, into
        // the base `publish` resolves — through the one computation all of them make.
        // A stacked session is where a second derivation shows: its publication
        // targets the branch below until the root carries the change below, and a
        // base read off the branch's own history or off the root would ask the host
        // about a change request nobody opened and report the host holding nothing,
        // for a draft the session is holding open right now.
        //
        // The read-side form, from the clone's own refs: this is a read, and a read
        // that fetched would move the copy's view of the base under every later
        // read of it — a landing that was undecidable from a copy that had not seen
        // the base move became decided, from `status` having looked. `change show`
        // makes the same resolution over refs its own fetch refreshed, so the two
        // name one change request wherever the clone has seen what the host has.
        Some(record) => match publish::standing_target(record) {
            Ok(target) => ask_the_host(&resolution.key, &work.branch, target.base(), hosting),
            // Where the session's own target cannot be resolved, the host is not
            // asked about some other one: that is the answer this section has, said
            // in the place the host's own refusals are said.
            Err(error) => HostAnswer::Unasked {
                because: format!(
                    "the base session {token} publishes into could not be resolved, so the \
                     host was not asked about its change request: {error}",
                    token = record.token,
                ),
            },
        },
        None => {
            let target = change_base.clone().unwrap_or_else(|| base.clone());
            ask_the_host(&resolution.key, &work.branch, &target, hosting)
        }
    }))?;
    let state = landing(
        verdict.as_ref(),
        ahead,
        host.said(),
        match (change_url.is_some(), asked_the_host_to_land) {
            (false, _) => Proposed::Never,
            (true, false) => Proposed::Opened,
            (true, true) => Proposed::OpenedAndAskedToLand,
        },
    );
    let (open, held_as_draft, checks) = host.into_parts();
    let change_url = open.or(change_url);

    let landed = verdict.unwrap_or(Landed::Unknown);
    let next = next_step(&Advance {
        resolution: &resolution,
        work: &work,
        base: &base,
        state,
        landed: &landed,
        change_url: change_url.as_deref(),
        session: session.as_ref(),
        provenance: branch_provenance,
        nobody_has_it: holders.is_empty(),
        stack_base: stack_base.as_ref(),
    });

    Ok(Report {
        version: ReportVersion::current(),
        reference: Reference {
            given: reference.to_owned(),
            kind,
        },
        identity: IdentityReport {
            key: resolution.key.clone(),
            publication_checkout: resolution.publication.clone(),
            approvals: resolved.policy.approvals,
        },
        session,
        branch: BranchReport {
            name: work.branch.clone(),
            base,
            change_base,
            holders,
            ahead,
            provenance: branch_provenance,
            on_origin,
            stack_base,
        },
        publication: PublicationReport {
            state,
            landed,
            change_url,
            draft,
            held_as_draft,
            described,
            merge_policy: resolved.policy.publication,
        },
        retired,
        checks,
        merge_path,
        next,
        notes,
    })
}

/// What the host said about a change request from this branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OnTheHost {
    /// It could not be asked, so it has said nothing — which is not the same as
    /// saying there is nothing.
    Unasked,
    /// It answered, and holds no open change request from this branch.
    NothingOpen,
    /// It answered, and holds one open.
    Open,
}

/// What this host recorded about ever proposing the work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Proposed {
    /// Nothing here opened a change request for it.
    Never,
    /// One was opened, and nothing asked the host to land it.
    Opened,
    /// One was opened, and the host was asked to land it once its checks pass.
    OpenedAndAskedToLand,
}

/// The publication word a landing answer *fixes*, where it fixes one.
///
/// The two answers a record decided each name their word outright, and nothing about
/// the host or how far the branch is ahead can move it. The two the content
/// comparison gives fix none: which of the remaining words applies is decided by the
/// host, by what this host recorded about ever proposing the work, and by whether the
/// branch is its own base.
///
/// One function, read from both ends — [`landing`] writes the word from it and the
/// report's own readback refuses a document whose word it does not match — so the two
/// cannot come apart.
fn fixed_word(landed: &Landed) -> Option<Landing> {
    match landed {
        Landed::Yes { .. } => Some(Landing::Landed),
        Landed::InPart { .. } => Some(Landing::LandedInPart),
        Landed::No | Landed::Unknown => None,
    }
}

/// The landing answer in the one word a rendering prints it as.
fn spell_landed(landed: &Landed) -> &'static str {
    match landed {
        Landed::Yes { .. } => "yes",
        Landed::InPart { .. } => "in part",
        Landed::No => "no",
        Landed::Unknown => "unknown",
    }
}

/// Which of the nine states the work is in.
///
/// History first, deliberately: what the base's own history records about this
/// branch stays true whatever the host says and whoever merged it, and it is the
/// answer a planner got wrong by consulting the absence of an open change request
/// instead. The host is asked only where history could not decide — which is the
/// same order [`landed::decide`] answers in, so the word this reports and the
/// evidence beside it are one decision rather than two.
fn landing(
    verdict: Option<&Landed>,
    ahead: Option<usize>,
    host: OnTheHost,
    proposed: Proposed,
) -> Landing {
    // An answer a record decided is the word whatever else is true of the branch,
    // including a branch that is now its own base: `NothingToPublish` beside a
    // landing would be a report this build writes and its own reader refuses.
    if let Some(word) = verdict.and_then(fixed_word) {
        return word;
    }
    match verdict {
        // A branch that is the base has nothing to publish, which is the narrower
        // and more useful of the two things true of it.
        Some(Landed::Unknown) if ahead == Some(0) => return Landing::NothingToPublish,
        Some(Landed::Unknown) => return Landing::MaybeLanded,
        // Nothing holds the branch, or the base does not carry what it changed: the
        // host and this host's own record are what is left to say where it got to.
        // The two a record decided answered above.
        Some(Landed::Yes { .. } | Landed::InPart { .. } | Landed::No) | None => {}
    }
    match (host, proposed) {
        (OnTheHost::Open, Proposed::OpenedAndAskedToLand) => Landing::Queued,
        (OnTheHost::Open, _) => Landing::Open,
        (_, Proposed::Never) => Landing::Unpublished,
        // A change request was opened once. Whether it is still open is the host's
        // to say, and a host that would not say has not said it was closed.
        (OnTheHost::NothingOpen, _) => Landing::Closed,
        (OnTheHost::Unasked, _) => Landing::Published,
    }
}

/// What the host says, and — where it says nothing — why.
enum HostAnswer {
    /// No host answers for this identity, or the one that does could not be asked.
    /// It has therefore said nothing at all — including nothing about there being
    /// no change request.
    Unasked {
        /// What the host, the credential, or `gh` itself said.
        because: String,
    },
    /// It answered, and holds no open change request from this branch.
    NothingOpen,
    /// It holds one open, and this is what it says about that change's checks —
    /// which a credential may be allowed to see less of than the change itself.
    Open {
        /// Where a human reads it.
        url: String,
        /// Whether it is holding the change as a draft, where it would say.
        draft: Option<bool>,
        /// Its checks, or why they could not be read.
        checks: ChecksReport,
    },
}

impl HostAnswer {
    /// What the host said, for the one decision that reads it.
    fn said(&self) -> OnTheHost {
        match self {
            HostAnswer::Unasked { .. } => OnTheHost::Unasked,
            HostAnswer::NothingOpen => OnTheHost::NothingOpen,
            HostAnswer::Open { .. } => OnTheHost::Open,
        }
    }

    /// The change request it holds open, whether it holds it as a draft, and the
    /// section the report prints.
    fn into_parts(self) -> (Option<String>, Option<bool>, ChecksReport) {
        let reported = || ChecksReport::Reported {
            checks: Vec::new(),
            sources: Vec::new(),
        };
        match self {
            HostAnswer::Unasked { because } => (None, None, ChecksReport::Unavailable { because }),
            HostAnswer::NothingOpen => (None, None, reported()),
            HostAnswer::Open { url, draft, checks } => (Some(url), draft, checks),
        }
    }
}

/// Ask the host what the change request is doing, never failing over the answer.
///
/// Two calls, and each failure is captured rather than raised: an unauthenticated
/// or unreachable host is a section of this report that is unavailable, not a
/// command that produces nothing. A local identity has no host at all, which is
/// the same shape of gap and says so in the same place.
fn ask_the_host(identity: &str, branch: &str, base: &str, hosting: &dyn Hosting) -> HostAnswer {
    let unasked = |because: String| HostAnswer::Unasked { because };
    let Some(slug) = gh::slug(identity) else {
        return unasked(format!(
            "identity {identity:?} is not a {} repository, so no host answers for it",
            gh::HOST
        ));
    };
    let _about = crate::usage::about(identity, Some(branch));
    let host = match hosting.for_repo(&slug) {
        Ok(host) => host,
        Err(error) => return unasked(error.to_string()),
    };
    let open = match host.find_changes(branch, base) {
        Ok(changes) => changes.into_iter().next(),
        Err(error) => return unasked(error.to_string()),
    };
    let Some(change) = open else {
        return HostAnswer::NothingOpen;
    };
    let url = change.url.to_string();
    // Captured rather than raised, like everything else the host says here: a host
    // that will not say whether it holds the change as a draft — one written before
    // drafts, or one that answered without the field — leaves that line out rather
    // than answering `false` for it.
    let draft = host.is_draft(&change).ok();
    let checks = match host.change_checks(&change) {
        Ok(answer) => ChecksReport::Reported {
            checks: answer
                .checks
                .into_iter()
                .map(|check| CheckReport {
                    state: check.state(),
                    name: check.name,
                    status: check.status,
                    conclusion: check.conclusion,
                    required: check.required,
                })
                .collect(),
            sources: answer.sources.into_iter().collect(),
        },
        // The change request is open — that much the host did say — and only what
        // its checks are doing is missing.
        Err(error) => ChecksReport::Unavailable {
            because: error.to_string(),
        },
    };
    HostAnswer::Open { url, draft, checks }
}

/// Everything the next step is decided from.
///
/// One value rather than eight arguments, because every one of them is read by the
/// same one decision and a caller that passed two of them in the wrong order would
/// produce a report that reads perfectly.
#[derive(Clone, Copy)]
struct Advance<'a> {
    resolution: &'a Resolution,
    work: &'a Work,
    base: &'a str,
    state: Landing,
    landed: &'a Landed,
    change_url: Option<&'a str>,
    session: Option<&'a SessionReport>,
    provenance: Option<BranchProvenance>,
    nobody_has_it: bool,
    stack_base: Option<&'a StackBaseReport>,
}

/// The command that advances this work, or why none applies.
///
/// The three answers `recoverable` could only give by staying silent are here as
/// sentences: the change landed, a live session still holds the branch, or the work
/// is preserved and unpublished and this is the verb that lands it.
fn next_step(seen: &Advance<'_>) -> NextReport {
    let Advance {
        resolution,
        work,
        base,
        state,
        landed,
        change_url,
        session,
        provenance,
        nobody_has_it,
        stack_base,
    } = *seen;
    let says = |because: String| NextReport {
        command: None,
        because,
    };
    // Before every state, because none of them is about a stack base: it is drafted
    // against and never landed, each parent lands through its own change request, and
    // a landing verb here would publish every parent's work as one change.
    if let Some(stack_base) = stack_base {
        let parents = stack_base
            .parents
            .iter()
            .map(|parent| format!("{}@{}", parent.branch, parent.head.0))
            .collect::<Vec<_>>();
        return says(format!(
            "branch {branch:?} is a stack base: it merges {parents} onto {base} for the changes \
             drafted against it, and is never landed itself — each parent lands through its own \
             change request. `onevcs stack-base` advances it",
            branch = work.branch,
            parents = guidance::listed(&parents),
        ));
    }
    let change = change_url.unwrap_or("the change request");
    match state {
        Landing::Landed => says(format!(
            "the work landed: {evidence} says branch {branch:?} reached {base}. Nothing advances \
             it",
            branch = work.branch,
            evidence = landed.tier(),
        )),
        Landing::MaybeLanded => says(format!(
            "nothing records that branch {branch:?} reached {base}: no landing, no change \
             request's number in the base's history, and no landing trailer. {base} does already \
             carry everything it changed, which is what a landing nobody recorded looks like — \
             and also what somebody else making the same change looks like. Read it with `{diff}` \
             before publishing it",
            branch = work.branch,
            diff = guidance::command([
                "git",
                "-C",
                &resolution.publication.to_string_lossy(),
                "diff",
                "--stat",
                &format!("{base}...{branch}", branch = work.branch),
            ]),
        )),
        Landing::NothingToPublish => says(format!(
            "branch {branch:?} has nothing {base} does not already carry, so there is nothing to \
             publish",
            branch = work.branch,
        )),
        Landing::Queued => says(format!(
            "the host has queued the merge of {change} and lands it once its required checks pass"
        )),
        Landing::Open => says(format!(
            "{change} is open on the host and lands when what its policy waits for — review, or \
             the host's required checks — is done"
        )),
        Landing::Published => says(format!(
            "{change} was opened for this branch, and the host could not be asked what became of \
             it; the checks section says why"
        )),
        Landing::LandedInPart | Landing::Closed | Landing::Unpublished => {
            if nobody_has_it {
                return says(format!(
                    "no checkout or run clone of identity {key:?} holds branch {branch:?}, so there \
                     is nothing here to publish. `onevcs import` makes a branch reachable again",
                    key = resolution.key,
                    branch = work.branch,
                ));
            }
            // Open rather than *live*: an open session still holds the branch
            // whether or not the process that opened it is there, and publishing
            // that session is what lands it either way. Whose it is — and whether
            // anybody is still in it — is the session section's answer, which is
            // why liveness is reported beside this rather than folded into it.
            if let Some(session) = session.filter(|session| session.state == Lifecycle::Open) {
                return NextReport {
                    command: Some(guidance::command(["onevcs", "publish", &session.token])),
                    because: format!(
                        "session {token} is open and still holds branch {branch:?} (its owner is \
                         {liveness}), so this is not preserved work: publishing the session is \
                         what lands it",
                        token = session.token,
                        branch = work.branch,
                        liveness = session.liveness.as_str(),
                    ),
                };
            }
            let interrupted = provenance == Some(BranchProvenance::IncompleteUnattested);
            let verb = if interrupted {
                crate::branch::Verb::Recover
            } else {
                crate::branch::Verb::PublishBranch
            };
            NextReport {
                command: Some(verb.command(&work.branch, &resolution.publication)),
                because: if interrupted {
                    format!(
                        "branch {branch:?} is preserved and unpublished, and carries an unattested \
                         incomplete marker: only `recover` may publish it, because publishing it \
                         means attesting that verification cleared the step that stopped",
                        branch = work.branch,
                    )
                } else if let Landed::InPart { evidence, unlanded } = landed {
                    // The one row whose landing and whose work are both real. Naming
                    // the landing is what keeps this from reading as "nothing here
                    // ever published": part of it did, and the commit that says so
                    // is on the base.
                    format!(
                        "branch {branch:?} landed in part: {tier} ({commit}) says work of it \
                         reached {base}, and it has {unlanded} commit(s) since that the landing \
                         does not carry",
                        branch = work.branch,
                        tier = landed.tier(),
                        commit = evidence.commit(),
                    )
                } else {
                    format!(
                        "branch {branch:?} is preserved and unpublished: it has commits {base} does \
                         not carry, and no session holds it",
                        branch = work.branch,
                    )
                },
            }
        }
    }
}

/// Which of the three provenance answers a branch's history gives.
///
/// A marker under a prefix this host cannot read is an incomplete step whatever
/// wrote it, for the reason `recoverable` reports one: nothing recognizes it, so
/// nothing else would refuse it.
fn judge_provenance<'a>(
    repo: impl Into<git::Asked<'a>>,
    compared: &str,
    branch: &str,
    trailers: &provenance::Trailers,
) -> Result<BranchProvenance> {
    let repo = repo.into();
    if !provenance::unrecognized(repo, compared, branch, trailers)?.is_empty()
        || !provenance::unattested(repo, compared, branch, trailers)?.is_empty()
    {
        return Ok(BranchProvenance::IncompleteUnattested);
    }
    Ok(
        match provenance::provenance_of(repo, compared, branch, trailers)? {
            Provenance::IncompleteStep => BranchProvenance::IncompleteAttested,
            Provenance::Complete => BranchProvenance::Complete,
        },
    )
}

fn holders_of(
    registry: &Registry,
    resolution: &Resolution,
    branch: &str,
    sessions: &[workspace::Record],
) -> Result<Vec<Holder>> {
    let mut holders = Vec::new();
    let _reads = crate::checkout_reads::identity(&resolution.key)?;
    for path in workspace::checkouts_of(registry, resolution)? {
        if !git::is_repo(&path) || !git::branch_exists(&path, branch) {
            continue;
        }
        let kind = if path == resolution.publication {
            HolderKind::PublicationCheckout
        } else if registry
            .checkouts
            .values()
            .any(|checkout| checkout.path == path)
        {
            HolderKind::RegisteredCheckout
        } else {
            HolderKind::RunClone
        };
        let session = sessions
            .iter()
            .find(|record| record.clone == path)
            .map(|record| record.token.clone());
        holders.push(Holder {
            path,
            kind,
            session,
        });
    }
    Ok(holders)
}

/// What one session's event stream recorded about the work it was written for.
///
/// The stream is what `onevcs` knows it did, and it is the only durable link from a
/// change request's URL back to the branch that opened it: the URL is the host's
/// name for the change, and nothing on the branch carries it.
#[derive(Clone)]
pub(crate) struct Recorded {
    token: String,
    identity: Option<String>,
    branch: Option<String>,
    /// What this stream recorded that proves something about one identity's work —
    /// the change request it opened and the landing it saw — kept apart by whose each
    /// record is.
    ///
    /// Scoped per event rather than per stream, because a branch-keyed verb wrote one
    /// stream per branch *name* before it labelled its events: every repository that
    /// published `nick/x` wrote into the same `publish-branch-nick-x`, and a reader
    /// taking the newest `change-opened` across it read another repository's change
    /// request as its own. An event nobody's scope admits — a push, a fetch or a gate
    /// run that carries no identity and names no change request — proves nothing for
    /// anybody, and is not kept here at all.
    proofs: std::collections::BTreeMap<Scope, Proofs>,
    /// The reason the newest `change-drafted` on this stream gave for opening the
    /// change request as a draft.
    draft: Option<Stamped<StandingDraft>>,
    /// When the newest `draft-lifted` on this stream took a change out of its draft.
    ///
    /// A moment rather than a value, and a field of its own rather than an absence in
    /// [`draft`](Recorded::draft): the lift carries no reason — the publication that
    /// performs one is the one that carries none — and it is routinely on a *different*
    /// stream from the draft it answers, so it has to be orderable against it rather
    /// than able only to clear the record it shares.
    lifted: Option<Stamp>,
    /// The newest `change-described` on this stream: the one write to the change
    /// request's prose after it was opened, which nothing but the stream records.
    described: Option<Stamped<DescribedReport>>,
    /// The newest `branch-preserved` on this stream that put a branch on its origin:
    /// which branch, where it went, and the commit the origin carries it at.
    ///
    /// Carrying the branch rather than relying on
    /// [`branch`](Recorded::branch) — the *first* branch any event of the stream named
    /// — because a session's stream records its own branch and nothing else, and a
    /// reader that assumed the two were one would answer for a name this record never
    /// preserved. The preservation that found no origin records no value here: there is
    /// nowhere the branch is, which is the same answer as never having preserved it.
    on_origin: Option<Stamped<PreservedRecord>>,
    asked_the_host_to_land: bool,
    merge_path: Option<Stamped<MergePathReport>>,
    /// Every `branch-superseded` this stream recorded.
    superseded: Vec<Stamped<crate::retire::SupersessionRecord>>,
    /// The newest `branch-retired` this stream recorded.
    retired: Option<Stamped<crate::retire::RetiredRecord>>,
    /// Whether some of the stream could not be read — the file, or a line of it — so
    /// what it recorded is not all here.
    gaps: bool,
    /// Every commit this stream records putting on origin under a branch's own name,
    /// from each accepted `push` naming its `head` and each `change-opened` naming both
    /// its `branch` and its `head`. Each keeps its scope where it has
    /// one: a session's stream labels no identity, so [`publication_streams`] attributes
    /// an unscoped entry through the session records instead.
    ///
    /// What `recoverable` asks before it lists a branch as unpublished: a copy whose tip
    /// this host itself put on origin, or one behind such a commit, is published work
    /// whatever the remote-tracking refs of the checkout holding it say.
    pushed: Vec<(Option<Scope>, PushedHead)>,
}

/// One commit a stream records origin carrying under a branch's own name.
#[derive(Debug, Clone)]
pub(crate) struct PushedHead {
    pub(crate) branch: Ref,
    pub(crate) head: ObjectId,
}

/// Written out by hand so that it prints exactly what the derived form printed before
/// [`pushed`](Recorded::pushed) existed: [`recorded_digest`] keys a retirement verdict
/// on these bytes, the retirement derivation reads no push head, and builds sharing one
/// state root must keep computing one key for one record.
impl std::fmt::Debug for Recorded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Recorded {
            token,
            identity,
            branch,
            proofs,
            draft,
            lifted,
            described,
            on_origin,
            asked_the_host_to_land,
            merge_path,
            superseded,
            retired,
            gaps,
            pushed: _,
        } = self;
        f.debug_struct("Recorded")
            .field("token", token)
            .field("identity", identity)
            .field("branch", branch)
            .field("proofs", proofs)
            .field("draft", draft)
            .field("lifted", lifted)
            .field("described", described)
            .field("on_origin", on_origin)
            .field("asked_the_host_to_land", asked_the_host_to_land)
            .field("merge_path", merge_path)
            .field("superseded", superseded)
            .field("retired", retired)
            .field("gaps", gaps)
            .finish()
    }
}

/// Whose an event's proofs are, as the record-scoping rule reads it.
///
/// An event counts for identity `I` only if it carries `I` as `labels.identity`, or it
/// carries no identity and every change-request URL it names is in `I`'s repository.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Scope {
    /// The event carries this identity as its `identity` label.
    Labelled(String),
    /// The event carries no identity, and every change request it names is in this
    /// repository, spelled the way an identity key spells one: `host/owner/name`.
    Repository(String),
}

impl Scope {
    /// Whose this event is, or `None` for an event that names nobody — no identity
    /// label, and no change request in one repository — which proves nothing for anyone.
    fn of(labelled: Option<String>, payload: &serde_json::Map<String, Value>) -> Option<Self> {
        let mut repositories = payload
            .values()
            .filter_map(Value::as_str)
            .filter_map(change_repository);
        if let Some(identity) = labelled {
            return repositories
                .all(|repository| repository.eq_ignore_ascii_case(&identity))
                .then_some(Scope::Labelled(identity));
        }
        let first = repositories.next()?;
        repositories
            .all(|other| other.eq_ignore_ascii_case(&first))
            .then_some(Scope::Repository(first))
    }

    /// Whether this scope's records count for `identity`.
    fn admits(&self, identity: &str) -> bool {
        match self {
            Scope::Labelled(labelled) => labelled == identity,
            Scope::Repository(repository) => repository.eq_ignore_ascii_case(identity),
        }
    }

    /// The identity this scope names, where it names one this registry holds.
    fn identity_in(&self, registry: &Registry) -> Option<String> {
        let named = match self {
            Scope::Labelled(identity) | Scope::Repository(identity) => identity,
        };
        registry
            .identities
            .keys()
            .find(|key| key.eq_ignore_ascii_case(named))
            .cloned()
    }
}

/// What one scope of one stream recorded that proves something about its work.
#[derive(Debug, Clone, Default)]
struct Proofs {
    /// What the newest `change-opened` recorded: the change request's URL, the host's
    /// own identifier for it, and the branch it targets.
    ///
    /// One value rather than three, because they are one event's three fields and a
    /// reader that took each by "whichever is newest" could compose an identifier
    /// from one change request with a URL from another — which is a change request
    /// nobody opened, addressed to a host.
    opened: Option<Stamped<Opened>>,
    /// The newest landing a merge this host saw recorded, which is the record the most
    /// certain landing tier reads.
    landing: Option<Stamped<landed::RecordedLanding>>,
}

impl Recorded {
    /// This stream's proofs that count for `identity`, under the record-scoping rule.
    fn proofs_for<'a>(&'a self, identity: &'a str) -> impl Iterator<Item = &'a Proofs> + 'a {
        self.proofs
            .iter()
            .filter(move |(scope, _)| scope.admits(identity))
            .map(|(_, proofs)| proofs)
    }

    /// The newest change request this stream records opening for `identity`, held to
    /// that identity's own repository: a change request anywhere else is not one a
    /// branch of `identity` could have been opened as.
    fn opened_for(&self, identity: &str) -> Option<Stamped<Opened>> {
        newest(
            self.proofs_for(identity)
                .filter_map(|proofs| proofs.opened.clone())
                .filter(|opened| names_repository(&opened.value.url, identity)),
        )
    }

    /// The newest landing this stream records for `identity`, where it names no change
    /// request or one in that identity's own repository.
    fn landing_for(&self, identity: &str) -> Option<Stamped<landed::RecordedLanding>> {
        newest(
            self.proofs_for(identity)
                .filter_map(|proofs| proofs.landing.clone())
                .filter(|landing| {
                    landing
                        .value
                        .change
                        .as_ref()
                        .is_none_or(|url| names_repository(url.as_str(), identity))
                }),
        )
    }

    /// The newest change request this stream records opening, whoever's it is — for
    /// resolving a URL somebody asked about, which names its own repository.
    fn opened_by_anyone(&self) -> Option<&Stamped<Opened>> {
        self.proofs
            .values()
            .filter_map(|proofs| proofs.opened.as_ref())
            .max_by(|left, right| left.at.cmp(&right.at))
    }
}

/// The repository a change request's URL is in, spelled as an identity key spells a
/// hosted repository — `host/owner/name` — or `None` for a value that is no change
/// request's address: a GitHub pull request (`/<owner>/<name>/pull/<n>`) or a GitLab
/// merge request (`/<group>/<name>/-/merge_requests/<n>`).
pub(crate) fn change_repository(value: &str) -> Option<String> {
    let url = Url::parse(value).ok()?;
    let host = url.host_str()?;
    let segments: Vec<&str> = url.path_segments()?.filter(|s| !s.is_empty()).collect();
    let number = |n: &&str| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit());
    let repository: Vec<&str> = match segments.as_slice() {
        [owner, name, "pull", n] if number(n) => vec![*owner, *name],
        [path @ .., "-", "merge_requests", n] if path.len() >= 2 && number(n) => path.to_vec(),
        _ => return None,
    };
    Some(format!("{host}/{}", repository.join("/")))
}

/// The reason a `change-drafted` payload records, read back field by field.
///
/// The `kind` tag says which reason it is, and a payload carrying none is one a build
/// before the held draft wrote — every draft then was a release-awaiting one, so that
/// is what the absence means rather than a gap. `target` goes through the conversion
/// that decides what a target name is, for the reason the branch name and the landing
/// commit go through theirs: a stream is a file whichever process wrote it, and a name
/// this crate would not accept from a document is not one to render as though it had.
///
/// The publication's own rule is then applied where the record is read back rather
/// than restated: a reason this crate would have refused to publish is one it must not
/// render either — every field of it is printed on the line it is reported on.
fn read_draft_reason(field: &dyn Fn(&str) -> Option<String>) -> Option<StandingDraft> {
    let reason = match field("kind").as_deref() {
        // The lifecycle's own draft, which no caller asked for and so carries no
        // reason to check.
        Some(AWAITING_CHECKS) => return Some(StandingDraft::AwaitingChecks(AwaitingChecks)),
        // A republication into a draft held for review, recording what it knew of the
        // checks — `unchecked` where it deferred their verdict. The verdict is required
        // here: a record that held a draft for review and said nothing of its checks is
        // one this cannot render honestly either way.
        Some(KEPT_FOR_REVIEW) => {
            return field("checks")
                .and_then(|checks| ReviewChecks::parse(&checks))
                .map(|checks| StandingDraft::KeptForReview(KeptForReview { checks }))
        }
        Some("held") => DraftReason::Held {
            because: field("because")?,
        },
        Some("awaiting-release") | None => DraftReason::AwaitingRelease {
            awaiting: field("awaiting")?,
            target: field("target").and_then(|name| TargetName::try_from(name).ok())?,
            reference: field("reference")?,
            because: field("because")?,
        },
        Some(_) => return None,
    };
    reason.checked().ok().map(|()| StandingDraft::Asked(reason))
}

/// How a check's state is spelled in the report's human rendering: the same word its
/// JSON carries.
pub(crate) fn spell_check_state(state: CheckState) -> &'static str {
    match state {
        CheckState::Passed => "passed",
        CheckState::Failed => "failed",
        CheckState::Skipped => "skipped",
        CheckState::Pending => "pending",
        CheckState::NoVerdict => "no-verdict",
    }
}

/// The `kind` the lifecycle's own draft is recorded under.
const AWAITING_CHECKS: &str = "awaiting-checks";

/// The `kind` a draft held for its user's review is reported under.
pub(crate) const KEPT_FOR_REVIEW: &str = "kept-for-review";

/// The draft a `draft-kept-for-review` record left standing, read back.
///
/// Absent `checks` is a record a build before the field wrote, and that event was only
/// ever written once the required checks came back green, so it reads as `passed`. A
/// word this build does not know is not read as green — it is a gap, said as one.
fn read_kept_for_review(checks: Option<&Value>) -> Option<StandingDraft> {
    let checks = match checks {
        None => ReviewChecks::Passed,
        Some(word) => ReviewChecks::parse(word.as_str()?)?,
    };
    Some(StandingDraft::KeptForReview(KeptForReview { checks }))
}

/// Why a change request stands as a draft, as this report reads it back: a reason a
/// caller asked for, or the lifecycle's own draft while the required checks run.
///
/// Two shapes on one wire, told apart by `kind` exactly as the `change-drafted`
/// payload tells them apart. The lifecycle's draft is not a [`DraftReason`] — nobody
/// asked for it, and the caller's request type is not widened for it — so this is the
/// report's own reading rather than a variant of that type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum StandingDraft {
    /// A draft a caller asked for, with its reason.
    Asked(DraftReason),
    /// A draft the publication opened while its required checks run.
    AwaitingChecks(AwaitingChecks),
    /// A draft held for a person's review under `change-open` with approvals
    /// required: green, or republished into with its checks' verdict deferred.
    KeptForReview(KeptForReview),
}

/// A draft held for its user's review, which serializes as `{"kind":
/// "kept-for-review", "checks": …}`.
///
/// `checks` is what the publication that last held it knew of its checks: the verdict
/// its watch recorded, or `unchecked` where it deferred that verdict — so a draft
/// republished without a watch never reads as the green an earlier publication saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeptForReview {
    /// What the publication that held it knew of its required checks.
    pub checks: ReviewChecks,
}

/// What the publication holding a draft for review knew of its required checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewChecks {
    /// Every required check passed.
    Passed,
    /// Every required check stopped blocking, and some of them concluded skipped.
    PassedWithSkipped,
    /// The publication deferred their verdict and read nothing of them.
    Unchecked,
}

impl ReviewChecks {
    /// The word a record spells it with, or none for a word this build does not know.
    /// Read through this type's own serde spelling, so the wire has one vocabulary.
    fn parse(word: &str) -> Option<Self> {
        serde_json::from_value(Value::String(word.to_owned())).ok()
    }
}

impl Serialize for KeptForReview {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(2))?;
        map.serialize_entry("kind", KEPT_FOR_REVIEW)?;
        map.serialize_entry("checks", &self.checks)?;
        map.end()
    }
}

impl<'de> Deserialize<'de> for KeptForReview {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Tagged {
            kind: String,
            checks: ReviewChecks,
        }
        let tagged = Tagged::deserialize(deserializer)?;
        if tagged.kind == KEPT_FOR_REVIEW {
            Ok(KeptForReview {
                checks: tagged.checks,
            })
        } else {
            Err(serde::de::Error::custom(format!(
                "{:?} is not the kind of a draft held for review",
                tagged.kind
            )))
        }
    }
}

/// The lifecycle's own draft, which serializes as `{"kind": "awaiting-checks"}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AwaitingChecks;

impl Serialize for AwaitingChecks {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(1))?;
        map.serialize_entry("kind", AWAITING_CHECKS)?;
        map.end()
    }
}

impl<'de> Deserialize<'de> for AwaitingChecks {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Tagged {
            kind: String,
        }
        let tagged = Tagged::deserialize(deserializer)?;
        if tagged.kind == AWAITING_CHECKS {
            Ok(AwaitingChecks)
        } else {
            Err(serde::de::Error::custom(format!(
                "{:?} is not the kind of the draft awaiting its checks",
                tagged.kind
            )))
        }
    }
}

impl StandingDraft {
    /// The `kind` it is recorded under.
    fn kind(&self) -> String {
        match self {
            StandingDraft::Asked(reason) => reason.kind(),
            StandingDraft::AwaitingChecks(_) => AWAITING_CHECKS.to_owned(),
            StandingDraft::KeptForReview(_) => KEPT_FOR_REVIEW.to_owned(),
        }
    }

    /// The one line a person reads about it.
    fn because(&self) -> &str {
        match self {
            StandingDraft::Asked(reason) => reason.because(),
            StandingDraft::AwaitingChecks(_) => "its required checks are still running",
            StandingDraft::KeptForReview(kept) => match kept.checks {
                ReviewChecks::Passed => "required checks are green; held for a person's review",
                ReviewChecks::PassedWithSkipped => {
                    "required checks are green, some of them skipped; held for a person's review"
                }
                ReviewChecks::Unchecked => {
                    "republished without reading its checks; held for a person's review"
                }
            },
        }
    }

    /// The publication's own rule for a reason, applied where a document is read back.
    fn checked(&self) -> Result<()> {
        match self {
            StandingDraft::Asked(reason) => reason.checked(),
            StandingDraft::AwaitingChecks(_) | StandingDraft::KeptForReview(_) => Ok(()),
        }
    }
}

/// The moment an envelope was stamped, in the one form the shared envelope fixes:
/// RFC3339 at millisecond precision in UTC.
///
/// The check is in the conversion, because ordering is the *only* thing this crate
/// does with a timestamp and that form is the whole reason ordering can be a string
/// comparison: it is fixed width, so every field lines up. A value of another shape
/// sorts against these arbitrarily, and what it would decide — which of two change
/// requests a branch has is the newer — would be quietly wrong rather than absent.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Stamp(String);

impl TryFrom<String> for Stamp {
    type Error = String;

    fn try_from(value: String) -> std::result::Result<Self, String> {
        Stamp::parse(&value).ok_or_else(|| {
            format!("{value:?} is not a moment spelled the way the event envelope spells one")
        })
    }
}

impl From<Stamp> for String {
    fn from(stamp: Stamp) -> Self {
        stamp.0
    }
}

impl Stamp {
    /// The stamp a value spells, if it spells one at all.
    ///
    /// Two questions, and both have to hold. It has to be a moment — parsed against
    /// the calendar the envelope names, so `9999-99-99T99:99:99.999Z` is refused
    /// rather than accepted for looking like one. And it has to be *this* spelling
    /// of that moment, which is the fixed width that makes ordering these a string
    /// comparison: a shorter year or a dropped millisecond would parse and then sort
    /// against the rest wrongly.
    fn parse(value: &str) -> Option<Self> {
        // `2026-08-07T12:34:56.789Z`, which is what `ids::timestamp` writes: the
        // separators where they are, and every other position a digit.
        const SHAPE: &str = "0000-00-00T00:00:00.000Z";
        if value.len() != SHAPE.len()
            || !value.chars().zip(SHAPE.chars()).all(|(had, want)| {
                if want == '0' {
                    had.is_ascii_digit()
                } else {
                    had == want
                }
            })
        {
            return None;
        }
        let field = |from: usize, to: usize| value[from..to].parse::<u32>().ok();
        // The calendar itself, through the constructors that are it: a month, a day
        // that month has, and a time of day. `time` decides those, not this.
        Date::from_calendar_date(
            i32::try_from(field(0, 4)?).ok()?,
            Month::try_from(u8::try_from(field(5, 7)?).ok()?).ok()?,
            u8::try_from(field(8, 10)?).ok()?,
        )
        .ok()?;
        Time::from_hms_milli(
            u8::try_from(field(11, 13)?).ok()?,
            u8::try_from(field(14, 16)?).ok()?,
            u8::try_from(field(17, 19)?).ok()?,
            u16::try_from(field(20, 23)?).ok()?,
        )
        .ok()?;
        Some(Stamp(value.to_owned()))
    }
}

/// One thing a stream recorded, with the moment it recorded it.
#[derive(Debug, Clone)]
struct Stamped<T> {
    at: Stamp,
    value: T,
}

fn latest<T>(recorded: impl Iterator<Item = Stamped<T>>) -> Option<T> {
    newest(recorded).map(|stamped| stamped.value)
}

/// The same, keeping the moment: what a caller needs when the value is only an
/// answer once it has been held against *another* record's stamp.
fn newest<T>(recorded: impl Iterator<Item = Stamped<T>>) -> Option<Stamped<T>> {
    recorded.max_by(|left, right| left.at.cmp(&right.at))
}

/// Every stream this host has, read for what it says about the work it recorded.
///
/// A directory nothing has written a stream into is nought streams; every other way
/// the listing can go wrong is a *gap*, and it says so. The two must not look alike:
/// what a stream decides here is which change request a branch has and what its merge path
/// said, and reporting "could not look" as "there is none" is how a report about half
/// the record reads as a report about all of it.
pub(crate) fn recorded_streams(notes: &mut Vec<String>) -> Result<Vec<Recorded>> {
    recorded_streams_whole(notes).map(|(streams, _)| streams)
}

/// Whether every stream under the state root could be listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Listing {
    Whole,
    /// Something could not be listed, so what it recorded is not known — and a reader
    /// that read what it could cannot say that is everything.
    Partial,
}

/// The same, and whether the directory itself was listed whole: a stream that could
/// not even be listed is one no reader can say anything about, or say is unchanged.
pub(crate) fn recorded_streams_whole(notes: &mut Vec<String>) -> Result<(Vec<Recorded>, Listing)> {
    listed_streams(notes, &mut |directory, token, notes| {
        read_stream(directory, token, notes)
    })
}

/// What this process has parsed of each stream it has listed.
static REMEMBERED: crate::remembered::Files<Recorded> = crate::remembered::Files::new();

/// [`recorded_streams_whole`], for a caller that lists the streams again and again in
/// one process: a stream whose file has not changed since this process last read it is
/// not read again. A stream read with a gap is never kept. Answers how many were taken
/// from what was kept beside the streams.
pub(crate) fn recorded_streams_remembered(
    notes: &mut Vec<String>,
) -> Result<(Vec<Recorded>, Listing, crate::remembered::Tally)> {
    let mut tally = crate::remembered::Tally::default();
    let mut listed = Vec::new();
    let (streams, listing) = listed_streams(notes, &mut |directory, token, notes| {
        let path = directory.join(format!("{token}.ndjson"));
        listed.push(path.clone());
        let read = REMEMBERED.take(&path, &mut tally, || {
            let before = notes.len();
            let record = read_stream(directory, token, notes);
            Ok::<_, std::convert::Infallible>(match notes.len() == before {
                true => crate::remembered::Parsed::Whole(record),
                false => crate::remembered::Parsed::Partial(record),
            })
        });
        match read {
            Ok(record) => record,
        }
    })?;
    if listing == Listing::Whole {
        REMEMBERED.forget_unlisted(&home::streams_dir()?, &listed);
    }
    Ok((streams, listing, tally))
}

/// Every stream the directory lists, each read by `read`, and whether the directory
/// was listed whole.
fn listed_streams(
    notes: &mut Vec<String>,
    read: &mut dyn FnMut(&Path, &str, &mut Vec<String>) -> Recorded,
) -> Result<(Vec<Recorded>, Listing)> {
    let directory = home::streams_dir()?;
    let entries = match std::fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => {
            return Ok((Vec::new(), Listing::Whole))
        }
        Err(failure) => {
            notes.push(format!(
                "the event streams at {} could not be listed ({failure}), so nothing any session \
                 recorded is in this report",
                directory.display()
            ));
            return Ok((Vec::new(), Listing::Partial));
        }
    };
    let listed = notes.len();
    let mut tokens: Vec<String> = Vec::new();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(failure) => {
                notes.push(format!(
                    "an entry of the event streams at {} could not be read ({failure}), so \
                     whatever session it belongs to is not in this report",
                    directory.display()
                ));
                continue;
            }
        };
        if let Some(token) = entry
            .file_name()
            .to_string_lossy()
            .strip_suffix(".ndjson")
            .map(str::to_owned)
        {
            tokens.push(token);
        }
    }
    tokens.sort();
    let listing = match notes.len() == listed {
        true => Listing::Whole,
        false => Listing::Partial,
    };
    let streams = tokens
        .into_iter()
        .map(|token| {
            let before = notes.len();
            let mut record = read(&directory, &token, notes);
            record.gaps = notes.len() > before;
            record
        })
        .collect();
    Ok((streams, listing))
}

/// The streams the branch-keyed verbs record a branch under: each verb's prefix and
/// the branch's slug. One spelling for the verbs that write them and every reader
/// that asks for one by name.
pub(crate) mod keyed {
    /// A verb that records a branch under a stream of its own.
    #[derive(Clone, Copy)]
    pub(crate) enum Verb {
        PublishBranch,
        Recover,
        Preserve,
    }

    /// Every verb, for the stream index that only Unix keeps.
    #[cfg(unix)]
    pub(crate) const ALL: [Verb; 3] = [Verb::PublishBranch, Verb::Recover, Verb::Preserve];

    impl Verb {
        /// What the verb's stream names begin with.
        pub(crate) fn prefix(self) -> &'static str {
            match self {
                Self::PublishBranch => "publish-branch-",
                Self::Recover => "recover-",
                Self::Preserve => "preserve-",
            }
        }

        /// The stream the verb records `branch` under.
        pub(crate) fn stream(self, branch: &str) -> String {
            format!("{}{}", self.prefix(), crate::policy::branch_slug(branch))
        }
    }

    /// Whether `token` is a stream one of the verbs names.
    #[cfg(unix)]
    pub(crate) fn names(token: &str) -> bool {
        ALL.iter().any(|verb| token.starts_with(verb.prefix()))
    }
}

/// Read only selected provenance, from the streams that can be about what was
/// selected.
///
/// A disposable index under `cache/recoverable/v1/` says which streams name which
/// `(identity, branch)`: a stream's identity and branch are the first ones its
/// events name, and a stream is only ever appended to, so once a stream has named
/// both no later event can make it about anything else. The index is held to the
/// streams directory's own stamp, which moves whenever a stream is created, removed
/// or renamed over — so while it stands, the streams the index names for the
/// selected branches, the tokens a selected branch is read under by name, and every
/// stream that has not yet named both are all the streams that can be about the
/// selection, and only those are opened. Each is parsed fresh, and kept by what it
/// says now. Where the directory moved, every stream is listed and held to its own
/// stamp, as before, and anything changed or new is parsed. Missing, corrupt and
/// unreadable index documents fall to that same full listing.
#[cfg(unix)]
pub(crate) fn recorded_streams_about(
    wanted: Option<&BTreeSet<(String, String)>>,
    sessions: &[crate::workspace::Record],
) -> Result<Vec<Recorded>> {
    let Some(wanted) = wanted else {
        return recorded_streams(&mut Vec::new());
    };
    let named = named_for(wanted, sessions);
    let about = |identity: Option<&String>, branch: Option<&String>, token: &str| {
        named.contains(token)
            || matches!((identity, branch), (Some(identity), Some(branch))
                if wanted.contains(&(identity.clone(), branch.clone())))
    };
    let directory = home::streams_dir()?;
    let listed = match std::fs::metadata(&directory) {
        Ok(listed) => streams_index::Listed::of(&listed),
        Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return recorded_streams(&mut Vec::new()),
    };
    let root = crate::home::root()
        .ok()
        .map(|root| root.join("cache/recoverable/v1"));
    if let Some(recorded) = root.as_deref().and_then(|root| {
        streams_index::Lookup::read(root, &directory)
            .filter(|lookup| lookup.listed == Some(listed))?
            .recorded(root, &directory, wanted, &named, &about)
    }) {
        return Ok(recorded);
    }
    streams_index::relist(&directory, root.as_deref(), &listed, about)
}

fn named_for(
    wanted: &BTreeSet<(String, String)>,
    sessions: &[crate::workspace::Record],
) -> BTreeSet<String> {
    // Every token `relevant_streams` matches by name for a wanted branch, whatever the
    // stream's content says: its sessions', and the branch-keyed verbs' spellings.
    let mut named: BTreeSet<String> = BTreeSet::new();
    for (identity, branch) in wanted {
        named.insert(keyed::Verb::PublishBranch.stream(branch));
        named.insert(keyed::Verb::Recover.stream(branch));
        named.insert(crate::preserve::preserve_token(branch));
        for record in sessions {
            if record.identity == *identity && *record.branch == **branch {
                named.insert(record.token.to_string());
            }
        }
    }
    named
}

/// Spike: [`recorded_streams_about`] over the index this process keeps.
fn streams_kept_about(
    wanted: &BTreeSet<(String, String)>,
    sessions: &[crate::workspace::Record],
) -> Result<Vec<Recorded>> {
    let root = crate::home::root()
        .ok()
        .map(|root| root.join("cache/recoverable/v1"));
    streams_index::kept_about(
        &home::streams_dir()?,
        root.as_deref(),
        wanted,
        &named_for(wanted, sessions),
    )
}

/// The two documents [`recorded_streams_about`] narrows its reads with.
#[cfg(unix)]
mod streams_index {
    use std::collections::{BTreeMap, BTreeSet};
    use std::os::unix::fs::MetadataExt;
    use std::path::{Path, PathBuf};

    use serde::{Deserialize, Serialize};

    use super::{read_stream, recorded_streams, Recorded};
    use crate::error::Result;

    /// The shape of every document here. A document of any other is rebuilt.
    ///
    /// `4` is the build that scopes a stream's records per event: an index an earlier
    /// build wrote is never served to it, so nothing it attributed is read back.
    const VERSION: u32 = 4;

    /// How recently the directory may have moved and still stand for its listing.
    /// A filesystem stamps a directory at its own granularity, so a change made in
    /// the same tick as the one before it leaves the stamp where it was: a listing is
    /// only held to a stamp older than any such tick.
    const SETTLED: std::time::Duration = std::time::Duration::from_secs(2);

    /// One stream file's identity and contents, as its metadata says.
    #[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
    #[serde(deny_unknown_fields)]
    pub(super) struct Stamp {
        len: u64,
        modified: i128,
        changed: i128,
        device: u64,
        inode: u64,
    }

    impl Stamp {
        fn of(meta: &std::fs::Metadata) -> Self {
            Self {
                len: meta.len(),
                modified: i128::from(meta.mtime()) * 1_000_000_000 + i128::from(meta.mtime_nsec()),
                changed: i128::from(meta.ctime()) * 1_000_000_000 + i128::from(meta.ctime_nsec()),
                device: meta.dev(),
                inode: meta.ino(),
            }
        }
    }

    /// The streams directory itself, which every creation, removal and rename of a
    /// stream moves.
    #[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
    #[serde(deny_unknown_fields)]
    pub(super) struct Listed {
        modified: i128,
        changed: i128,
        device: u64,
        inode: u64,
    }

    impl Listed {
        pub(super) fn of(meta: &std::fs::Metadata) -> Self {
            Self {
                modified: i128::from(meta.mtime()) * 1_000_000_000 + i128::from(meta.mtime_nsec()),
                changed: i128::from(meta.ctime()) * 1_000_000_000 + i128::from(meta.ctime_nsec()),
                device: meta.dev(),
                inode: meta.ino(),
            }
        }

        /// Whether a later change to the directory is certain to move this stamp.
        fn settled(&self) -> bool {
            let Ok(now) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) else {
                return false;
            };
            let now = i128::try_from(now.as_nanos()).unwrap_or(i128::MAX);
            let settled = i128::try_from(SETTLED.as_nanos()).unwrap_or(i128::MAX);
            now - self.modified >= settled && now - self.changed >= settled
        }
    }

    /// A string a document here holds, which only a check of its kind makes: read
    /// back, a value that fails it fails the whole document, which is then rebuilt.
    macro_rules! checked {
        ($(#[$doc:meta])* $name:ident, $what:literal, $check:expr) => {
            $(#[$doc])*
            #[derive(Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Clone)]
            #[serde(try_from = "String", into = "String")]
            struct $name(String);

            impl TryFrom<String> for $name {
                type Error = String;

                fn try_from(value: String) -> std::result::Result<Self, Self::Error> {
                    let check: fn(&str) -> bool = $check;
                    if check(&value) {
                        Ok(Self(value))
                    } else {
                        Err(format!("{value:?} is not {}", $what))
                    }
                }
            }

            impl From<$name> for String {
                fn from(value: $name) -> Self {
                    value.0
                }
            }

            impl std::borrow::Borrow<str> for $name {
                fn borrow(&self) -> &str {
                    &self.0
                }
            }
        };
    }

    checked!(
        /// An identity a registry key could be.
        Identity,
        "an identity",
        crate::store::is_identity
    );

    checked!(
        /// A branch name git would accept.
        Branch,
        "a branch name",
        crate::git::is_valid_branch_name
    );

    checked!(
        /// A stream's name: its file under the streams directory, less `.ndjson`.
        Stream,
        "a stream name",
        crate::ids::is_safe_name
    );

    /// What one stream named first, held to the file it was read from.
    #[derive(Serialize, Deserialize, PartialEq, Eq, Clone)]
    #[serde(deny_unknown_fields)]
    struct Attributed {
        stamp: Stamp,
        identity: Option<Identity>,
        branch: Option<Branch>,
    }

    impl Attributed {
        /// What a stream named, where a reader would accept it: an identity a registry
        /// key could be, and a branch git would. Nothing where it named one that is not.
        fn of(stamp: Stamp, record: &Recorded) -> Option<Self> {
            Some(Self {
                stamp,
                identity: record
                    .identity
                    .clone()
                    .map(Identity::try_from)
                    .transpose()
                    .ok()?,
                branch: record
                    .branch
                    .clone()
                    .map(Branch::try_from)
                    .transpose()
                    .ok()?,
            })
        }

        fn identity(&self) -> Option<&String> {
            self.identity.as_ref().map(|identity| &identity.0)
        }

        fn branch(&self) -> Option<&String> {
            self.branch.as_ref().map(|branch| &branch.0)
        }
    }

    /// Every listed stream and what it named, which a full listing holds each
    /// stream to so that only a changed one is parsed again.
    #[derive(Serialize, Deserialize, PartialEq)]
    #[serde(deny_unknown_fields)]
    struct Stamps {
        version: u32,
        directory: PathBuf,
        streams: BTreeMap<Stream, Attributed>,
    }

    /// What a read narrowed to some branches opens while the directory stands.
    #[derive(Serialize, Deserialize, PartialEq)]
    #[serde(deny_unknown_fields)]
    pub(super) struct Lookup {
        version: u32,
        directory: PathBuf,
        /// The directory as the listing found it, or nothing where it had moved too
        /// recently to stand for it.
        pub(super) listed: Option<Listed>,
        /// Each identity's [`Shard`], by the digest of the document it was written
        /// as: a shard of any other listing is not this one's.
        shards: BTreeMap<Identity, String>,
        /// Every stream a branch-keyed verb writes under a name of its own spelling,
        /// which a read asks for by name.
        keyed: BTreeSet<Stream>,
        /// The streams a later event can still attribute, with what they named.
        open: BTreeMap<Stream, Attributed>,
        /// The streams no stamp or no whole reading stands for, read every time.
        unindexed: Vec<Stream>,
    }

    /// The streams that named one identity and a branch, by the branch.
    #[derive(Serialize, Deserialize, PartialEq)]
    #[serde(deny_unknown_fields)]
    struct Shard {
        version: u32,
        identity: Identity,
        branches: BTreeMap<Branch, Vec<Stream>>,
    }

    fn shard_path(root: &Path, identity: &str) -> PathBuf {
        root.join("streams-index")
            .join(format!("{}.json", crate::ids::digest(identity)))
    }

    /// A shard and the digest it was written under, where it is whole.
    fn read_shard(path: &Path) -> Option<(String, Shard)> {
        let raw = std::fs::read_to_string(path).ok()?;
        let (digest, body) = raw.split_once('\n')?;
        (crate::ids::digest(body) == digest)
            .then(|| serde_json::from_str::<Shard>(body).ok())
            .flatten()
            .filter(|shard| shard.version == VERSION)
            .map(|shard| (digest.to_owned(), shard))
    }

    /// Write a shard, and the digest a lookup records it by.
    fn write_shard(path: &Path, shard: &Shard) -> Option<String> {
        let body = serde_json::to_string(shard).ok()?;
        let digest = crate::ids::digest(&body);
        let parent = path.parent()?;
        let staged = parent.join(format!(".shard.{}.tmp", crate::ids::unique()));
        let written = std::fs::create_dir_all(parent)
            .and_then(|()| std::fs::write(&staged, format!("{digest}\n{body}")))
            .and_then(|()| std::fs::rename(&staged, path));
        let _ = std::fs::remove_file(staged);
        written.ok().map(|()| digest)
    }

    /// One document, held to one digest of its own text.
    fn read_document<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
        let raw = std::fs::read_to_string(path).ok()?;
        let (digest, body) = raw.split_once('\n')?;
        (crate::ids::digest(body) == digest)
            .then(|| serde_json::from_str(body).ok())
            .flatten()
    }

    fn write_document<T: Serialize>(path: &Path, document: &T) {
        let (Some(parent), Some(name), Ok(body)) = (
            path.parent(),
            path.file_name(),
            serde_json::to_string(document),
        ) else {
            return;
        };
        let staged = parent.join(format!(
            ".{}.{}.tmp",
            name.to_string_lossy(),
            crate::ids::unique()
        ));
        let _ = std::fs::create_dir_all(parent)
            .and_then(|()| {
                std::fs::write(&staged, format!("{}\n{body}", crate::ids::digest(&body)))
            })
            .and_then(|()| std::fs::rename(&staged, path));
        let _ = std::fs::remove_file(staged);
    }

    impl Lookup {
        pub(super) fn read(root: &Path, directory: &Path) -> Option<Self> {
            read_document::<Self>(&root.join("streams-index.json"))
                .filter(|lookup| lookup.version == VERSION && lookup.directory == directory)
        }

        /// The streams about the selection, read from the directory this stands for,
        /// or nothing where a shard it names is not the one it was written with.
        pub(super) fn recorded(
            &self,
            root: &Path,
            directory: &Path,
            wanted: &BTreeSet<(String, String)>,
            named: &BTreeSet<String>,
            about: &(impl Fn(Option<&String>, Option<&String>, &str) -> bool + Sync),
        ) -> Option<Vec<Recorded>> {
            let mut shards: BTreeMap<&str, Shard> = BTreeMap::new();
            for (identity, _) in wanted {
                if shards.contains_key(identity.as_str()) {
                    continue;
                }
                let Some(digest) = self.shards.get(identity.as_str()) else {
                    continue;
                };
                let (written, shard) = read_shard(&shard_path(root, identity))?;
                if written != *digest || shard.identity.0 != *identity {
                    return None;
                }
                shards.insert(identity, shard);
            }
            let mut candidates: BTreeSet<&str> = BTreeSet::new();
            for (identity, branch) in wanted {
                if let Some(tokens) = shards
                    .get(identity.as_str())
                    .and_then(|shard| shard.branches.get(branch.as_str()))
                {
                    candidates.extend(tokens.iter().map(|token| token.0.as_str()));
                }
            }
            // A token a wanted branch is read under by name is a stream only where
            // the directory holds one, and the listing this stands for says which:
            // every branch-keyed name it holds, every stream of the identities read
            // above, and the streams it could not attribute. Any other is asked of
            // the directory itself.
            let held: std::collections::HashSet<&str> = shards
                .values()
                .flat_map(|shard| shard.branches.values().flatten())
                .chain(self.open.keys())
                .chain(&self.unindexed)
                .map(|token| token.0.as_str())
                .collect();
            for token in named {
                let present = if super::keyed::names(token) {
                    self.keyed.contains(token.as_str())
                } else {
                    held.contains(token.as_str())
                        || (crate::ids::is_safe_name(token)
                            && std::fs::symlink_metadata(directory.join(format!("{token}.ndjson")))
                                .is_ok())
                };
                if present {
                    candidates.insert(token);
                }
            }
            // Only one that moved since it was listed can name anything new.
            for (token, attributed) in &self.open {
                let moved =
                    std::fs::symlink_metadata(directory.join(format!("{}.ndjson", token.0)))
                        .map_or(true, |meta| Stamp::of(&meta) != attributed.stamp);
                if moved {
                    candidates.insert(&token.0);
                }
            }
            candidates.extend(self.unindexed.iter().map(|token| token.0.as_str()));
            let candidates: Vec<&str> = candidates
                .into_iter()
                .filter(|token| crate::ids::is_safe_name(token))
                .collect();
            let parsed = crate::vcs::concurrently(&candidates, |token| {
                let mut gap_notes = Vec::new();
                let mut record = read_stream(directory, token, &mut gap_notes);
                record.gaps = !gap_notes.is_empty();
                record
            });
            Some(
                parsed
                    .into_iter()
                    .filter(|record| {
                        about(
                            record.identity.as_ref(),
                            record.branch.as_ref(),
                            &record.token,
                        )
                    })
                    .collect(),
            )
        }
    }

    /// Spike: what this process knows of which streams are about which branch.
    struct Kept {
        directory: PathBuf,
        /// The directory as last listed, where that listing still stands for it.
        listed: Option<Listed>,
        streams: std::collections::HashMap<String, Attributed>,
        by_key: std::collections::HashMap<(String, String), BTreeSet<String>>,
        /// The streams a later line can still attribute: unnamed as yet, or read with a gap.
        open: BTreeSet<String>,
        /// Of those, the ones read with a gap, which no document may stand for.
        gapped: BTreeSet<String>,
    }

    static KEPT: std::sync::Mutex<Option<Kept>> = std::sync::Mutex::new(None);

    /// More new streams than this are worth writing back for the next process.
    const UNWRITTEN: usize = 64;

    impl Kept {
        fn place(&mut self, token: &str, entry: Attributed, gapped: bool) {
            self.drop_token(token);
            if let (Some(identity), Some(branch)) = (entry.identity(), entry.branch()) {
                self.by_key
                    .entry((identity.clone(), branch.clone()))
                    .or_default()
                    .insert(token.to_owned());
            }
            if gapped || entry.identity.is_none() || entry.branch.is_none() {
                self.open.insert(token.to_owned());
            }
            if gapped {
                self.gapped.insert(token.to_owned());
            }
            self.streams.insert(token.to_owned(), entry);
        }

        fn drop_token(&mut self, token: &str) {
            self.open.remove(token);
            self.gapped.remove(token);
            if let Some(was) = self.streams.remove(token) {
                if let (Some(identity), Some(branch)) = (was.identity(), was.branch()) {
                    if let Some(tokens) = self.by_key.get_mut(&(identity.clone(), branch.clone())) {
                        tokens.remove(token);
                    }
                }
            }
        }
    }

    /// Spike: the streams about the selection, from an index this process keeps, seeded
    /// from the stamps document an earlier process wrote in the form it already has.
    ///
    /// Both kept things are held to the files. A listing stands only while the directory's
    /// stamp does; a stream that named both an identity and a branch cannot be made about
    /// another by an append, so only its inode in the listing is compared; a stream that has
    /// not, or was read with a gap, is held to its whole stamp at every ask. Which streams
    /// are handed back is decided from that, and each is taken through [`super::REMEMBERED`],
    /// which reads again any file that has moved.
    pub(super) fn kept_about(
        directory: &Path,
        root: Option<&Path>,
        wanted: &BTreeSet<(String, String)>,
        named: &BTreeSet<String>,
    ) -> Result<Vec<Recorded>> {
        use std::os::unix::fs::DirEntryExt;
        let Ok(mut held) = KEPT.lock() else {
            return recorded_streams(&mut Vec::new());
        };
        if held.as_ref().is_none_or(|kept| kept.directory != directory) {
            let mut kept = Kept {
                directory: directory.to_owned(),
                listed: None,
                streams: Default::default(),
                by_key: Default::default(),
                open: BTreeSet::new(),
                gapped: BTreeSet::new(),
            };
            let seed = root
                .and_then(|root| read_document::<Stamps>(&root.join("streams-stamps.json")))
                .filter(|stamps| stamps.version == VERSION && stamps.directory == directory);
            for (token, entry) in seed.into_iter().flat_map(|stamps| stamps.streams) {
                kept.place(&token.0, entry, false);
            }
            *held = Some(kept);
        }
        let kept = held.as_mut().expect("just placed");
        let read = |token: &str| {
            let path = directory.join(format!("{token}.ndjson"));
            let mut tally = crate::remembered::Tally::default();
            let taken = super::REMEMBERED.take(&path, &mut tally, || {
                let mut notes = Vec::new();
                let mut record = read_stream(directory, token, &mut notes);
                record.gaps = !notes.is_empty();
                Ok::<_, std::convert::Infallible>(match record.gaps {
                    false => crate::remembered::Parsed::Whole(record),
                    true => crate::remembered::Parsed::Partial(record),
                })
            });
            match taken {
                Ok(record) => record,
            }
        };
        let now = match std::fs::metadata(directory) {
            Ok(meta) => Listed::of(&meta),
            Err(_) => return recorded_streams(&mut Vec::new()),
        };
        let mut moved: Vec<String> = Vec::new();
        if kept.listed != Some(now) {
            let settled = now.settled();
            let Ok(entries) = std::fs::read_dir(directory) else {
                return recorded_streams(&mut Vec::new());
            };
            let mut seen = std::collections::HashSet::new();
            for entry in entries {
                let Ok(entry) = entry else {
                    return recorded_streams(&mut Vec::new());
                };
                let name = entry.file_name();
                let Some(token) = name.to_str().and_then(|name| name.strip_suffix(".ndjson"))
                else {
                    continue;
                };
                if kept
                    .streams
                    .get(token)
                    .is_none_or(|known| known.stamp.inode != entry.ino())
                {
                    moved.push(token.to_owned());
                }
                seen.insert(token.to_owned());
            }
            let gone: Vec<String> = kept
                .streams
                .keys()
                .filter(|token| !seen.contains(*token))
                .cloned()
                .collect();
            for token in gone {
                kept.drop_token(&token);
            }
            kept.listed = settled.then_some(now);
        }
        let stamp_of = |token: &str| {
            std::fs::metadata(directory.join(format!("{token}.ndjson")))
                .ok()
                .map(|meta| Stamp::of(&meta))
        };
        let new = moved.len();
        for token in &kept.open {
            if stamp_of(token) != kept.streams.get(token).map(|entry| entry.stamp) {
                moved.push(token.clone());
            }
        }
        moved.sort();
        moved.dedup();
        // Stamped before it is read, so what a writer adds in between is seen as a move.
        let learned = crate::vcs::concurrently(&moved, |token| (stamp_of(token), read(token)));
        let mut forgotten = Vec::new();
        for (token, (stamp, record)) in moved.iter().zip(learned) {
            let about = matches!((&record.identity, &record.branch), (Some(i), Some(b))
                if wanted.contains(&(i.clone(), b.clone())))
                || named.contains(token);
            if !about {
                forgotten.push(directory.join(format!("{token}.ndjson")));
            }
            match stamp.and_then(|stamp| Attributed::of(stamp, &record)) {
                Some(entry) => kept.place(token, entry, record.gaps),
                // Nothing a document can hold: asked about again at the next listing.
                None => {
                    kept.drop_token(token);
                    kept.listed = None;
                }
            }
        }
        if !forgotten.is_empty() {
            super::REMEMBERED.forget(&forgotten);
        }
        let mut candidates: BTreeSet<String> = wanted
            .iter()
            .filter_map(|key| kept.by_key.get(key))
            .flatten()
            .cloned()
            .collect();
        candidates.extend(named.iter().filter(|token| kept.streams.contains_key(*token)).cloned());
        if let Some(root) = root.filter(|_| new > UNWRITTEN) {
            let streams = kept
                .streams
                .iter()
                .filter(|(token, _)| !kept.gapped.contains(*token))
                .filter_map(|(token, entry)| {
                    Some((Stream::try_from(token.clone()).ok()?, entry.clone()))
                })
                .collect();
            write_document(
                &root.join("streams-stamps.json"),
                &Stamps {
                    version: VERSION,
                    directory: directory.to_owned(),
                    streams,
                },
            );
        }
        drop(held);
        Ok(candidates.iter().map(|token| read(token)).collect())
    }

    /// List every stream, hold each to its own stamp, parse what changed, and index
    /// what was learned for the reads after this one.
    pub(super) fn relist(
        directory: &Path,
        root: Option<&Path>,
        listed: &Listed,
        about: impl Fn(Option<&String>, Option<&String>, &str) -> bool + Sync,
    ) -> Result<Vec<Recorded>> {
        // Asked before the listing: a directory that moves while it is listed then
        // fails to match it, and the next read lists it again.
        let settled = listed.settled();
        let stamps_path = root.map(|root| root.join("streams-stamps.json"));
        let index: BTreeMap<Stream, Attributed> = stamps_path
            .as_deref()
            .and_then(read_document::<Stamps>)
            .filter(|stamps| stamps.version == VERSION && stamps.directory == directory)
            .map(|stamps| stamps.streams)
            .unwrap_or_default();
        let entries = match std::fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(_) => return recorded_streams(&mut Vec::new()),
        };
        let mut kept: Vec<Recorded> = Vec::new();
        let mut notes = Vec::new();
        let mut unindexed: Vec<Stream> = Vec::new();
        let mut tokens: Vec<(Stream, std::fs::Metadata)> = Vec::new();
        for entry in entries {
            let Ok(entry) = entry else {
                return recorded_streams(&mut Vec::new());
            };
            let filename = entry.file_name();
            if !filename.as_encoded_bytes().ends_with(b".ndjson") {
                continue;
            }
            let name = filename.into_string().map_err(|name| {
                crate::error::invalid(format!(
                    "event stream filename {name:?} in {} is not UTF-8",
                    directory.display()
                ))
            })?;
            let Some(token) = name.strip_suffix(".ndjson").map(str::to_owned) else {
                continue;
            };
            let Ok(token) = Stream::try_from(token) else {
                return Err(crate::error::invalid(format!(
                    "event stream filename {name:?} does not name a valid stream token"
                )));
            };
            let Ok(meta) = entry.metadata() else {
                // Unstattable: read it the way v0.42.0 would, gap and all.
                kept.push(read_stream(directory, &token.0, &mut notes));
                unindexed.push(token);
                continue;
            };
            tokens.push((token, meta));
        }
        tokens.sort_by(|left, right| left.0.cmp(&right.0));
        let stamped: Vec<(Stream, Stamp, Option<Attributed>)> = tokens
            .into_iter()
            .map(|(token, meta)| {
                let stamp = Stamp::of(&meta);
                let known = index
                    .get(&token)
                    .filter(|entry| entry.stamp == stamp)
                    .cloned();
                (token, stamp, known)
            })
            .collect();
        // Every stream the index cannot answer for is parsed, which is every stream on a
        // read with no index. Each is its own file and its own answer, so they are parsed
        // side by side and taken back in token order.
        let parsed = crate::vcs::concurrently(&stamped, |(token, _, known)| {
            if known
                .as_ref()
                .is_some_and(|entry| !about(entry.identity(), entry.branch(), &token.0))
            {
                return None;
            }
            // llmlint: ignore[changed_behavior_has_e2e] unchanged by parsing in parallel:
            // these notes only mark a stream as having a gap, as the one `notes` list did
            // before, and `recoverable` has nowhere to report them (see `vcs::collected`).
            let mut gap_notes = Vec::new();
            let mut record = read_stream(directory, &token.0, &mut gap_notes);
            record.gaps = !gap_notes.is_empty();
            Some(record)
        });
        let mut fresh: BTreeMap<Stream, Attributed> = BTreeMap::new();
        for ((token, stamp, known), record) in stamped.into_iter().zip(parsed) {
            if let Some(entry) = &known {
                fresh.insert(token.clone(), entry.clone());
            }
            let Some(record) = record else {
                continue;
            };
            if known.is_none() {
                match Attributed::of(stamp, &record) {
                    Some(attributed) if !record.gaps => {
                        fresh.insert(token.clone(), attributed);
                    }
                    _ => unindexed.push(token.clone()),
                }
            }
            if about(record.identity.as_ref(), record.branch.as_ref(), &token.0) {
                kept.push(record);
            }
        }
        let Some(root) = root else {
            return Ok(kept);
        };
        let mut lookup = Lookup {
            version: VERSION,
            directory: directory.to_owned(),
            // llmlint: ignore[changed_behavior_has_e2e] no journey can make this guard
            // decide a row: a stream added after the listing moves the directory's
            // ctime, which nothing can set back, unless it lands in the same coarse
            // kernel clock tick as the listing — a race between two processes that a
            // spawned binary cannot arrange on demand. Every way to reach the index
            // otherwise is held by the stream-index journeys in `tests/e2e/labels.rs`.
            listed: settled.then_some(*listed),
            shards: BTreeMap::new(),
            keyed: BTreeSet::new(),
            open: BTreeMap::new(),
            unindexed,
        };
        lookup.unindexed.sort();
        let mut attributed: BTreeMap<Identity, BTreeMap<Branch, Vec<Stream>>> = BTreeMap::new();
        for (token, entry) in &fresh {
            if super::keyed::names(&token.0) {
                lookup.keyed.insert(token.clone());
            }
            match (&entry.identity, &entry.branch) {
                (Some(identity), Some(branch)) => attributed
                    .entry(identity.clone())
                    .or_default()
                    .entry(branch.clone())
                    .or_default()
                    .push(token.clone()),
                _ => {
                    lookup.open.insert(token.clone(), entry.clone());
                }
            }
        }
        lookup.keyed.extend(
            lookup
                .unindexed
                .iter()
                .filter(|token| super::keyed::names(&token.0))
                .cloned(),
        );
        // Each identity's shard is written only where it is not the one the last
        // listing wrote, and the lookup records the digest of the one it stands for.
        let previous = Lookup::read(root, directory);
        for (identity, branches) in attributed {
            let shard = Shard {
                version: VERSION,
                identity: identity.clone(),
                branches,
            };
            let path = shard_path(root, &identity.0);
            let digest = match previous
                .as_ref()
                .and_then(|previous| previous.shards.get(&identity))
                .zip(read_shard(&path))
            {
                Some((recorded, (written, kept))) if *recorded == written && kept == shard => {
                    Some(written)
                }
                _ => write_shard(&path, &shard),
            };
            let Some(digest) = digest else {
                return Ok(kept);
            };
            lookup.shards.insert(identity, digest);
        }
        let stamps = Stamps {
            version: VERSION,
            directory: directory.to_owned(),
            streams: fresh,
        };
        if stamps.streams != index {
            write_document(&root.join("streams-stamps.json"), &stamps);
        }
        if previous.as_ref() != Some(&lookup) {
            write_document(&root.join("streams-index.json"), &lookup);
        }
        Ok(kept)
    }
}

#[cfg(not(unix))]
pub(crate) fn recorded_streams_about(
    _wanted: Option<&BTreeSet<(String, String)>>,
    _sessions: &[crate::workspace::Record],
) -> Result<Vec<Recorded>> {
    recorded_streams(&mut Vec::new())
}

/// One stream, read as the values it holds and said so where it could not be.
///
/// Every line goes through [`crate::stream::attributed`], which is the seam
/// `EventStream` reads through — so a line this build cannot parse, and one
/// carrying another stream's event, are refused here for the same two reasons they
/// are refused there rather than being interpreted as an envelope this happens to
/// be able to index into. What differs is what a refusal does: this command is
/// asked what became of a piece of work, so a line it could not read becomes a note
/// in the report rather than the whole answer. Nothing safety-critical rests on it
/// — whether the work *landed* is read off the base's content, never off a stream.
fn read_stream(directory: &Path, token: &str, notes: &mut Vec<String>) -> Recorded {
    let mut record = unread_stream(token);
    let path = directory.join(format!("{token}.ndjson"));
    let raw = match std::fs::read_to_string(&path) {
        Ok(raw) => raw,
        // Listed and then unreadable: a gap, not a session that recorded nothing.
        Err(failure) => {
            notes.push(format!(
                "the event stream at {} could not be read ({failure}), so what it recorded is not \
                 in this report",
                path.display()
            ));
            return record;
        }
    };
    for (index, line) in raw.lines().enumerate() {
        absorb(&mut record, token, &path, index, line, notes);
    }
    record
}

/// A stream's record before any of its lines has been read, for the decision record's
/// incremental reader to fold kept lines into.
pub(crate) fn unread_stream(token: &str) -> Recorded {
    Recorded {
        token: token.to_owned(),
        identity: None,
        branch: None,
        proofs: std::collections::BTreeMap::new(),
        draft: None,
        lifted: None,
        described: None,
        on_origin: None,
        asked_the_host_to_land: false,
        merge_path: None,
        superseded: Vec::new(),
        retired: None,
        gaps: false,
        pushed: Vec::new(),
    }
}

impl Recorded {
    /// Mark some of this stream unreadable, as a reader that could not take it whole.
    pub(crate) fn mark_gap(&mut self) {
        self.gaps = true;
    }

    /// The stream this record was read from.
    pub(crate) fn token(&self) -> &str {
        &self.token
    }

    /// The identity this stream first named, if it named one.
    pub(crate) fn identity(&self) -> Option<&str> {
        self.identity.as_deref()
    }

    /// Every branch this stream's records can answer for, which is what a change to
    /// it can change the row of.
    pub(crate) fn branches(&self) -> Vec<String> {
        let mut named: Vec<String> = self.branch.iter().cloned().collect();
        named.extend(
            self.on_origin
                .iter()
                .map(|stamped| stamped.value.branch.to_string()),
        );
        named.extend(
            self.superseded
                .iter()
                .map(|stamped| stamped.value.branch().to_owned()),
        );
        named.extend(
            self.retired
                .iter()
                .map(|stamped| stamped.value.branch().to_owned()),
        );
        named.extend(self.pushed.iter().map(|(_, head)| head.branch.to_string()));
        named
    }
}

/// Fold one line of a stream into its record, answering whether the line can matter to
/// anything the read takes from it — which is what the decision record keeps of a stream
/// rather than the whole file. A line the read ignores answers `false`, and leaves the
/// record as it found it.
pub(crate) fn absorb(
    record: &mut Recorded,
    token: &str,
    path: &Path,
    index: usize,
    line: &str,
    notes: &mut Vec<String>,
) -> bool {
    let read = match stream::attributed(line, token, index + 1) {
        Ok(read) => read,
        Err(refusal) => {
            notes.push(format!(
                "{refusal}, so whatever it recorded is not in this report ({})",
                path.display()
            ));
            return true;
        }
    };
    // Every check below is asked of a line whose kind has no word here too,
    // because each of them is about the envelope rather than about what it
    // recorded — which is why the header is what a kindless line hands back.
    let (v, ts) = match &read {
        Line::Known(known) => (known.envelope.v, known.envelope.ts.as_str()),
        Line::Unknown(header) => (header.v, header.ts.as_str()),
    };
    // The envelope is versioned and this report orders by its timestamp, so an
    // envelope of a shape this build does not read, or one whose stamp cannot be
    // ordered against the rest, is a gap said out loud rather than a value acted
    // on. Nothing safety-critical rests on either: whether the work *landed* is
    // read off the base's content.
    if v != stream::ENVELOPE_VERSION {
        notes.push(format!(
            "line {} of the event stream at {} declares envelope version {}, and this build \
             reads version {}, so what it recorded is not in this report",
            index + 1,
            path.display(),
            v,
            stream::ENVELOPE_VERSION,
        ));
        return true;
    }
    let Some(at) = Stamp::parse(ts) else {
        notes.push(format!(
            "line {} of the event stream at {} is stamped {:?}, which is not the RFC3339 \
             millisecond UTC the envelope declares, so what it recorded cannot be ordered \
             against the rest and is not in this report",
            index + 1,
            path.display(),
            ts,
        ));
        return true;
    };
    // …and only here is it passed over, in silence. This read walks *every*
    // stream under the state root to answer one question about one piece of
    // work, so a kind it has no word for would cost a note per line across all
    // of them — which is what a retired `gate-started` did, and the report an
    // operator is told is the only thing that says where the work is arrived
    // buried under hundreds of them. Nothing is missing from the answer: this
    // match acts on seven kinds, and a kind with no word here is not one of them.
    let Line::Known(known) = read else {
        return false;
    };
    let (kind, event) = (known.kind, known.envelope);
    let named_nothing = (record.identity.clone(), record.branch.clone());
    if record.identity.is_none() {
        record.identity = event.labels.extra.get("identity").and_then(text);
    }
    if record.branch.is_none() {
        record.branch = event.payload.get("branch").and_then(text);
    }
    let named = named_nothing != (record.identity.clone(), record.branch.clone());
    let field = |name: &str| event.payload.get(name).and_then(text);
    let scope = Scope::of(
        event.labels.extra.get("identity").and_then(text),
        &event.payload,
    );
    match kind {
        EventKind::ChangeOpened => {
            if let Some(named) = pushed_head(&field) {
                record.pushed.push((scope.clone(), named));
            }
            if let (Some(url), Some(proofs)) = (field("url"), scoped(record, &scope)) {
                proofs.opened = Some(Stamped {
                    at,
                    value: Opened {
                        url,
                        // Both are optional here because a stream written before
                        // either was recorded is still a stream this reads: what
                        // is missing leaves the change request unaddressable
                        // rather than addressed by a guess.
                        id: field("id"),
                        base: field("base"),
                    },
                });
            }
        }
        // The publication record the draft amendment puts the reason in, read back:
        // this is the *only* place it was written, because nothing of it goes into
        // the change request's body or reaches the host beyond `--draft`.
        EventKind::ChangeDrafted => {
            let read = read_draft_reason(&field);
            match read {
                Some(reason) => {
                    record.draft = Some(Stamped { at, value: reason });
                    // Written after any lift this stream recorded, whatever the
                    // two stamps say: a stream's own order is its sequence.
                    record.lifted = None;
                }
                // Said out loud rather than read as a change nobody drafted: the
                // whole point of this field is that the host cannot say *why* a
                // change is held back, so a record that could not be read is a gap
                // in the one answer there is.
                None => notes.push(format!(
                    "line {} of the event stream at {} records a draft whose reason cannot \
                     be read, so why {} is held back is not in this report",
                    index + 1,
                    path.display(),
                    record.branch.as_deref().unwrap_or("this change"),
                )),
            }
        }
        // Green checks keeping a draft for its user's review, which no
        // `change-drafted` says: it replaces the reason the same publication
        // recorded when it opened the draft, in the order the stream wrote them,
        // and a later lift or draft answers it exactly as it answers that one.
        EventKind::DraftKeptForReview => match read_kept_for_review(event.payload.get("checks")) {
            Some(kept) => {
                record.draft = Some(Stamped { at, value: kept });
                record.lifted = None;
            }
            None => notes.push(format!(
                "line {} of the event stream at {} records a draft kept for review whose \
                 checks cannot be read, so why {} is held back is not in this report",
                index + 1,
                path.display(),
                record.branch.as_deref().unwrap_or("this change"),
            )),
        },
        EventKind::DraftLifted => record.lifted = Some(at),
        // The description's own record: the body is the artifact the payload
        // names, never inlined, so what is read back is where it can be read.
        // The id goes through the check every artifact id meets before it names
        // a file, for the reason the landing commit above goes through `ObjectId`:
        // a stream is input, and this value is printed into a command.
        EventKind::ChangeDescribed => {
            record.described = Some(Stamped {
                at: at.clone(),
                value: DescribedReport {
                    at,
                    artifact: field("artifact")
                        .filter(|id| crate::ids::is_safe_name(id))
                        .map(ArtifactId),
                    title: field("title"),
                },
            });
        }
        // A branch put on its identity's origin without being published.
        //
        // **Which of the three outcomes this was is read from `outcome` alone**,
        // never from which fields arrived: every payload carries all five, and the
        // one that reached no origin carries `remote` as `null` beside the commit
        // nothing outside this host holds. A reader inferring the outcome from a
        // missing key would report a payload it merely failed to understand as a
        // branch that is nowhere — so only the two words that mean the origin has
        // it produce a record here, and a word this build does not know produces
        // none.
        //
        // **Each of the three values it then takes goes through the check its own
        // kind meets**, because a stream is a file whichever process wrote it and
        // each of these goes somewhere a value that is not one would do harm: the
        // branch reaches a git argument vector through [`preserved_branches`]'s
        // caller, and the remote and the commit are both printed onto a line an
        // operator reads. The branch's check runs `check-ref-format`, which is a
        // subprocess — paid once per recorded preservation that reached an origin
        // rather than once per line of every stream, since no other kind reaches
        // it.
        EventKind::BranchPreserved => {
            let reached_the_origin = matches!(
                field("outcome").as_deref(),
                Some(PUSHED | ALREADY_ON_ORIGIN)
            );
            if reached_the_origin {
                if let (Some(branch), Some(remote), Some(commit)) = (
                    field("branch").and_then(|name| Ref::try_from(name).ok()),
                    field("remote").filter(|remote| git::is_usable_remote(remote)),
                    field("commit").as_deref().and_then(ObjectId::parse),
                ) {
                    record.on_origin = Some(Stamped {
                        at,
                        value: PreservedRecord {
                            branch,
                            on_origin: OnOrigin {
                                remote,
                                commit: commit.as_str().to_owned(),
                            },
                        },
                    });
                }
            }
        }
        // Emitted with the change request's URL only where this crate went on to
        // ask the host to land it — or was cancelled in the moment before asking, so
        // it proves a merge queued rather than one the host received; the local merge
        // train emits one without.
        EventKind::MergeQueued => {
            record.asked_the_host_to_land |= field("url").is_some();
        }
        // Both name the commit the work landed at, and either is the record the
        // first landing tier reads: a merge this host performed, and a merge it
        // watched the host perform.
        EventKind::ChangeMerged | EventKind::MergeCompleted => {
            // Through the conversion that decides what an object id is, for the
            // reason the branch name above goes through `Ref`: what a stream
            // records is input, and a value that is not an id would be handed to
            // git as a revision and could not name the commit it claims to.
            // The head the host reported merging is written beside the commit only
            // where a host report carried one, and is held to the same conversion:
            // it is what a retirement asks the branch's content to be contained in.
            let landing = field("sha")
                .as_deref()
                .and_then(ObjectId::parse)
                .map(|commit| landed::RecordedLanding {
                    commit,
                    head: field("head").as_deref().and_then(ObjectId::parse),
                    change: field("url").and_then(|url| Url::parse(&url).ok()),
                });
            if let (Some(landing), Some(proofs)) = (landing, scoped(record, &scope)) {
                proofs.landing = Some(Stamped { at, value: landing });
            }
        }
        // The merge path's own verdict on a publishing push: git runs the
        // repository's `pre-push` hook there and the answer comes back as the
        // push's output, so `accepted` is what it ruled. A push that recorded no
        // such field said nothing, which is not the same as saying no.
        EventKind::Push => {
            let accepted = event.payload.get("accepted").and_then(Value::as_bool);
            if let (Some(true), Some(pushed)) = (accepted, pushed_head(&field)) {
                record.pushed.push((scope.clone(), pushed));
            }
            record.merge_path = Some(Stamped {
                at,
                value: MergePathReport {
                    verdict: match event.payload.get("accepted").and_then(Value::as_bool) {
                        Some(true) => Verdict::Pass,
                        Some(false) => Verdict::Fail,
                        None => Verdict::Unrecorded,
                    },
                    log: field("preserved_log").map(PathBuf::from),
                    recorded_by: token.to_owned(),
                },
            });
        }
        // A retry's landing superseding this branch, and the branch's own
        // retirement: both read through the one reader of their payloads, which
        // holds each value to the check its kind meets and records nothing for a
        // payload it cannot read whole.
        EventKind::BranchSuperseded => {
            if let Some(read) = crate::retire::SupersessionRecord::read(&event.payload) {
                record.superseded.push(Stamped { at, value: read });
            }
        }
        EventKind::BranchRetired => {
            if let Some(read) = crate::retire::RetiredRecord::read(&event.payload, &at) {
                record.retired = Some(Stamped { at, value: read });
            }
        }
        _ => return named,
    }
    true
}

/// The branch and head one event says origin carries, each through the check its kind
/// meets: a stream is input, and both go on to name a ref and a revision.
fn pushed_head(field: &impl Fn(&str) -> Option<String>) -> Option<PushedHead> {
    let branch = field("branch").and_then(|name| Ref::try_from(name).ok())?;
    let head = field("head").as_deref().and_then(ObjectId::parse)?;
    Some(PushedHead { branch, head })
}

/// The proofs one scope of a stream holds, made where they are first written — or
/// `None` for an event nobody's scope admits, whose proofs are not kept.
fn scoped<'r>(record: &'r mut Recorded, scope: &Option<Scope>) -> Option<&'r mut Proofs> {
    Some(record.proofs.entry(scope.clone()?).or_default())
}

fn text(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

/// The landing this host's streams record for one branch of one identity — the
/// commit, where one is — and the stream that recorded its change request being opened,
/// newest first.
///
/// What a standings read asks before it records a landing it found on the host, through
/// the same reading every landing tier reads, so a landing already recorded — by the
/// publication that merged it, a late-merge reconciliation, or an earlier read — is not
/// written twice, and one recorded here lands on the stream a session already keeps.
pub(crate) fn landing_record(
    identity: &str,
    branch: &str,
) -> Result<(Option<String>, Option<String>)> {
    let mut notes = Vec::new();
    let streams = recorded_streams(&mut notes)?;
    let work = Work {
        identity: identity.to_owned(),
        branch: Ref::try_from(branch.to_owned()).map_err(|reason| Error::Invalid {
            reason: format!("the host reports a change request carrying {reason}"),
        })?,
    };
    let told = from_streams(&streams, &work, None);
    Ok((
        told.recorded
            .landing
            .as_ref()
            .map(|landing| landing.commit.as_str().to_owned()),
        told.change_stream,
    ))
}

/// Every branch this host's `change-opened` records say the change request at `url`
/// carries, each with when it was recorded.
pub(crate) fn opened_heads(url: &str) -> Result<Vec<(String, String)>> {
    let mut notes = Vec::new();
    Ok(recorded_streams(&mut notes)?
        .into_iter()
        .filter_map(|record| {
            let opened = record
                .proofs
                .values()
                .filter_map(|proofs| proofs.opened.as_ref())
                .find(|opened| opened.value.url == url)?;
            Some((String::from(opened.at.clone()), record.branch.clone()?))
        })
        .collect())
}

/// The stream whose `change-opened` record names the change request at `url` — the
/// newest, where more than one does — or `None` where no stream on this host opened it.
///
/// Where a check read after a publication's watch ended is recorded: the session that
/// opened the change request, beside the checks its own watch recorded.
pub(crate) fn opened_stream(url: &str) -> Result<Option<String>> {
    let mut notes = Vec::new();
    Ok(recorded_streams(&mut notes)?
        .into_iter()
        .filter_map(|record| {
            let opened = record
                .proofs
                .values()
                .filter_map(|proofs| proofs.opened.as_ref())
                .find(|opened| opened.value.url == url)?;
            Some((String::from(opened.at.clone()), record.token))
        })
        .max_by(|left, right| left.0.cmp(&right.0))
        .map(|(_, token)| token))
}

/// The streams that recorded this work: the session's own, and the deterministic
/// ones the two branch-keyed verbs write.
fn relevant_streams<'a>(
    streams: &'a [Recorded],
    identity: &str,
    branch: &str,
    session: Option<&str>,
) -> Vec<&'a Recorded> {
    let named: BTreeSet<String> = [
        session.map(str::to_owned),
        Some(keyed::Verb::PublishBranch.stream(branch)),
        Some(keyed::Verb::Recover.stream(branch)),
        // Named as well as matched by label and payload, so a preservation is found by
        // the one spelling `preserve` writes it under rather than only by what its
        // event happens to carry.
        Some(crate::preserve::preserve_token(branch)),
    ]
    .into_iter()
    .flatten()
    .collect();
    streams
        .iter()
        .filter(|record| {
            named.contains(&record.token)
                || (record.branch.as_deref() == Some(branch)
                    && record.identity.as_deref() == Some(identity))
        })
        .collect()
}

/// What this host's own streams recorded about one branch: the change request it
/// opened for it, and the landing it saw.
///
/// One reader, two callers. `recoverable` decides the same question about the same
/// branch, and a change request that was one thing in one report and another in the
/// other is exactly the disagreement the report exists to end.
pub(crate) fn recorded_for(
    streams: &[Recorded],
    identity: &str,
    branch: &str,
    session: Option<&str>,
) -> landed::Recorded {
    let relevant = relevant_streams(streams, identity, branch, session);
    landed::Recorded {
        landing: latest(
            relevant
                .iter()
                .filter_map(|record| record.landing_for(identity)),
        ),
        change: latest(
            relevant
                .iter()
                .filter_map(|record| record.opened_for(identity)),
        )
        .and_then(|opened| Url::parse(&opened.url).ok()),
    }
}

/// Whether an entry of `record` counts for `identity`: its own scope says so, or it has
/// none and `record` is the stream of one of that identity's own sessions. A
/// branch-keyed stream is one per name across repositories, so an unscoped entry there
/// counts for nobody.
fn counts_for(
    scope: &Option<Scope>,
    record: &Recorded,
    identity: &str,
    sessions: &[String],
) -> bool {
    match scope {
        Some(scope) => scope.admits(identity),
        None => sessions.contains(&record.token),
    }
}

/// The streams about one branch: [`relevant_streams`], and the stream of each of the
/// `sessions` of that identity which recorded the branch.
fn publication_streams<'a>(
    streams: &'a [Recorded],
    identity: &str,
    branch: &str,
    sessions: &[String],
) -> Vec<&'a Recorded> {
    let named = relevant_streams(streams, identity, branch, None);
    streams
        .iter()
        .filter(|record| {
            sessions.contains(&record.token)
                || named.iter().any(|kept| std::ptr::eq(*kept, *record))
        })
        .collect()
}

/// Every commit this host's streams record putting on origin as one branch of one
/// identity, from accepted publishing pushes.
///
/// `sessions` are the tokens of that identity's sessions of the branch. Held to the
/// branch asked about, for the reason [`preserved_in`] is: a stream is matched by name
/// as well as by content, and a branch-keyed verb's stream can hold another branch's
/// push. A `change-opened` naming no head cannot answer this; the push it follows does.
pub(crate) fn pushed_heads(
    streams: &[Recorded],
    identity: &str,
    branch: &str,
    sessions: &[String],
) -> Vec<ObjectId> {
    publication_streams(streams, identity, branch, sessions)
        .into_iter()
        .flat_map(|record| {
            record
                .pushed
                .iter()
                .filter(move |(scope, pushed)| {
                    *pushed.branch == *branch && counts_for(scope, record, identity, sessions)
                })
                .map(|(_, pushed)| pushed.head.clone())
        })
        .collect()
}

/// The newest commit one session's stream records putting on origin as `branch` of
/// `identity` — what a copy-back writes the destination's `origin/<branch>` to, so a
/// checkout handed a published branch does not read it as work nobody published.
pub(crate) fn pushed_on(token: &str, identity: &str, branch: &str) -> Option<ObjectId> {
    let directory = home::streams_dir().ok()?;
    if !directory.join(format!("{token}.ndjson")).is_file() {
        return None;
    }
    read_stream(&directory, token, &mut Vec::new())
        .pushed
        .into_iter()
        .rev()
        .find(|(scope, pushed)| {
            *pushed.branch == *branch && scope.as_ref().is_none_or(|scope| scope.admits(identity))
        })
        .map(|(_, pushed)| pushed.head)
}

/// The change request one session's own stream records opening **and queuing to land**
/// for `identity` — a `merge-queued` written, or a landing recorded.
///
/// A `merge-queued` is written as a publication goes to ask for the merge, before the
/// caller's cancellation is asked a last time, so it proves the merge was *about to
/// be* asked for and never that the host received the request. What this answers is
/// therefore only which change request a publication of that session asks the host
/// about before it pushes again — a merge the host performed after this host stopped
/// hearing about it (a lost response, a process that ended) is a delivery, and work on
/// the branch since is not a second one — and the host's own answer about that change
/// request is what decides whether it merged. Read from that one stream alone, so a
/// later session continuing the same branch — a new delivery — never reads an earlier
/// session's merge as its own.
pub(crate) fn own_change_queued_to_land(token: &str, identity: &str) -> Option<OpenedChange> {
    // llmlint: ignore-block[changed_behavior_has_e2e] uncovered: the `.ok()?` swallows
    // below — a state root with no streams directory, a recorded URL that does not parse,
    // a recorded base or token that is not a ref or token. A publication reaching here has
    // just written to this same session's stream under that root, and every build's
    // `change-opened` carries the URL, base and token it parsed from the host's own answer
    // (the v0.23.0 golden stream and the recorded crozier stream hold them), so no command
    // reaches one; a journey would have to hand-write a stream no build wrote. Each answers
    // "no queued change known", and the publication goes on exactly as it did before this
    // check existed — the path every first publication's journey takes.
    let directory = home::streams_dir().ok()?;
    if !directory.join(format!("{token}.ndjson")).is_file() {
        return None;
    }
    let record = read_stream(&directory, token, &mut Vec::new());
    if !record.asked_the_host_to_land && record.landing_for(identity).is_none() {
        return None;
    }
    let opened = record.opened_for(identity)?.value;
    Some(OpenedChange {
        url: Url::parse(&opened.url).ok()?,
        id: opened.id.filter(|id| !id.trim().is_empty()).map(ChangeId),
        base: opened.base.and_then(|base| Ref::try_from(base).ok()),
        stream: Token::try_from(token.to_owned()).ok(),
    })
    // llmlint: ignore-end[changed_behavior_has_e2e]
}

/// Whether this host's streams record a change request opened for one branch of one
/// identity, held to that identity's repository and to a stream about that branch: a
/// session's of it, or one whose events name it.
///
/// Says that one was opened and nothing about which commit: only a commit a record
/// names can cover a tip ([`pushed_heads`]).
pub(crate) fn opened_change_recorded(
    streams: &[Recorded],
    identity: &str,
    branch: &str,
    sessions: &[String],
) -> bool {
    publication_streams(streams, identity, branch, sessions)
        .into_iter()
        .filter(|record| {
            sessions.contains(&record.token) || record.branch.as_deref() == Some(branch)
        })
        .any(|record| record.opened_for(identity).is_some())
}

/// The tokens of the streams that record publishing one branch of one identity: an
/// accepted push of it, or a change request opened for it.
pub(crate) fn publishing_streams(
    streams: &[Recorded],
    identity: &str,
    branch: &str,
    sessions: &[String],
) -> BTreeSet<String> {
    publication_streams(streams, identity, branch, sessions)
        .into_iter()
        .filter(|record| {
            record.pushed.iter().any(|(scope, pushed)| {
                *pushed.branch == *branch && counts_for(scope, record, identity, sessions)
            }) || record
                .proofs
                .iter()
                .any(|(scope, proofs)| scope.admits(identity) && proofs.opened.is_some())
        })
        .map(|record| record.token.clone())
        .collect()
}

/// Where the newest preservation of one branch put it on its origin, across the
/// streams that recorded that branch.
///
/// Held to the branch asked about rather than taken from whichever record is newest: a
/// session's stream is matched by identity and branch, and a session that preserved its
/// own branch and a later verb that preserved another are two records a reader must not
/// confuse.
fn preserved_in(relevant: &[&Recorded], branch: &str) -> Option<OnOrigin> {
    latest(
        relevant
            .iter()
            .filter_map(|record| record.on_origin.clone())
            .filter(|stamped| *stamped.value.branch == *branch),
    )
    .map(|record| record.on_origin)
}

/// Where this host's own streams say one branch was put on its origin, when they do.
///
/// One reader, two callers, for the reason [`recorded_for`] is one: `recoverable`
/// reports the same fact per row, and a branch that was on its origin in one report and
/// nowhere in the other would be exactly the disagreement these readers exist to end.
pub(crate) fn preserved_for(
    streams: &[Recorded],
    identity: &str,
    branch: &str,
    session: Option<&str>,
) -> Option<OnOrigin> {
    preserved_in(
        &relevant_streams(streams, identity, branch, session),
        branch,
    )
}

/// Every branch of one identity this host's streams record a preservation of.
///
/// `recoverable` needs the names before it has a row, because a preserving push updates
/// the pushing repository's own `origin/<branch>` — which is what
/// [`crate::git::unpublished_branches`] measures a branch against — so a branch would
/// drop out of that listing the moment it was preserved. Answering with the names this
/// host itself preserved is what keeps the report saying what it said before, and adds
/// nothing else to it: a branch no `branch-preserved` names is listed exactly as it
/// always was.
pub(crate) fn preserved_branches(streams: &[Recorded], identity: &str) -> BTreeSet<String> {
    streams
        .iter()
        .filter(|record| record.identity.as_deref() == Some(identity))
        .filter_map(|record| record.on_origin.as_ref())
        .map(|stamped| stamped.value.branch.to_string())
        .collect()
}

/// Every supersession of one branch this host's streams record, oldest first.
pub(crate) fn supersessions(
    streams: &[Recorded],
    identity: &str,
    branch: &str,
) -> Vec<crate::retire::SupersessionRecord> {
    let mut found: Vec<Stamped<crate::retire::SupersessionRecord>> =
        relevant_streams(streams, identity, branch, None)
            .into_iter()
            .flat_map(|record| record.superseded.iter().cloned())
            .filter(|stamped| stamped.value.names(identity, branch))
            .collect();
    found.sort_by(|left, right| left.at.cmp(&right.at));
    found.into_iter().map(|stamped| stamped.value).collect()
}

/// The newest retirement of one branch this host's streams record.
pub(crate) fn retirement_of(
    streams: &[Recorded],
    identity: &str,
    branch: &str,
) -> Option<crate::retire::RetiredRecord> {
    latest(
        relevant_streams(streams, identity, branch, None)
            .into_iter()
            .filter_map(|record| record.retired.clone())
            .filter(|stamped| stamped.value.names(identity, branch)),
    )
}

/// Every identity whose streams record a retirement of a branch of this name, for
/// resolving a branch nothing holds any more.
fn retired_under(streams: &[Recorded], branch: &Ref, within: Option<&str>) -> Vec<Work> {
    let mut found: Vec<Work> = Vec::new();
    for record in streams {
        let Some(retired) = &record.retired else {
            continue;
        };
        let identity = retired.value.identity();
        if retired.value.branch() != &**branch || within.is_some_and(|key| key != identity) {
            continue;
        }
        if !found.iter().any(|work| work.identity == identity) {
            found.push(Work {
                identity: identity.to_owned(),
                branch: branch.clone(),
            });
        }
    }
    found
}

/// Every identity whose streams record retiring this branch as landed since `since`,
/// for resolving a landing whose own record names no identity and whose branch nothing
/// holds any more.
///
/// Only a `retirable` retirement answers, because its proof is that the branch's work
/// reached the base: a branch reclaimed with its differences discarded never landed,
/// and a change request carried by it is still one nothing here can say became work.
/// Only one written at or after `since` — the moment the change request was opened or
/// the landing recorded — because a name is spent and re-cut, and the retirement of an
/// earlier branch that wore it says nothing about work proposed afterwards. Where two
/// identities each retired the name, the repository the change request's URL names is
/// the one asked about, so a URL whose own path settles the ambiguity is not refused
/// for it.
fn retired_landing(
    streams: &[Recorded],
    branch: &Ref,
    since: &Stamp,
    change: Option<&str>,
    within: Option<&str>,
) -> Vec<Work> {
    let mut found: Vec<Work> = Vec::new();
    for record in streams {
        let Some(retired) = &record.retired else {
            continue;
        };
        let identity = retired.value.identity();
        if retired.value.branch() != &**branch
            || retired.value.class() != crate::retire::RetirementClass::Retirable
            || retired.at < *since
            || within.is_some_and(|key| key != identity)
            || found.iter().any(|work| work.identity == identity)
        {
            continue;
        }
        found.push(Work {
            identity: identity.to_owned(),
            branch: branch.clone(),
        });
    }
    if let (true, Some(url)) = (found.len() > 1, change) {
        if found
            .iter()
            .any(|work| names_repository(url, &work.identity))
        {
            found.retain(|work| names_repository(url, &work.identity));
        }
    }
    found
}

/// Whether a change request's URL is one of this identity's: the identity key is the
/// host and path its origin normalizes to, and a change request's address is that
/// repository's address with the host's own path for it beneath.
pub(crate) fn names_repository(url: &str, identity: &str) -> bool {
    change_repository(url).is_some_and(|repository| repository.eq_ignore_ascii_case(identity))
}

/// The work a recorded landing at this commit landed.
///
/// A squash lands work as a commit no branch of that work carries, and every branch
/// cut from the base afterwards carries it in its history — so asking the branches
/// which of them holds the commit answers with work that merely followed it, never
/// with the work that landed as it. The record this host wrote of the landing names
/// that work, and is asked first. A record naming no identity — a branch-keyed verb's
/// — is attributed the way a change request's is: to the identity whose checkouts
/// still hold the branch, or, once it is retired from all of them, to the identity
/// that recorded retiring it after the landing.
fn by_landing(
    registry: &Registry,
    streams: &[Recorded],
    commit: &str,
    within: Option<&str>,
) -> Result<Vec<Work>> {
    let commit = commit.to_ascii_lowercase();
    let mut found: Vec<Work> = Vec::new();
    for record in streams {
        let Some(branch) = &record.branch else {
            continue;
        };
        for (scope, proofs) in &record.proofs {
            let Some(landing) = &proofs.landing else {
                continue;
            };
            if !landing.value.commit.as_str().starts_with(&commit) {
                continue;
            }
            let Ok(branch) = Ref::try_from(branch.clone()) else {
                continue;
            };
            let attributed = match scope.identity_in(registry) {
                // A landing with no reported head is only this identity's where the
                // commit it records is on that identity's own base: a record naming
                // another repository's merge is somebody else's commit.
                Some(identity) if !landing_counts(registry, &identity, &landing.value) => {
                    Vec::new()
                }
                Some(identity) => match within.is_none_or(|key| key == identity) {
                    true => vec![Work { identity, branch }],
                    false => Vec::new(),
                },
                None => match by_branch(registry, &branch, within)? {
                    held if held.is_empty() => retired_landing(
                        streams,
                        &branch,
                        &landing.at,
                        record
                            .opened_by_anyone()
                            .map(|opened| opened.value.url.as_str()),
                        within,
                    ),
                    held => held,
                },
            };
            for work in attributed {
                if !found
                    .iter()
                    .any(|known| known.identity == work.identity && known.branch == work.branch)
                {
                    found.push(work);
                }
            }
        }
    }
    Ok(found)
}

/// Whether `token` is a stream one of the branch-keyed verbs writes, which is one per
/// branch name whoever published it.
fn branch_keyed(token: &str) -> bool {
    [
        keyed::Verb::PublishBranch,
        keyed::Verb::Recover,
        keyed::Verb::Preserve,
    ]
    .iter()
    .any(|verb| token.starts_with(verb.prefix()))
}

/// Whether a recorded landing counts for `identity` as a reader of landings takes one.
///
/// A landing written from a host report carries the head the host merged, and counts.
/// One carrying no head — every landing recorded before the head was — counts only
/// where the commit it records is on that identity's own base, which is one local
/// ancestry question through the memoized reads and never a request to the host: a
/// genuine squash commit is on its base, and a record that took another repository's
/// merge for this one's names a commit this repository has never had.
fn landing_counts(registry: &Registry, identity: &str, landing: &landed::RecordedLanding) -> bool {
    if landing.head.is_some() {
        return true;
    }
    let Ok(resolution) = store::resolve(registry, identity) else {
        return false;
    };
    let Ok(base) = git::default_branch(&resolution.publication, "origin") else {
        return false;
    };
    landing_on_base(&resolution.publication, &Ref::from_git(base), landing)
}

/// Forget a recorded landing that does not count for this read: one with no head the
/// host reported, whose commit is not on the identity's own base. A record that took
/// another repository's merge for this branch's is then no landing here, and the late
/// merge a read asks about is asked about instead.
fn hold_landing_to_base(told: &mut Told, publication: &Path, base: &Ref) {
    if told
        .recorded
        .landing
        .as_ref()
        .is_some_and(|landing| !landing_on_base(publication, base, landing))
    {
        told.recorded.landing = None;
    }
}

/// Whether a landing with no reported head records a commit `base` carries, asked of
/// `publication` — the checkout every publication fast-forwards.
fn landing_on_base(publication: &Path, base: &Ref, landing: &landed::RecordedLanding) -> bool {
    landing.head.is_some()
        || vcs::base_commit(publication, base).is_some_and(|tip| {
            git::known_to_reach(publication, landing.commit.as_str(), &tip.0).unwrap_or(false)
        })
}

/// The change request this host's streams record opening for one branch, whole
/// enough to address the host about it: its URL, the host's identifier, the branch it
/// targets, and the stream that recorded it.
///
/// Each is read out of a stream anybody on this host could have written, so each is
/// checked as it is read: an identifier that is blank, a base git would not accept as
/// a branch, or a stream that is not a plain name is absent rather than carried on to
/// the host or into a path.
pub(crate) struct OpenedChange {
    pub url: Url,
    pub id: Option<ChangeId>,
    pub base: Option<Ref>,
    pub stream: Option<Token>,
}

/// The newest change request recorded for one branch, where one is.
pub(crate) fn opened_change(
    streams: &[Recorded],
    identity: &str,
    branch: &str,
    session: Option<&str>,
) -> Option<OpenedChange> {
    let told = from_streams(
        streams,
        &Work {
            identity: identity.to_owned(),
            branch: Ref::from_git(branch),
        },
        session,
    );
    let opened = told.opened?;
    Some(OpenedChange {
        url: Url::parse(&opened.url).ok()?,
        id: opened.id.filter(|id| !id.trim().is_empty()).map(ChangeId),
        base: opened.base.and_then(|base| Ref::try_from(base).ok()),
        stream: told
            .change_stream
            .and_then(|stream| Token::try_from(stream).ok()),
    })
}

/// Everything this host's streams recorded about one branch that a retirement's
/// derivation reads — its change request and landing, its supersessions and its
/// retirement — as one digest,
/// or `None` where a stream that could be about it was not read whole.
///
/// Every stream a reader above consults for the branch is in it, whole, so a record
/// any of them would read differently is a different digest. A stream with a gap is
/// not unchanged, it is unknown: one naming the branch, and one that could not say
/// what it names at all, each answer `None`.
pub(crate) fn recorded_digest(
    streams: &[Recorded],
    identity: &str,
    branch: &str,
    session: Option<&str>,
) -> Option<String> {
    // The session's own stream is named beside every stream the other readers match,
    // so this is every stream any of them reads.
    let relevant = relevant_streams(streams, identity, branch, session);
    let unattributed = streams
        .iter()
        .any(|record| record.gaps && (record.identity.is_none() || record.branch.is_none()));
    if unattributed || relevant.iter().any(|record| record.gaps) {
        return None;
    }
    Some(crate::ids::digest(&format!("{relevant:?}")))
}

/// Every branch of one identity this host's streams name, which is where a pass over
/// finished branches looks beside the session records.
pub(crate) fn recorded_branches(streams: &[Recorded], identity: &str) -> BTreeSet<String> {
    let mut named = BTreeSet::new();
    for record in streams {
        if record.identity.as_deref() != Some(identity) {
            continue;
        }
        named.extend(record.branch.clone());
        named.extend(
            record
                .superseded
                .iter()
                .map(|stamped| stamped.value.branch().to_owned()),
        );
    }
    named
}

/// The work one reference names, the spelling it was given in, and — for a change
/// request no stream on this host records — what its host attests about its landing.
struct Resolved {
    work: Work,
    kind: RefKind,
    attested: Option<Attested>,
}

impl Resolved {
    /// Work this host's own records and copies answered for.
    fn local(work: Work, kind: RefKind) -> Self {
        Resolved {
            work,
            kind,
            attested: None,
        }
    }
}

/// A landing the registered repository's host attests and nothing on this host
/// recorded: the change request it reports merged into the registered base, and the
/// commit it merged as, which that base carries.
struct Attested {
    url: Url,
    /// What it is evidence as: a recorded landing where this host has it on the record
    /// now, and the change request the host reports merged where that could not be
    /// written.
    evidence: landed::LandingEvidence,
}

impl Attested {
    /// The answer it gives where no copy or record here decided a landing.
    fn landed(&self) -> Landed {
        Landed::Yes {
            evidence: self.evidence.clone(),
        }
    }

    /// The answer a read gives about this change request: what a copy or record here
    /// decided where it found the landing, and the host's attestation otherwise.
    ///
    /// A copy of the same branch *name* here that decided `no` or `unknown` does not
    /// outweigh the host: the question was about this change request, and the host is
    /// what says it merged.
    fn over(&self, decided: Option<Landed>) -> Landed {
        match decided {
            Some(found @ (Landed::Yes { .. } | Landed::InPart { .. })) => found,
            _ => self.landed(),
        }
    }
}

/// Read one reference as the work it names.
///
/// The four spellings are tried in the order the surface documents them, and the
/// first that matches decides — so a session token is a session token even where a
/// branch of that name exists. Ambiguity is *within* a spelling: one branch name
/// can belong to two identities, and answering about whichever came first would be
/// a report about work nobody asked after.
///
/// `within` is the identity an explicit repository narrowed the question to, and it
/// is applied to every spelling rather than to the two that search: a caller that
/// named a repository is answered about *that* repository or refused, so a session
/// token or a change request belonging to another identity cannot come back under the
/// name of the one asked about.
///
/// `attesting` is the host a change request no stream here records is put to, where the
/// caller has one: see [`attest`].
fn resolve(
    registry: &Registry,
    reference: &str,
    streams: &[Recorded],
    within: Option<&str>,
    attesting: Option<&dyn Hosting>,
    notes: &mut Vec<String>,
) -> Result<Resolved> {
    if reference.starts_with("http://") || reference.starts_with("https://") {
        return change_url(registry, reference, streams, within, attesting).and_then(
            |(work, attested)| {
                Ok(Resolved {
                    work: in_scope(work, reference, within)?,
                    kind: RefKind::ChangeUrl,
                    attested,
                })
            },
        );
    }
    if let Ok(record) = workspace::load(reference) {
        return in_scope(
            Work {
                identity: record.identity,
                branch: record.branch.clone(),
            },
            reference,
            within,
        )
        .map(|work| Resolved::local(work, RefKind::SessionToken));
    }
    // Through the conversion that decides branch names, so what is searched for is a
    // ref rather than the part of a command line that sat where one would.
    if let Ok(named) = Ref::try_from(reference.to_owned()) {
        let found = by_branch(registry, &named, within)?;
        if !found.is_empty() {
            return one(found, reference, "branch")
                .map(|work| Resolved::local(work, RefKind::Branch));
        }
        // A branch nothing holds any more is still one this host knows, where it
        // recorded retiring it: what became of the work is exactly what is asked.
        let retired = retired_under(streams, &named, within);
        if !retired.is_empty() {
            return one(retired, reference, "branch")
                .map(|work| Resolved::local(work, RefKind::Branch));
        }
    }
    if reference.len() >= 7 && reference.chars().all(|c| c.is_ascii_hexdigit()) {
        let landed = by_landing(registry, streams, reference, within)?;
        if !landed.is_empty() {
            return one(landed, reference, "commit")
                .map(|work| Resolved::local(work, RefKind::Commit));
        }
        let found = by_commit(registry, reference, within, notes)?;
        if !found.is_empty() {
            return one(found, reference, "commit")
                .map(|work| Resolved::local(work, RefKind::Commit));
        }
    }
    // A kind of its own, and the one place it is answered: a consumer that falls back
    // from one spelling of a reference to another routes on the kind rather than on
    // this prose, which is free to change. The prose itself is unchanged, because what
    // an operator reads and the status they get back are the same as before.
    Err(Error::UnresolvableReference {
        reference: reference.to_owned(),
        reason: match within {
            Some(key) => format!(
                "{reference:?} names no work this host knows in repository {key:?}: it is not a \
                 change request `onevcs` opened there, a session token it printed for it, a \
                 branch any checkout or run clone of that identity holds, or a commit one of \
                 those branches carries. `onevcs recoverable` lists the preserved branches"
            ),
            None => format!(
                "{reference:?} names no work this host knows: it is not a change request \
                 `onevcs` opened, a session token it printed, a branch any checkout or run clone \
                 of a registered identity holds, or a commit one of those branches carries. \
                 `onevcs repos` lists the identities and `onevcs recoverable` lists the \
                 preserved branches"
            ),
        },
    })
}

/// The work, where an explicit repository admits it — and a refusal naming both
/// identities where it does not.
///
/// Silently widening to the identity the reference actually belongs to is the one
/// answer this must not give: a caller that named a repository is deciding something
/// about *that* repository, and an answer about another one reads exactly like an
/// answer about theirs.
fn in_scope(work: Work, reference: &str, within: Option<&str>) -> Result<Work> {
    match within {
        Some(key) if key != work.identity => Err(Error::Invalid {
            reason: format!(
                "{reference:?} names work in repository {found:?}, not in {key:?}; ask about it \
                 without naming a repository, or name the one it belongs to",
                found = work.identity,
            ),
        }),
        _ => Ok(work),
    }
}

/// The one candidate, or a refusal naming every one of them.
fn one(found: Vec<Work>, reference: &str, spelling: &str) -> Result<Work> {
    let named: Vec<String> = found
        .iter()
        .map(|work| format!("{} in identity {:?}", work.branch, work.identity))
        .collect();
    let mut found = found;
    if found.len() == 1 {
        return Ok(found.remove(0));
    }
    Err(Error::Invalid {
        reason: format!(
            "{reference:?} is an ambiguous {spelling}: {count} pieces of work answer to it — \
             {candidates}. Ask about one of them by a reference only it has: a session token, or \
             the URL of its change request",
            count = named.len(),
            candidates = named.join("; "),
        ),
    })
}

/// The work whose change request one URL names, and what its host attests where no
/// stream here records it.
fn change_url(
    registry: &Registry,
    url: &str,
    streams: &[Recorded],
    within: Option<&str>,
    attesting: Option<&dyn Hosting>,
) -> Result<(Work, Option<Attested>)> {
    let recorded = streams.iter().find(|record| {
        record.proofs.values().any(|proofs| {
            proofs
                .opened
                .as_ref()
                .is_some_and(|opened| opened.value.url == url)
        })
    });
    let Some(recorded) = recorded else {
        // Unresolvable rather than invalid, and one of the four: a URL nothing here
        // opened is a reference this host cannot resolve, which is what a consumer
        // falling back from one spelling to another routes on — unless the host the
        // repository is registered on attests that it landed.
        return match attesting {
            Some(hosting) => {
                attest(registry, url, hosting).map(|(work, attested)| (work, Some(attested)))
            }
            None => Err(unrecorded(url, "")),
        };
    };
    let branch = recorded.branch.clone().ok_or_else(|| Error::Invalid {
        reason: format!(
            "the event stream for {token:?} records the change request at {url} and names no \
             branch, so nothing here can tell which work it carries. `onevcs events {token}` is \
             what it does hold",
            token = recorded.token,
        ),
    })?;
    // A stream is a file written by whichever process produced it, so the branch it
    // names is input: it goes on to be handed to git as a ref, and one git would not
    // accept is refused by the conversion that decides branch names rather than met by
    // whichever command reached it first.
    let branch = Ref::try_from(branch).map_err(|reason| Error::Invalid {
        reason: format!(
            "the event stream for {token:?} records the change request at {url} as carrying \
             {reason}, so nothing here can look for it. `onevcs events {token}` is what that \
             stream holds",
            token = recorded.token,
        ),
    })?;
    // Whose the opening is, as the record-scoping rule reads it: the identity its event
    // was labelled with, or the repository its URL is in where it was labelled nobody.
    let scope = recorded
        .proofs
        .iter()
        .find(|(_, proofs)| {
            proofs
                .opened
                .as_ref()
                .is_some_and(|opened| opened.value.url == url)
        })
        .map(|(scope, _)| scope);
    let owner = scope.and_then(|scope| scope.identity_in(registry));
    let labelled = matches!(scope, Some(Scope::Labelled(_)));
    if let (Some(identity), true, false) = (&owner, labelled, branch_keyed(&recorded.token)) {
        return Ok((
            Work {
                identity: identity.clone(),
                branch,
            },
            None,
        ));
    }
    // A branch-keyed verb's stream is one per branch *name*, so whose work the URL is
    // decides only where to look: the identity is the one whose checkouts hold the
    // branch — the same search everything else here uses, narrowed to the repository
    // the caller named, or else to the one the opening names. Searching every identity
    // under an explicit repository would refuse a name two of them hold as ambiguous,
    // for an ambiguity the caller has already resolved.
    let mut found = by_branch(registry, &branch, within.or(owner.as_deref()))?;
    // A landed branch is retired from every place that held it, and a branch-keyed
    // verb's stream still carries no identity — so where nothing holds the branch, the
    // record of its landing is what answers: a retirement of it this host wrote after
    // the change request was opened, on the proof that its work reached the base.
    if found.is_empty() {
        let opened = recorded
            .proofs
            .values()
            .filter_map(|proofs| proofs.opened.as_ref())
            .find(|opened| opened.value.url == url);
        if let Some(opened) = opened {
            found = retired_landing(streams, &branch, &opened.at, Some(url), within);
        }
    }
    // Nothing found is not an ambiguity, and saying so is the whole of the difference:
    // the next move is to widen the question or to look for the branch, and "0 pieces
    // of work answer to it" tells a reader neither.
    if found.is_empty() {
        // The fourth, and the last: the record answered and nothing here holds what it
        // named, which leaves the reference unresolved exactly as an unknown commit does.
        // The two refusals above it stay `Error::Invalid`, because a stream this host
        // holds and cannot read is a malformed record rather than a reference nobody
        // knows — and a consumer that retried one as the other would route on a
        // misclassification.
        return Err(Error::UnresolvableReference {
            reference: url.to_owned(),
            reason: match within {
                Some(key) => format!(
                    "the change request at {url} carries branch {branch}, which no checkout or \
                     run clone of repository {key:?} holds; ask about it without naming a \
                     repository, or name the one it belongs to"
                ),
                None => format!(
                    "the change request at {url} carries branch {branch}, which no checkout or \
                     run clone of any registered identity holds, so nothing here can say which \
                     work it was. `onevcs recoverable` lists the preserved branches"
                ),
            },
        });
    }
    one(found, url, "change request").map(|work| (work, None))
}

/// The refusal for a change request no stream on this host records, saying `why` the
/// host did not settle it where the host was asked.
fn unrecorded(url: &str, why: &str) -> Error {
    Error::UnresolvableReference {
        reference: url.to_owned(),
        reason: format!(
            "no change request at {url} was opened through `onevcs` on this host, so nothing \
             here records which branch it carries{why}. Ask about the branch by name instead"
        ),
    }
}

/// Resolve a change request no stream on this host records through the host its
/// registered repository is on, accepting it only as a landing that host attests.
///
/// Work opened from another host's session, or before this host kept records, has no
/// opening here to name its branch — and a release hold waiting on it would wait for
/// ever. So the host is asked where it stands: a change request it reports merged into
/// the registered base, at a commit that base carries, resolves to its head branch in
/// that repository, with that commit as its landing — recorded here as a standings read
/// records one, so the record is what answers. Anything else — still open,
/// closed without merging, merged into another branch, or merged at a commit the base
/// does not carry — is still refused, as a reference naming no work here, with what the
/// host said; and so is one whose repository is not registered or whose host could not
/// be asked.
fn attest(registry: &Registry, url: &str, hosting: &dyn Hosting) -> Result<(Work, Attested)> {
    let refuse = |why: String| unrecorded(url, &format!(", and {why}"));
    let Ok(parsed) = crate::review::ChangeUrl::parse(url) else {
        return Err(unrecorded(url, ""));
    };
    let Ok(resolution) = store::resolve(registry, &parsed.identity) else {
        return Err(unrecorded(url, ""));
    };
    let Some(slug) = gh::slug(&resolution.key) else {
        return Err(refuse(format!(
            "{key:?} is not a {host} repository, so no host this build asks answers for it",
            key = resolution.key,
            host = gh::HOST,
        )));
    };
    let base = git::default_branch(&resolution.publication, "origin")?;
    let asked = ChangeId(parsed.number.clone());
    let _about = crate::usage::about(&resolution.key, None);
    let host = hosting
        .for_repo(&slug)
        .map_err(|error| refuse(format!("its host could not say where it stands: {error}")))?;
    let standing = host
        .change_standings(&base, std::slice::from_ref(&asked))
        .map_err(|error| refuse(format!("its host could not say where it stands: {error}")))?
        .standings
        .into_iter()
        .next()
        // The host's answer is input: one about another repository's change request of
        // the same number, or another change request of this one, is not about this one,
        // and is neither accepted nor recorded under its name.
        .filter(|standing| {
            crate::review::ChangeUrl::parse(standing.url.as_str()).is_ok_and(|answered| {
                answered.number == parsed.number
                    && answered.identity.eq_ignore_ascii_case(&parsed.identity)
            })
        })
        .ok_or_else(|| refuse("its host answered nothing about it".to_owned()))?;
    let commit = match &standing.state {
        crate::standings::ChangeState::Merged { into, commit, .. } if *into == base => commit,
        crate::standings::ChangeState::Merged { into, .. } => {
            return Err(refuse(format!(
                "its host reports it merged into {into}, not into {base}, the base of {key}, so \
                 it has not landed",
                key = resolution.key,
            )))
        }
        crate::standings::ChangeState::Closed { .. } => {
            return Err(refuse(format!(
                "its host reports it closed without merging, so it never landed on {base}"
            )))
        }
        _ => {
            return Err(refuse(format!(
                "its host reports it open and unmerged, so it has not landed on {base}"
            )))
        }
    };
    // The host's word is input, and it goes on to git as a revision: what is not an
    // object id names no commit, and one the base does not carry is no landing on it —
    // asked of the checkout every publication fast-forwards, once more after bringing
    // it up to the origin's base where it has not yet seen the merge.
    let on_base = |commit: &ObjectId| {
        vcs::base_commit(&resolution.publication, &base).is_some_and(|tip| {
            git::known_to_reach(&resolution.publication, commit.as_str(), &tip.0).unwrap_or(false)
        })
    };
    let landed = ObjectId::parse(&commit.0).filter(|commit| {
        on_base(commit)
            || (publish::fast_forward_publication(&resolution.publication, &base).is_ok()
                && on_base(commit))
    });
    let Some(commit) = landed else {
        return Err(refuse(format!(
            "its host reports it merged at {commit}, which {base} as {publication} has it does \
             not carry, so it is no landing there",
            commit = commit.0,
            publication = resolution.publication.display(),
        )));
    };
    let branch = Ref::try_from(standing.head_branch.clone()).map_err(|reason| Error::Invalid {
        reason: format!(
            "the host reports the change request at {url} merged from {reason}, so nothing here \
             can name the work it carried"
        ),
    })?;
    // Kept as the landing it is, the way a standings read keeps one, so what answers is
    // a record of it rather than the host's word alone.
    let commit = crate::host::Sha(commit.as_str().to_owned());
    let recorded =
        crate::standings::record_attested(registry, &resolution, host, &standing, &commit);
    let evidence = match recorded {
        true => landed::LandingEvidence::RecordedLanding { commit },
        false => landed::LandingEvidence::ChangeRequest {
            commit,
            change_url: standing.url.clone(),
        },
    };
    Ok((
        Work {
            identity: resolution.key,
            branch,
        },
        Attested {
            url: standing.url,
            evidence,
        },
    ))
}

/// Every identity holding a branch of this name.
fn by_branch(registry: &Registry, branch: &Ref, within: Option<&str>) -> Result<Vec<Work>> {
    let mut found = Vec::new();
    for identity in identities(registry, within) {
        let resolution = store::resolve(registry, &identity)?;
        let _reads = crate::checkout_reads::identity(&resolution.key)?;
        for path in workspace::checkouts_of(registry, &resolution)? {
            if git::is_repo(&path) && git::branch_exists(&path, branch) {
                found.push(Work {
                    identity: identity.clone(),
                    branch: branch.clone(),
                });
                break;
            }
        }
    }
    Ok(found)
}

/// Every branch of every identity that carries one commit.
///
/// The identity's own root base is not one of them: every branch that ever landed
/// is reachable from it, so answering with the base would report the repository
/// rather than the work.
fn by_commit(
    registry: &Registry,
    commit: &str,
    within: Option<&str>,
    notes: &mut Vec<String>,
) -> Result<Vec<Work>> {
    let mut found: Vec<Work> = Vec::new();
    // Read once and before a repository is opened, for the reason the landing read
    // above reads its own: a clone this search cannot read is named with the run it
    // belonged to, and a listing nobody got is refused rather than answered empty.
    let sessions = workspace::all()?;
    for identity in identities(registry, within) {
        let resolution = store::resolve(registry, &identity)?;
        let root = git::default_branch(&resolution.publication, "origin").ok();
        let _reads = crate::checkout_reads::identity(&resolution.key)?;
        for path in workspace::checkouts_of(registry, &resolution)? {
            if !git::is_repo(&path) || !git::has_commit(&path, &crate::host::Sha(commit.to_owned()))
            {
                continue;
            }
            // A clone this search cannot read answers for nothing and stops nothing:
            // the commit is being looked for across every copy of every identity, and
            // one torn copy must not turn a question about work held somewhere else
            // into a refusal.
            let branches = match git::branches(&path) {
                Ok(branches) => branches,
                Err(failure) => {
                    notes.push(unreadable(&path, &failure.to_string(), &sessions));
                    continue;
                }
            };
            for branch in branches {
                if root.as_deref() == Some(branch.as_str()) {
                    continue;
                }
                match git::is_ancestor(&path, commit, &branch) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(failure) => {
                        notes.push(unreadable(&path, &failure.to_string(), &sessions));
                        break;
                    }
                }
                // git's own ref listing, so its parser has already accepted every
                // name in it.
                let branch = Ref::from_git(branch);
                if found
                    .iter()
                    .any(|work| work.identity == identity && work.branch == branch)
                {
                    continue;
                }
                found.push(Work {
                    identity: identity.clone(),
                    branch,
                });
            }
        }
    }
    Ok(found)
}

/// One copy of an identity's work that git would not read, said the way a reader
/// meets it.
///
/// **Per session, and continuing.** An identity keeps a clone per run, and one of
/// them torn — six zero-byte loose objects is the shape it was found in — used to be
/// the failure of every read of that identity: the release answers for two unrelated
/// landed changes were refusals until a person found and repaired the clone. A
/// repository that cannot answer has not answered; it has not made the ones beside it
/// unreadable, and it is reported rather than raised.
///
/// It names the session whose clone it is where a record says so, because that is
/// what makes the finding actionable: the clone is that run's disposable copy, and
/// which run it belonged to says whether anything is lost with it.
///
/// The records are **handed in** rather than read here, and that is what stopped this
/// answering from a listing nobody got: it used to take `workspace::all().ok()`, so a
/// session directory this host could not read became a finding saying the clone
/// belongs to nobody. Naming whose run a torn clone is is the one thing this string
/// adds, and a reader that met *the copy at …* would go looking for a run the
/// records, had they been readable, name. The caller reads them once and propagates
/// the refusal.
fn unreadable(path: &Path, said: &str, sessions: &[workspace::Record]) -> String {
    let session = sessions
        .iter()
        .find(|record| record.clone == path)
        .map(|record| record.token.to_string());
    let whose = match session {
        Some(token) => format!("the run clone of session {token} at {}", path.display()),
        None => format!("the copy at {}", path.display()),
    };
    format!(
        "{whose} could not be read by git ({said}), so nothing it holds is in this answer; \
         every other copy of this identity's work was still read"
    )
}

/// Every identity with a registered checkout, in key order — or the one an explicit
/// repository named.
///
/// The filter is applied to the *resolved* identity key rather than to the spelling a
/// caller used, so `--repo` given as a path, an alias, an origin URL or the key itself
/// all narrow to the same identity.
fn identities(registry: &Registry, within: Option<&str>) -> Vec<String> {
    let mut keys: Vec<String> = registry
        .checkouts
        .values()
        .map(|checkout| checkout.identity.clone())
        .filter(|identity| within.is_none_or(|key| key == identity))
        .collect();
    keys.sort_unstable();
    keys.dedup();
    keys
}

impl Report {
    /// The report as a human reads it.
    pub fn render(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "work: {} [{}]\n",
            self.branch.name, self.identity.key
        ));
        out.push_str(&format!(
            "identity:\n  key: {}\n  publication checkout: {}\n  approvals: {}\n",
            self.identity.key,
            self.identity.publication_checkout.display(),
            spell_approvals(self.identity.approvals),
        ));
        match &self.session {
            Some(session) => out.push_str(&format!(
                "session:\n  token: {}\n  state: {} ({})\n  base: {}\n  clone: {}\n  worktree: {}\n",
                session.token,
                match session.state {
                    Lifecycle::Open => "open",
                    Lifecycle::Closed => "closed",
                },
                session.liveness.as_str(),
                session.base,
                session.clone.display(),
                session.worktree.display(),
            )),
            None => out.push_str("session: none recorded for this branch\n"),
        }
        out.push_str("branch:\n");
        out.push_str(&format!("  name: {}\n", self.branch.name));
        out.push_str(&format!("  base: {}\n", self.branch.base));
        if let Some(change_base) = &self.branch.change_base {
            out.push_str(&format!("  change base recorded: {change_base}\n"));
        }
        match self.branch.ahead {
            Some(ahead) => out.push_str(&format!(
                "  ahead of {}: {ahead} commit(s)\n",
                self.branch.base
            )),
            None => out.push_str("  ahead: unknown — nothing on this host holds the branch\n"),
        }
        out.push_str(&format!(
            "  provenance: {}\n",
            match self.branch.provenance {
                Some(BranchProvenance::Complete) => "complete",
                Some(BranchProvenance::IncompleteUnattested) => "incomplete (unattested)",
                Some(BranchProvenance::IncompleteAttested) => "incomplete (attested)",
                None => "unknown — nothing on this host holds the branch",
            }
        ));
        // Said whether or not it is there, because the question a reader of a
        // shutting-down host asks is whether the work would survive the machine going
        // away, and silence reads as "yes" exactly as readily as "no".
        match &self.branch.on_origin {
            Some(on_origin) => out.push_str(&format!(
                "  on origin: {} at {} — preserved, not published\n",
                on_origin.remote, on_origin.commit,
            )),
            None => out.push_str("  on origin: not preserved\n"),
        }
        if let Some(stack_base) = &self.branch.stack_base {
            let parents = stack_base
                .parents
                .iter()
                .map(|parent| format!("{}@{}", parent.branch, parent.head.0))
                .collect::<Vec<_>>()
                .join(", ");
            out.push_str(&format!(
                "  stack base: merges {parents} — drafted against, never landed\n"
            ));
        }
        if self.branch.holders.is_empty() {
            out.push_str("  held by: nothing this identity keeps work in\n");
        } else {
            out.push_str("  held by:\n");
            for holder in &self.branch.holders {
                let what = match holder.kind {
                    HolderKind::PublicationCheckout => "publication checkout".to_owned(),
                    HolderKind::RegisteredCheckout => "registered checkout".to_owned(),
                    HolderKind::RunClone => match &holder.session {
                        Some(token) => format!("run clone of session {token}"),
                        None => "run clone".to_owned(),
                    },
                };
                out.push_str(&format!("    {} ({what})\n", holder.path.display()));
            }
        }
        if let Some(retired) = &self.retired {
            out.push_str(&format!(
                "retired: {class} — {proof}; by {trigger} ({mode}) at {at}, from {tip}\n",
                class = retired.class.as_str(),
                proof = retired
                    .proof
                    .as_ref()
                    .map(crate::retire::RetirementProof::describe)
                    .unwrap_or_else(|| match retired.class {
                        crate::retire::RetirementClass::Keep => {
                            "discarded, its work never landed".to_owned()
                        }
                        _ => "reclaimed, its differences discarded".to_owned(),
                    }),
                trigger = retired.trigger.as_str(),
                mode = retired.mode.as_str(),
                at = String::from(retired.at.clone()),
                tip = retired.tip.0,
            ));
        }
        out.push_str("publication:\n");
        out.push_str(&format!(
            "  state: {}\n",
            spell_landing(self.publication.state)
        ));
        // Two lines rather than one, and the first is the line it always was: a
        // reader of this report is looking for the word, and the tier that decided it
        // is the sentence beside it rather than a qualifier bolted onto the answer.
        out.push_str(&format!(
            "  landed: {}\n",
            spell_landed(&self.publication.landed)
        ));
        out.push_str(&format!(
            "  decided by: {}\n",
            match &self.publication.landed {
                Landed::Yes { evidence } => format!(
                    "{tier} ({commit})",
                    tier = self.publication.landed.tier(),
                    commit = evidence.commit(),
                ),
                // The count belongs on this line rather than beside the word above:
                // what the reader is being told is what the record accounts for, and
                // "and 3 commit(s) of the branch are not in it" is the other half of
                // that sentence.
                Landed::InPart { evidence, unlanded } => format!(
                    "{tier} ({commit}), and {unlanded} commit(s) of the branch are not in it",
                    tier = self.publication.landed.tier(),
                    commit = evidence.commit(),
                ),
                other => other.tier().to_owned(),
            },
        ));
        out.push_str(&format!(
            "  change request: {}\n",
            self.publication
                .change_url
                .as_deref()
                .unwrap_or("none recorded")
        ));
        // Two lines about a draft, because they are two facts: what the host says
        // stands, and what this host's record says holds it.
        if let Some(held) = self.publication.held_as_draft {
            out.push_str(&format!(
                "  held as draft by the host: {}\n",
                if held { "yes" } else { "no" }
            ));
        }
        if let Some(reason) = &self.publication.draft {
            out.push_str(&format!(
                "  draft reason: {} — {}\n",
                reason.kind(),
                reason.because()
            ));
        }
        if let Some(described) = &self.publication.described {
            out.push_str(&format!(
                "  described: {}{}{}\n",
                described.at.0,
                described
                    .artifact
                    .as_ref()
                    .map(|id| format!(", body as artifact {}", id.0))
                    .unwrap_or_default(),
                described
                    .title
                    .as_ref()
                    .map(|title| format!(", titled {title:?}"))
                    .unwrap_or_default(),
            ));
        }
        out.push_str(&format!(
            "  merge policy: {}\n",
            policy::spell(self.publication.merge_policy)
        ));
        match &self.checks {
            ChecksReport::Unavailable { because } => {
                out.push_str(&format!("checks: unavailable — {because}\n"));
            }
            ChecksReport::Reported { checks, .. } if checks.is_empty() => {
                out.push_str("checks: none reported on this work\n");
            }
            ChecksReport::Reported { checks, sources } => {
                out.push_str("checks:\n");
                for check in checks {
                    out.push_str(&format!(
                        "  {}\t{}\t{}\t{}\t{}\n",
                        check.name,
                        spell_check_state(check.state),
                        check.status,
                        check.conclusion.as_deref().unwrap_or("-"),
                        if check.required {
                            "required"
                        } else {
                            "not required"
                        },
                    ));
                }
                out.push_str(&format!(
                    "  sources: {}\n",
                    sources
                        .iter()
                        .map(spell_source)
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }
        match &self.merge_path {
            Some(merge_path) => {
                out.push_str(&format!(
                    "merge path:\n  verdict: {}\n  recorded by: {}\n",
                    spell_verdict(merge_path.verdict),
                    merge_path.recorded_by
                ));
                if let Some(log) = &merge_path.log {
                    out.push_str(&format!("  log: {}\n", log.display()));
                }
            }
            None => out.push_str("merge path: no verdict recorded for this work\n"),
        }
        out.push_str("next:\n");
        match &self.next.command {
            Some(command) => out.push_str(&format!("  {command}\n")),
            None => out.push_str("  nothing advances this work\n"),
        }
        out.push_str(&format!("  because: {}\n", self.next.because));
        for note in &self.notes {
            out.push_str(&format!("note: {note}\n"));
        }
        out
    }
}

fn spell_landing(state: Landing) -> &'static str {
    match state {
        Landing::Landed => "landed",
        Landing::Queued => "queued",
        Landing::Open => "open",
        Landing::Closed => "closed without landing",
        Landing::Published => "published (the host could not be asked what became of it)",
        Landing::MaybeLanded => {
            "maybe landed (the base carries it and nothing records that it did)"
        }
        Landing::LandedInPart => "landed in part (the branch has gone on since)",
        Landing::NothingToPublish => "nothing to publish",
        Landing::Unpublished => "unpublished",
    }
}

fn spell_approvals(approvals: Approvals) -> &'static str {
    match approvals {
        Approvals::Required => "required",
        Approvals::None => "none",
    }
}

fn spell_verdict(verdict: Verdict) -> &'static str {
    match verdict {
        Verdict::Pass => "pass",
        Verdict::Fail => "fail",
        Verdict::Unrecorded => "a verdict this build does not read",
    }
}

fn spell_source(source: &CheckSource) -> &'static str {
    match source {
        CheckSource::StatusChecks => "status-checks",
        CheckSource::Actions => "actions",
        CheckSource::BranchRules => "branch-rules",
    }
}

/// The report is a *type's* serialization contract, and this is the only place it
/// can be held to one.
///
/// One of this crate's `#[cfg(test)]` modules, for the reason the others exist:
/// what it exercises is reachable no other way. `tests/e2e/accounting.rs`
/// drives the real CLI and holds its bytes to the goldens below, which is the half a
/// consumer meets — but a consumer also *reads* those bytes back, and the types that
/// answer for that are deliberately private, so proving they round-trip from outside
/// the crate would mean making a dozen of them public for a test's benefit. The two
/// halves read the same two files, so neither can drift from the other.
#[cfg(test)]
mod recorded_digest_bytes {
    use super::read_stream;

    /// Retirement verdicts are keyed on these bytes across builds sharing one state
    /// root. `Recorded` is private and its `Debug` reaches no output, so no journey can
    /// read them: the literal is what a build before `pushed` existed printed.
    #[test]
    fn a_record_debug_prints_the_bytes_builds_before_pushed_keyed_on() {
        let directory = tempfile::tempdir().expect("a directory");
        let record = read_stream(directory.path(), "t", &mut Vec::new());
        assert_eq!(
            format!("{record:?}"),
            "Recorded { token: \"t\", identity: None, branch: None, proofs: {}, draft: None, \
             lifted: None, described: None, on_origin: None, asked_the_host_to_land: false, \
             merge_path: None, superseded: [], retired: None, gaps: false }"
        );
    }
}

#[cfg(test)]
mod round_trip {
    use super::{DraftReason, Landing, Report, ReportVersion, StandingDraft, REPORT_VERSION};
    use serde_json::json;
    use serde_json::Value;

    /// The same bytes `tests/e2e/accounting.rs` holds the real CLI's output to.
    const FULL: &str = include_str!("../tests/golden/status-report-v13.json");
    const MINIMAL: &str = include_str!("../tests/golden/status-report-v13-minimal.json");

    /// One golden as the object a consumer parses.
    fn parsed(golden: &str) -> Value {
        serde_json::from_str(golden).expect("a golden is JSON")
    }

    #[test]
    fn both_checked_in_goldens_read_back_as_reports_and_write_themselves_again() {
        for (name, golden) in [("full", FULL), ("minimal", MINIMAL)] {
            let report: Report = serde_json::from_str(golden)
                .unwrap_or_else(|e| panic!("the {name} golden reads back as a report: {e}"));
            assert_eq!(
                serde_json::to_value(&report).expect("a report serializes"),
                parsed(golden),
                "the {name} golden and the report it reads back as disagree"
            );
        }

        // The values arrive as the validated shapes they were written from, rather
        // than as text a reader would have to check again.
        let full: Report = serde_json::from_str(FULL).expect("the full golden");
        assert_eq!(full.version, ReportVersion::current());
        assert_eq!(&*full.branch.name, "feature/full");
        assert_eq!(
            full.branch.change_base.as_deref(),
            Some("feature/below"),
            "a recorded change base reads back as the branch name it is"
        );
        assert_eq!(
            &*full.session.expect("the full golden names a session").token,
            "s-000000000000"
        );
        // A preserved branch reads back as both halves of the answer at once: where it
        // is, and the commit the origin carries it at. Either alone says nothing about
        // whether *this* work would survive the host going away.
        let on_origin = full
            .branch
            .on_origin
            .expect("the full golden names a preserved branch");
        assert!(on_origin.remote.ends_with("hosted.git"));
        assert_eq!(on_origin.commit.len(), 40);

        // …and a field the minimal golden omits reads back as absent rather than as
        // a value, which is the other half of writing it out only when it is held.
        // The word and the answer are one decision, so a golden cannot carry a
        // `state` that says one thing and a `landed` that says another.
        for (name, golden) in [("full", FULL), ("minimal", MINIMAL)] {
            let report: Report = serde_json::from_str(golden).expect("a golden reads back");
            assert_eq!(
                report.publication.state == Landing::Landed,
                report.publication.landed.is_landed(),
                "the {name} golden's publication state and its landing answer disagree"
            );
        }

        let minimal: Report = serde_json::from_str(MINIMAL).expect("the minimal golden");
        assert!(minimal.session.is_none());
        assert!(minimal.merge_path.is_none());
        assert!(minimal.branch.change_base.is_none());
        assert!(
            minimal.branch.on_origin.is_none(),
            "a report about a branch nothing preserved holds no origin, and the golden must \
             not name the key even as null"
        );
        assert!(minimal.publication.change_url.is_none());
        assert!(minimal.notes.is_empty());
        assert!(
            minimal.publication.draft.is_none(),
            "a report about a change nobody drafted holds no reason, and the golden must not \
             name the key even as null"
        );
    }

    #[test]
    fn a_recorded_draft_reason_round_trips_and_an_absent_one_is_omitted() {
        // The field exists because a draft change request on the host says that it is
        // one and never why, so what a consumer gets out of the document has to be the
        // whole reason — every field, through the conversions that decide them — rather
        // than prose it would have to parse back.
        let full: Report = serde_json::from_str(FULL).expect("the full golden");
        let held = full
            .publication
            .draft
            .as_ref()
            .expect("the full golden's publication is the drafted one");
        let StandingDraft::Asked(DraftReason::AwaitingRelease {
            awaiting,
            target,
            reference,
            because,
        }) = held
        else {
            panic!("the full golden's draft awaits a release: {held:?}");
        };
        assert_eq!(awaiting, "github.com/acme-corp/upstream");
        assert_eq!(&**target, "crate");
        assert_eq!(reference, "feature/the-pinned-branch");
        assert_eq!(
            because,
            "the dependency is pinned to a branch until crate 2.0 is released"
        );
        // And it is a reason a publication could have carried, by the crate's own rule
        // rather than by this test restating it.
        held.checked().expect("the golden's reason is a usable one");

        // The draft held for review reads back as what it wrote, for each verdict, and
        // a record of one that says nothing of its checks is refused rather than
        // read as green.
        for checks in ["passed", "passed-with-skipped", "unchecked"] {
            let written = serde_json::json!({"kind": "kept-for-review", "checks": checks});
            let read: StandingDraft =
                serde_json::from_value(written.clone()).expect("a draft held for review");
            assert!(matches!(read, StandingDraft::KeptForReview(_)), "{read:?}");
            assert_eq!(serde_json::to_value(&read).expect("it writes"), written);
        }
        serde_json::from_value::<StandingDraft>(serde_json::json!({"kind": "kept-for-review"}))
            .expect_err("no verdict is not a verdict");

        // Present round-trips to the same bytes, and absent stays absent: writing the
        // key as `null` would hand a consumer that never heard of drafts a field, and
        // "nothing is holding this back" is not "the reason is null".
        assert_eq!(
            serde_json::to_value(&full).expect("a report serializes")["publication"]["draft"],
            parsed(FULL)["publication"]["draft"],
        );
        let minimal: Report = serde_json::from_str(MINIMAL).expect("the minimal golden");
        let written = serde_json::to_value(&minimal).expect("a report serializes");
        assert!(
            written["publication"].get("draft").is_none(),
            "an absent reason is omitted rather than written: {written}"
        );

        // A reason the document could not spell is refused where the document is read,
        // as every other validated value in this report is: `target` names a release
        // target, and one nothing could name is not a reason to render.
        for (field, unusable) in [
            ("target", "not a target name"),
            ("because", ""),
            ("reference", "feature/two\nlines"),
        ] {
            let mut document = parsed(FULL);
            document["publication"]["draft"][field] = Value::from(unusable);
            assert!(
                serde_json::from_value::<Report>(document).is_err(),
                "a {field} no publication could have carried is refused where the document is \
                 read, rather than rendered as though one had"
            );
        }
    }

    #[test]
    fn a_report_whose_two_landing_answers_disagree_is_refused_where_it_is_read() {
        // The word and the answer are one decision, and a document is where they could
        // come apart: `state` says the work landed and `landed` says it did not, or the
        // other way about. Neither is a report this reads.
        let in_part = json!({
            "state": "in-part",
            "evidence": {"tier": "trailer", "commit": "0f1e2d3"},
            "unlanded": 2,
        });
        let landed = json!({"state": "yes", "evidence": {"tier": "trailer", "commit": "0f1e2d3"}});
        for (state, landed) in [
            ("landed", json!({"state": "no"})),
            ("unpublished", landed.clone()),
            // …and the same rule for the word a *partial* landing fixes, in both
            // directions: a document may not claim one over an answer that is not
            // `in-part`, and may not carry an `in-part` answer under any other word.
            ("landed-in-part", json!({"state": "unknown"})),
            ("landed-in-part", landed),
            ("unpublished", in_part.clone()),
            ("landed", in_part),
        ] {
            let mut document = parsed(FULL);
            document["publication"]["state"] = Value::from(state);
            document["publication"]["landed"] = landed;
            let refusal = serde_json::from_value::<Report>(document)
                .expect_err("two answers to one question are not a report this reads")
                .to_string();
            assert!(
                refusal.contains("two answers to one question"),
                "the refusal says what disagreed: {refusal}"
            );
        }
    }

    #[test]
    fn a_report_declaring_a_version_this_build_does_not_read_is_refused_where_it_is_read() {
        // The number exists to be acted on, so a document this build cannot read is
        // refused at the boundary rather than read as the shape it is not.
        for declared in [0, REPORT_VERSION + 1, u32::MAX] {
            let mut document = parsed(FULL);
            document["version"] = Value::from(declared);
            let refusal = serde_json::from_value::<Report>(document)
                .expect_err("a version this build does not read is refused")
                .to_string();
            assert!(
                refusal.contains(&format!("declares version {declared}"))
                    && refusal.contains(&format!("this build reads version {REPORT_VERSION}")),
                "the refusal names neither the version nor the one this build reads: {refusal}"
            );
        }

        // A key nobody declared is refused for the same reason the registry document
        // refuses one: it is usually a typo for one that matters, and half-reading a
        // document is how a consumer acts on a field it never saw.
        let mut document = parsed(FULL);
        document["landed"] = Value::Bool(true);
        assert!(serde_json::from_value::<Report>(document).is_err());
    }

    #[test]
    fn a_retirement_reads_back_only_where_its_class_its_proof_and_its_mode_agree() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let proof = json!({"kind": "recorded-landing", "commit": sha});
        let retired = |class: &str, proof: Option<&Value>, mode: &str| {
            let mut document = parsed(FULL);
            document["retired"] = json!({
                "class": class,
                "trigger": "verb",
                "mode": mode,
                "at": "2026-01-01T00:00:00.000Z",
                "tip": sha,
            });
            if let Some(proof) = proof {
                document["retired"]["proof"] = proof.clone();
            }
            document
        };

        // The shapes a retirement is written in read back and write themselves again.
        for document in [
            retired("retirable", Some(&proof), "retire"),
            retired("superseded-with-changes", None, "reclaim"),
            retired("superseded-with-changes", None, "discard"),
            retired("keep", None, "discard"),
        ] {
            let report: Report =
                serde_json::from_value(document.clone()).expect("an agreeing retirement reads");
            assert_eq!(
                serde_json::to_value(&report).expect("a report serializes"),
                document
            );
        }

        // A discarded branch's work never landed, and its retirement never says it did.
        let discarded: Report =
            serde_json::from_value(retired("keep", None, "discard")).expect("a discard reads");
        let discarded = discarded.retired.expect("the retirement");
        assert_eq!(discarded.landed(Some(sha.to_owned())), None);

        // Every other combination is one no retirement is, and is refused where it is
        // read rather than handed on as a landing with no proof behind it.
        for document in [
            retired("retirable", None, "retire"),
            retired("superseded-with-changes", Some(&proof), "reclaim"),
            retired("superseded-with-changes", None, "retire"),
            retired("keep", None, "reclaim"),
            retired("keep", None, "retire"),
            retired("keep", None, "automatic"),
            retired("keep", Some(&proof), "discard"),
        ] {
            let refusal = serde_json::from_value::<Report>(document)
                .expect_err("a retirement whose fields disagree is refused")
                .to_string();
            assert!(refusal.contains("which no retirement is"), "{refusal}");
        }
    }
}
