//! The file-backed state is a stored contract, and this is its gate.
//!
//! A `FileVcs` or `FileHost` document outlives the process that wrote it and is
//! read by the next one — which makes it the same kind of thing as `onevcs`'s own
//! registry document, and it is held to the same three rules:
//!
//! 1. **It declares its version**, and a document declaring one this build does
//!    not read is refused by name rather than guessed at.
//! 2. **The bytes are checked in.** The goldens beside this file are what the
//!    crate writes, compared byte for byte, so a field that changes shape cannot
//!    reach a consumer without the diff saying so.
//! 3. **An empty field is omitted, and a present one round-trips.** A document is
//!    what a journey seeds by hand, so it must be possible to write down only the
//!    part of a scenario that matters — and a consumer reading a document written
//!    by a build that knew fewer fields must still read it.
//!
//! Which is why the version has a *range* rather than a value: the goldens are the
//! current version, and the documents beside them at the previous one are the
//! consumer's checked-in scenario, read here as that consumer's next run would read
//! it.

use onevcs::{
    ChangeSpec, DraftReason, FailureKind, Hosting, Landed, PublishOutcome, SessionRequest,
    TargetName, Vcs,
};
use onevcs_testing::{
    FileHost, FileVcs, HostState, VcsState, OLDEST_READABLE_VERSION, STATE_VERSION,
};

use crate::support::{full_host_state, full_vcs_state, Home};

/// What a provider with nothing seeded writes.
const VCS_EMPTY: &str = include_str!("../golden/vcs-state-v26-empty.json");
const HOST_EMPTY: &str = include_str!("../golden/host-state-v26-empty.json");
/// What a provider holding every field writes.
const VCS_FULL: &str = include_str!("../golden/vcs-state-v26.json");
const HOST_FULL: &str = include_str!("../golden/host-state-v26.json");
/// The same two scenarios as a build one version older wrote them.
///
/// Frozen rather than generated: these are not goldens — nothing writes them any
/// more — they are what a consumer already has checked in, and the whole point of
/// keeping the bytes is that this build reads what that build wrote rather than
/// what this one would have.
const VCS_PREVIOUS: &str = include_str!("../golden/vcs-state-v17.json");
const HOST_PREVIOUS: &str = include_str!("../golden/host-state-v17.json");
/// The same, as the build before that wrote them: the documents whose retirements
/// carry no cause, which version 17 is the adding of.
const VCS_V16: &str = include_str!("../golden/vcs-state-v16.json");
const HOST_V16: &str = include_str!("../golden/host-state-v16.json");
/// The same, as the build before that wrote them: the documents whose publications
/// name no `cancelled` failure, which version 16 is the widening of.
const VCS_V15: &str = include_str!("../golden/vcs-state-v15.json");
const HOST_V15: &str = include_str!("../golden/host-state-v15.json");
/// The same, as the build before that wrote them: the documents whose sessions carry
/// no conflict, which version 15 is the adding of.
const VCS_V14: &str = include_str!("../golden/vcs-state-v14.json");
const HOST_V14: &str = include_str!("../golden/host-state-v14.json");
/// The same, as the build before that wrote them: the documents with none of the
/// draft lifecycle's fields, which version 14 is the adding of.
const VCS_V13: &str = include_str!("../golden/vcs-state-v13.json");
const HOST_V13: &str = include_str!("../golden/host-state-v13.json");
/// The same, as the build before that wrote them: the documents whose preserved rows
/// carry no retirement classification, which version 13 is the adding of.
const VCS_V12: &str = include_str!("../golden/vcs-state-v12.json");
const HOST_V12: &str = include_str!("../golden/host-state-v12.json");
/// The same, as the build before that wrote them: the documents whose sessions carry
/// no labels and whose rows name no session, which version 12 is the adding of.
const VCS_V11: &str = include_str!("../golden/vcs-state-v11.json");
const HOST_V11: &str = include_str!("../golden/host-state-v11.json");
/// The same, as the build before that wrote them: the documents whose preserved rows
/// name no origin, which version 11 is the adding of.
const VCS_V10: &str = include_str!("../golden/vcs-state-v10.json");
const HOST_V10: &str = include_str!("../golden/host-state-v10.json");
/// The same, as the build before that wrote them: the documents whose preserved rows
/// name no `host-prerequisite` failure, which version 10 is the widening of.
const VCS_V9: &str = include_str!("../golden/vcs-state-v9.json");
const HOST_V9: &str = include_str!("../golden/host-state-v9.json");
/// The same, as the build before that wrote them: the documents whose draft reasons
/// name no kind, which version 9 is the carrying forward of.
const VCS_V8: &str = include_str!("../golden/vcs-state-v8.json");
const HOST_V8: &str = include_str!("../golden/host-state-v8.json");

/// Every optional key of a repository state, as the document spells it.
const VCS_OPTIONAL: &[&str] = &[
    "identities",
    "sessions",
    "session_identities",
    "session_labels",
    "preserved",
    "closed_sessions",
    "policy",
    "approvals",
    "drafts",
    "publications",
];
/// Every optional key of a host state, as the document spells it.
const HOST_OPTIONAL: &[&str] = &[
    "changes",
    "heads",
    "titles",
    "bodies",
    "drafts",
    "made_ready",
    "awaiting_checks",
    "checks_after_lift",
    "required_checks",
    "described",
    "checks",
    "check_logs",
    "check_sources",
    "merges",
    "merge_times",
    "review_comments",
    "replies",
    "review_charges",
    "closed",
    "deleted_branches",
    "head_checks",
    "ledger",
    "up_to_date_required",
    "allow_auto_merge",
    "armed",
    "check_readings",
    "check_readings_after_lift",
    "head_activity",
];

#[test]
fn an_empty_state_is_written_as_its_golden_and_omits_every_field_it_does_not_hold() {
    let home = Home::new();

    // Through the writer, not through a restatement of it: the golden is what the
    // crate actually puts on disk.
    FileVcs::create(home.path("vcs.json")).expect("a provider");
    FileHost::create(home.path("host.json")).expect("a provider");
    assert_eq!(
        std::fs::read_to_string(home.path("vcs.json")).expect("a document"),
        VCS_EMPTY,
        "the repository state a fresh provider writes is its checked-in golden"
    );
    assert_eq!(
        std::fs::read_to_string(home.path("host.json")).expect("a document"),
        HOST_EMPTY,
        "the host state a fresh provider writes is its checked-in golden"
    );

    // Omitted rather than empty, so a consumer that has never heard of a field is
    // not handed one — and a hand-written document need name only what it means.
    for key in VCS_OPTIONAL {
        assert!(
            !VCS_EMPTY.contains(key),
            "{key} holds nothing, so the document must not name it"
        );
    }
    for key in HOST_OPTIONAL {
        assert!(
            !HOST_EMPTY.contains(key),
            "{key} holds nothing, so the document must not name it"
        );
    }
    assert!(VCS_EMPTY.contains(&format!(r#""version": {STATE_VERSION}"#)));
    assert!(HOST_EMPTY.contains(&format!(r#""version": {STATE_VERSION}"#)));
    // The one field a host always names: it answers `authenticated_user` from it,
    // and a document that omitted it would describe a host that names nobody.
    assert!(HOST_EMPTY.contains(r#""authenticated_user": "onevcs-testing""#));
}

#[test]
fn a_populated_state_is_written_as_its_golden_and_reads_back_unchanged() {
    let home = Home::new();

    FileVcs::seeded(home.path("vcs.json"), full_vcs_state()).expect("a provider");
    FileHost::seeded(home.path("host.json"), full_host_state()).expect("a provider");
    assert_eq!(
        std::fs::read_to_string(home.path("vcs.json")).expect("a document"),
        VCS_FULL,
        "a repository state carrying every field is its checked-in golden"
    );
    assert_eq!(
        std::fs::read_to_string(home.path("host.json")).expect("a document"),
        HOST_FULL,
        "a host state carrying every field is its checked-in golden"
    );

    // Present means round-tripped: the values a journey seeded are the values a
    // second process reads back out of the bytes above.
    let vcs: VcsState = serde_json::from_str(VCS_FULL).expect("the golden reads back");
    let host: HostState = serde_json::from_str(HOST_FULL).expect("the golden reads back");
    assert_eq!(
        serde_json::to_value(&vcs).expect("re-serializes"),
        serde_json::to_value(full_vcs_state()).expect("re-serializes")
    );
    assert_eq!(
        serde_json::to_value(&host).expect("re-serializes"),
        serde_json::to_value(full_host_state()).expect("re-serializes")
    );
    for key in VCS_OPTIONAL {
        assert!(VCS_FULL.contains(key), "{key} is held, so it is written");
    }
    for key in HOST_OPTIONAL {
        assert!(HOST_FULL.contains(key), "{key} is held, so it is written");
    }
}

#[test]
fn a_document_declaring_a_version_this_build_does_not_read_is_refused_by_name() {
    let home = Home::new();
    let ahead = STATE_VERSION + 1;
    let behind = OLDEST_READABLE_VERSION - 1;

    // Both ends of the range, because they are two different things to do about it:
    // a version ahead of this build is a build to update, and one behind the floor —
    // version 1 described a provider that could not publish, and every session in it
    // would read back as open — is a scenario to re-seed. Neither is read.
    for declared in [ahead, behind] {
        for name in ["vcs.json", "host.json"] {
            let path = home.path(name);
            std::fs::write(&path, format!("{{\"version\": {declared}}}\n"))
                .expect("a written document");
            let refused = if name.starts_with("vcs") {
                FileVcs::create(&path).err().map(|e| e.to_string())
            } else {
                FileHost::create(&path).err().map(|e| e.to_string())
            }
            .unwrap_or_else(|| {
                panic!("a document at version {declared} is one nothing here reads")
            });
            assert!(
                refused.contains(&declared.to_string())
                    && refused.contains(&STATE_VERSION.to_string())
                    && refused.contains(name),
                "the refusal names the document, the version it declares, and the one this \
                 build reads: {refused}"
            );
        }
    }

    // A document that names no version at all is the one this build writes: a
    // scenario written by hand should not have to say which version it is at.
    let path = home.path("terse.json");
    std::fs::write(&path, "{}\n").expect("a written document");
    let terse = FileVcs::create(&path).expect("a document with no version");
    assert_eq!(terse.state().expect("readable").version, STATE_VERSION);
}

/// The same two scenarios as the build before a ledger could name `find_merged_changes`
/// wrote them.
const HOST_V25: &str = include_str!("../golden/host-state-v25.json");
const VCS_V25: &str = include_str!("../golden/vcs-state-v25.json");

#[test]
fn a_version_25_document_reads_as_it_was_and_is_written_back_at_this_one() {
    // A consumer's checked-in scenario, written by the build before a host could be asked
    // for every merged change request from one head: version 26 adds that question to the
    // words a ledger may name, and no field. So a version 25 document reads exactly as it
    // was, and the next write declares the version it now is.
    let home = Home::new();
    let host_path = home.path("host.json");
    let vcs_path = home.path("vcs.json");
    assert!(
        HOST_V25.contains(r#""version": 25"#) && !HOST_V25.contains("find_merged_changes"),
        "the previous document is the one that never asked, or it proves nothing"
    );
    std::fs::write(&vcs_path, VCS_V25).expect("a document a previous build wrote");
    std::fs::write(&host_path, HOST_V25).expect("a document a previous build wrote");
    FileVcs::create(&vcs_path).expect("the previous version reads");
    let host = FileHost::create(&host_path).expect("the previous version reads");
    let state = host.state().expect("readable");
    assert_eq!(state.version, STATE_VERSION);
    let previous: HostState = serde_json::from_str(HOST_V25).expect("the previous document");
    assert_eq!(state.ledger, previous.ledger, "nothing it recorded is lost");
    // Asked now, the question is recorded under its own name.
    let repo = host.for_repo("acme-corp/widgets").expect("a host");
    repo.find_merged_changes("feature/seeded", "main")
        .expect("it answers");
    let written = std::fs::read_to_string(&host_path).expect("a document");
    assert!(
        written.contains(&format!(r#""version": {STATE_VERSION}"#))
            && written.contains(r#""method": "find_merged_changes""#),
        "carried forward at this version, with the call it was asked: {written}"
    );
}

/// The same two scenarios as the build before a ledger could name `follow_checks` wrote
/// them.
const HOST_V24: &str = include_str!("../golden/host-state-v24.json");
const VCS_V24: &str = include_str!("../golden/vcs-state-v24.json");

#[test]
fn a_version_24_document_reads_as_it_was_and_is_written_back_at_this_one() {
    // A consumer's checked-in scenario, written by the build before a host could be asked
    // for a change request's checks after its watch ended: version 25 adds that question
    // to the words a ledger may name, and no field. So a version 24 document reads exactly
    // as it was, and the next write declares the version it now is.
    let home = Home::new();
    let host_path = home.path("host.json");
    let vcs_path = home.path("vcs.json");
    assert!(
        HOST_V24.contains(r#""version": 24"#) && !HOST_V24.contains("follow_checks"),
        "the previous document is the one that never asked, or it proves nothing"
    );
    std::fs::write(&vcs_path, VCS_V24).expect("a document a previous build wrote");
    std::fs::write(&host_path, HOST_V24).expect("a document a previous build wrote");
    FileVcs::create(&vcs_path).expect("the previous version reads");
    let host = FileHost::create(&host_path).expect("the previous version reads");
    let state = host.state().expect("readable");
    assert_eq!(state.version, STATE_VERSION);
    let previous: HostState = serde_json::from_str(HOST_V24).expect("the previous document");
    assert_eq!(state.ledger, previous.ledger, "nothing it recorded is lost");
    // Asked now, the question is recorded under its own name.
    let repo = host.for_repo("acme-corp/widgets").expect("a host");
    let change = state
        .changes
        .first()
        .expect("a seeded change request")
        .clone();
    repo.follow_checks(&[(change.id.clone(), change.head_sha.clone())])
        .expect("it answers");
    let written = std::fs::read_to_string(&host_path).expect("a document");
    assert!(
        written.contains(&format!(r#""version": {STATE_VERSION}"#))
            && written.contains(r#""method": "follow_checks""#),
        "carried forward at this version, with the call it was asked: {written}"
    );
}

/// The same two scenarios as the build before a ledger could name `merged_head` wrote
/// them.
const HOST_V23: &str = include_str!("../golden/host-state-v23.json");
const VCS_V23: &str = include_str!("../golden/vcs-state-v23.json");

#[test]
fn a_version_23_document_reads_as_it_was_and_is_written_back_at_this_one() {
    // A consumer's checked-in scenario, written by the build before a host could be asked
    // which head a change request merged at: version 24 adds that question to the words a
    // ledger may name, and no field. So a version 23 document reads exactly as it was,
    // and the next write declares the version it now is.
    let home = Home::new();
    let host_path = home.path("host.json");
    let vcs_path = home.path("vcs.json");
    assert!(
        HOST_V23.contains(r#""version": 23"#) && !HOST_V23.contains("merged_head"),
        "the previous document is the one that never asked, or it proves nothing"
    );
    std::fs::write(&vcs_path, VCS_V23).expect("a document a previous build wrote");
    std::fs::write(&host_path, HOST_V23).expect("a document a previous build wrote");
    FileVcs::create(&vcs_path).expect("the previous version reads");
    let host = FileHost::create(&host_path).expect("the previous version reads");
    let state = host.state().expect("readable");
    assert_eq!(state.version, STATE_VERSION);
    let previous: HostState = serde_json::from_str(HOST_V23).expect("the previous document");
    assert_eq!(state.ledger, previous.ledger, "nothing it recorded is lost");
    // Asked now, the question is recorded under its own name.
    let repo = host.for_repo("acme-corp/widgets").expect("a host");
    let change = state
        .changes
        .first()
        .expect("a seeded change request")
        .clone();
    repo.merged_head(&change).expect("it answers");
    let written = std::fs::read_to_string(&host_path).expect("a document");
    assert!(
        written.contains(&format!(r#""version": {STATE_VERSION}"#))
            && written.contains(r#""method": "merged_head""#),
        "carried forward at this version, with the call it was asked: {written}"
    );
}

/// The same two scenarios as the build before a host's checks moved per reading
/// wrote them.
const HOST_V22: &str = include_str!("../golden/host-state-v22.json");
const VCS_V22: &str = include_str!("../golden/vcs-state-v22.json");

#[test]
fn a_version_22_document_reads_as_a_host_whose_checks_hold_still_and_is_written_back_at_this_one() {
    // A consumer's checked-in scenario, written by the build before a draft's watch read
    // what is running on a head: version 23 is the adding of the checks each reading
    // reports in turn and of the host's answers about the work on a head. A version 22
    // document holds neither — so it reads as a host whose checks are the same at every
    // reading, and which reports nothing running beyond them.
    let home = Home::new();
    let host_path = home.path("host.json");
    let vcs_path = home.path("vcs.json");
    assert!(
        HOST_V22.contains(r#""version": 22"#)
            && !HOST_V22.contains("check_readings")
            && !HOST_V22.contains("head_activity"),
        "the previous document is the one with no script, or it proves nothing"
    );
    std::fs::write(&vcs_path, VCS_V22).expect("a document a previous build wrote");
    std::fs::write(&host_path, HOST_V22).expect("a document a previous build wrote");
    FileVcs::create(&vcs_path).expect("the previous version reads");
    let host = FileHost::create(&host_path).expect("the previous version reads");
    let state = host.state().expect("readable");
    assert_eq!(state.version, STATE_VERSION);
    assert!(state.check_readings.is_empty());
    assert!(state.head_activity.is_empty());
    let repo = host.for_repo("acme-corp/widgets").expect("a host");
    let change = state
        .changes
        .first()
        .expect("a seeded change request")
        .clone();
    let first = repo.change_checks(&change).expect("it answers").checks;
    let second = repo.change_checks(&change).expect("it answers").checks;
    assert_eq!(first, second, "the same checks at every reading");
    let activity = repo.head_activity(&change).expect("it answers");
    assert_eq!(activity.head, change.head_sha);
    assert!(activity.in_progress.is_empty() && activity.complete);
    let written = std::fs::read_to_string(&host_path).expect("a document");
    assert!(
        written.contains(&format!(r#""version": {STATE_VERSION}"#))
            && !written.contains("check_readings")
            && !written.contains(r#""head_activity": {"#),
        "carried forward at this version, spelling only what it holds: {written}"
    );
}

/// The same two scenarios as the build before an elapsed watch could arm a merge
/// wrote them.
const HOST_V21: &str = include_str!("../golden/host-state-v21.json");
const VCS_V21: &str = include_str!("../golden/vcs-state-v21.json");

#[test]
fn a_version_21_document_reads_as_a_host_that_arms_nothing_and_is_written_back_at_this_one() {
    // A consumer's checked-in scenario, written by the build before a watch that elapsed
    // could leave a change armed: version 22 is the adding of a host's up-to-date
    // requirement, its auto-merge setting and the merges it holds armed, and of a failed
    // publication's armed merge. A version 21 document holds none of them — so it reads
    // as a host that requires no up-to-date branch, allows auto-merge and holds nothing
    // armed, and its publications as ones that armed nothing.
    let home = Home::new();
    let host_path = home.path("host.json");
    let vcs_path = home.path("vcs.json");
    assert!(
        HOST_V21.contains(r#""version": 21"#)
            && !HOST_V21.contains("armed")
            && !VCS_V21.contains("armed"),
        "the previous documents are the ones with nothing armed, or they prove nothing"
    );
    std::fs::write(&vcs_path, VCS_V21).expect("a document a previous build wrote");
    std::fs::write(&host_path, HOST_V21).expect("a document a previous build wrote");
    let vcs = FileVcs::create(&vcs_path).expect("the previous version reads");
    let host = FileHost::create(&host_path).expect("the previous version reads");
    let state = host.state().expect("readable");
    assert_eq!(state.version, STATE_VERSION);
    assert!(!state.up_to_date_required);
    assert!(state.allow_auto_merge);
    assert!(state.armed.is_empty());
    let repository = vcs.state().expect("readable");
    assert!(repository.publications.iter().all(|publication| matches!(
        &publication.outcome,
        PublishOutcome::Failed { armed: None, .. }
            | PublishOutcome::Merged(_)
            | PublishOutcome::ChangeOpen(_)
            | PublishOutcome::ChangeDraft(_)
            | PublishOutcome::ChangeReviewDraft(_)
            | PublishOutcome::ChangeReviewDraftUnchecked(_)
            | PublishOutcome::Queued(_)
            | PublishOutcome::NothingToPublish
    )));
    let repo = host.for_repo("acme-corp/widgets").expect("a host");
    assert!(!repo.requires_up_to_date("main").expect("it answers"));
    assert!(repo.allows_auto_merge().expect("it answers"));
    let written = std::fs::read_to_string(&host_path).expect("a document");
    assert!(
        written.contains(&format!(r#""version": {STATE_VERSION}"#))
            && !written.contains("up_to_date_required")
            && !written.contains("allow_auto_merge")
            && !written.contains(r#""armed""#),
        "carried forward at this version, spelling only what it holds: {written}"
    );
}

/// The same two scenarios as the build before review feedback wrote them.
const HOST_V20: &str = include_str!("../golden/host-state-v20.json");
const VCS_V20: &str = include_str!("../golden/vcs-state-v20.json");

#[test]
fn a_version_20_document_reads_as_a_host_nobody_closed_anything_on_and_is_written_back_at_this_one()
{
    // A consumer's checked-in scenario, written by the build before a stack's landings:
    // version 21 is the adding of a host's closings, deleted branches, per-head checks
    // and call ledger, and a version 20 document holds none of them — which is what that
    // build recorded. So it reads as a host on which nothing was closed or deleted and
    // which has answered no call, and the next write declares this version.
    let home = Home::new();
    let host_path = home.path("host.json");
    assert!(
        HOST_V20.contains(r#""version": 20"#) && !HOST_V20.contains("ledger"),
        "the previous document is the one with no ledger, or it proves nothing"
    );
    std::fs::write(home.path("vcs.json"), VCS_V20).expect("a document a previous build wrote");
    std::fs::write(&host_path, HOST_V20).expect("a document a previous build wrote");
    FileVcs::create(home.path("vcs.json")).expect("the previous version reads");
    let host = FileHost::create(&host_path).expect("the previous version reads");
    let state = host.state().expect("readable");
    assert_eq!(state.version, STATE_VERSION);
    assert!(
        state.closed.is_empty()
            && state.deleted_branches.is_empty()
            && state.head_checks.is_empty()
            && state.ledger.is_empty()
    );
    let change = state.changes[0].id.clone();
    let read = host
        .for_repo("acme-corp/widgets")
        .expect("a host")
        .change_standings("main", std::slice::from_ref(&change))
        .expect("the host reads");
    assert_eq!(read.standings.len(), 1);
    let written = std::fs::read_to_string(&host_path).expect("a document");
    assert!(
        written.contains(&format!(r#""version": {STATE_VERSION}"#))
            && written.contains(r#""ledger""#)
            && !written.contains(r#""closed""#),
        "carried forward at this version, spelling only what it holds: {written}"
    );
}

const HOST_V19: &str = include_str!("../golden/host-state-v19.json");
const VCS_V19: &str = include_str!("../golden/vcs-state-v19.json");

#[test]
fn a_version_19_document_reads_as_a_host_holding_no_review_feedback_and_is_written_back_at_this_one(
) {
    // A consumer's checked-in scenario, written by the build before review feedback:
    // version 20 is the adding of it, and a version 19 document holds none — which is
    // what that build could hold. So its change requests read as carrying no comment,
    // and the next write declares this version and spells what it now holds.
    let home = Home::new();
    let host_path = home.path("host.json");
    assert!(
        HOST_V19.contains(r#""version": 19"#) && !HOST_V19.contains("review_comments"),
        "the previous document is the one with no review feedback, or it proves nothing"
    );
    std::fs::write(home.path("vcs.json"), VCS_V19).expect("a document a previous build wrote");
    std::fs::write(&host_path, HOST_V19).expect("a document a previous build wrote");
    FileVcs::create(home.path("vcs.json")).expect("the previous version reads");
    let host = FileHost::create(&host_path).expect("the previous version reads");
    let state = host.state().expect("readable");
    assert_eq!(state.version, STATE_VERSION);
    assert!(state.review_comments.is_empty() && state.replies.is_empty());

    let change = state.changes[0].id.clone();
    let repo = host.for_repo("acme-corp/widgets").expect("a host");
    let read = repo.review_comments(&change, None).expect("the host reads");
    assert!(read.comments.is_empty() && !read.unchanged, "{read:?}");
    host.add_comment(
        &change,
        onevcs_testing::HostComment {
            id: onevcs::CommentId("I1".to_owned()),
            kind: onevcs::CommentKind::Conversation,
            author: "reviewer".to_owned(),
            body: "After the bump.".to_owned(),
            url: "https://github.com/acme-corp/widgets/pull/1#issuecomment-1".to_owned(),
            created_at: "2026-10-10T00:00:00Z".to_owned(),
            updated_at: "2026-10-10T00:00:00Z".to_owned(),
            in_reply_to: None,
            revision: 0,
        },
    )
    .expect("a comment is added");
    let written = std::fs::read_to_string(&host_path).expect("a document");
    assert!(
        written.contains(&format!(r#""version": {STATE_VERSION}"#))
            && written.contains("review_comments")
            && !written.contains(r#""replies""#),
        "carried forward at this version, spelling only what it holds: {written}"
    );
}

#[test]
fn a_document_at_the_previous_version_reads_its_checks_and_merges_with_no_times_and_is_written_back_at_this_one(
) {
    // A consumer's checked-in scenario, written by the build before this one: the
    // version went up because a check may now carry when the host says it completed,
    // and a merge when it reached its base, and a version 17 document carries neither —
    // which is what that build recorded. So every check reads with `completed_at: None`
    // and the host answers no merge time, and the next write declares this version and
    // still omits both, as nothing is spelled that holds nothing.
    let home = Home::new();
    let host_path = home.path("host.json");
    let scenario: serde_json::Value =
        serde_json::from_str(HOST_PREVIOUS).expect("the previous document is JSON");
    assert_eq!(scenario["version"], 17);
    assert!(
        !HOST_PREVIOUS.contains("completed_at") && !HOST_PREVIOUS.contains("merge_times"),
        "the previous document is the one with no completion and no merge time, or it proves \
         nothing"
    );
    std::fs::write(home.path("vcs.json"), VCS_PREVIOUS).expect("a document a previous build wrote");
    std::fs::write(&host_path, HOST_PREVIOUS).expect("a document a previous build wrote");

    FileVcs::create(home.path("vcs.json")).expect("the previous version reads");
    let host = FileHost::create(&host_path).expect("the previous version reads");
    let state = host.state().expect("readable");
    assert_eq!(state.version, STATE_VERSION);
    let checks: Vec<_> = state.checks.values().flatten().collect();
    assert!(
        !checks.is_empty() && checks.iter().all(|check| check.completed_at.is_none()),
        "a check a previous build recorded reads as one whose completion it never said: \
         {checks:?}"
    );
    assert!(state.merge_times.is_empty());
    // The previous document holds change request 1 merged, and its host cannot say when.
    let repo = host.for_repo("acme-corp/widgets").expect("a host");
    let change = state.changes[0].clone();
    assert_eq!(repo.merge_time(&change).expect("the host answers"), None);

    // Writing it back — a change request opened on this host is a write — declares this
    // version and still spells neither field, since neither holds anything.
    repo.open_change(ChangeSpec {
        head: "feature/after-the-bump".to_owned(),
        base: "main".to_owned(),
        title: "feat: after the bump".to_owned(),
        body: None,
        draft: None,
        draft_awaiting_checks: false,
    })
    .expect("a change request opens");
    let written = std::fs::read_to_string(&host_path).expect("a document");
    assert!(
        written.contains(&format!(r#""version": {STATE_VERSION}"#))
            && !written.contains("completed_at")
            && !written.contains("merge_times"),
        "carried forward at this version, spelling nothing it does not hold: {written}"
    );

    // …and the host this build writes says when a merge it performs reached its base.
    let merged = repo
        .merge(&state.changes[1], onevcs::MergePolicy::ChangeDirect)
        .expect("the host merges");
    assert!(
        matches!(merged, onevcs::MergeOutcome::Merged(_)),
        "{merged:?}"
    );
    let time = repo
        .merge_time(&state.changes[1])
        .expect("the host answers")
        .expect("a merge this host performed has a time");
    assert!(
        time.len() == "2026-10-05T12:00:00.000Z".len() && time.ends_with('Z'),
        "{time}"
    );
}

#[test]
fn a_version_16_document_reads_its_retirements_with_no_cause_and_is_written_back_at_this_one() {
    // A consumer's checked-in scenario, written two builds back: the
    // version went up because a row's retirement now writes `cause`, the read that
    // failed for a branch kept as `unknown`, and a version 16 document's retirements
    // carry none — which is what they said, since that build named no failed read. So
    // each reads with `cause: None`, and the next write declares this version and
    // spells the key, `null`, as every key of a retirement is spelled.
    let home = Home::new();
    let vcs_path = home.path("vcs.json");
    let scenario: serde_json::Value =
        serde_json::from_str(VCS_V16).expect("the version 16 document is JSON");
    assert_eq!(scenario["version"], 16);
    let retirements: Vec<&serde_json::Value> = scenario["preserved"]
        .as_array()
        .expect("the previous document preserves rows")
        .iter()
        .filter_map(|row| row.get("retirement"))
        .collect();
    assert!(
        !retirements.is_empty() && retirements.iter().all(|r| r.get("cause").is_none()),
        "the previous document is the one whose retirements carry no cause, or it proves \
         nothing"
    );
    std::fs::write(&vcs_path, VCS_V16).expect("a document a previous build wrote");
    std::fs::write(home.path("host.json"), HOST_V16).expect("a document a previous build wrote");

    let vcs = FileVcs::create(&vcs_path).expect("the previous version reads");
    FileHost::create(home.path("host.json")).expect("the previous version reads");
    let state = vcs.state().expect("readable");
    assert_eq!(state.version, STATE_VERSION);
    let read: Vec<_> = state
        .preserved
        .iter()
        .filter_map(|row| row.retirement.as_ref())
        .collect();
    assert_eq!(read.len(), retirements.len());
    assert!(
        read.iter().all(|retirement| retirement.cause().is_none()),
        "a retirement a previous build recorded reads as naming no failed read: {read:?}"
    );

    vcs.open_session(SessionRequest {
        placement: onevcs::Placement::Shared,
        resume_bundle: None,
        worktree_of: None,
        repo: "widgets".to_owned(),
        branch: Some("feature/after-the-bump".to_owned()),
        branch_name: None,
        branch_prefix: None,
        base: None,
        execution_checkout: None,
        pool: None,
        overflow: None,
        labels: Default::default(),
        refuse_conflicts: false,
        caller_merges_base: false,
    })
    .expect("a session over the seeded repository");
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&vcs_path).expect("a document"))
            .expect("the written document is JSON");
    assert_eq!(written["version"], STATE_VERSION);
    let rewritten: Vec<&serde_json::Value> = written["preserved"]
        .as_array()
        .expect("the rows are carried forward")
        .iter()
        .filter_map(|row| row.get("retirement"))
        .collect();
    assert_eq!(rewritten.len(), retirements.len());
    assert!(
        rewritten
            .iter()
            .all(|retirement| retirement.get("cause") == Some(&serde_json::Value::Null)),
        "carried forward at this version with the cause spelled `null`: {written}"
    );
}

#[test]
fn a_version_15_document_keeps_its_failures_and_is_written_back_at_this_one() {
    // A consumer's checked-in scenario, written three builds back: the
    // version went up because a publication's failure may now name `cancelled`, and
    // nothing a version 15 document can hold changed spelling or meaning with it. So it
    // reads, every failure it recorded reads back as the kind it was, and the next
    // write declares this version and spells each of them exactly as it was spelled.
    let home = Home::new();
    let vcs_path = home.path("vcs.json");
    let scenario: serde_json::Value =
        serde_json::from_str(VCS_V15).expect("the version 15 document is JSON");
    assert_eq!(scenario["version"], 15);
    assert!(
        !VCS_V15.contains(r#""kind": "cancelled""#),
        "the previous document is the one that names no cancellation, or it proves nothing"
    );
    std::fs::write(&vcs_path, VCS_V15).expect("a document a previous build wrote");
    std::fs::write(home.path("host.json"), HOST_V15).expect("a document a previous build wrote");

    let vcs = FileVcs::create(&vcs_path).expect("the previous version reads");
    FileHost::create(home.path("host.json")).expect("the previous version reads");
    let state = vcs.state().expect("readable");
    assert_eq!(state.version, STATE_VERSION);
    let kinds: Vec<FailureKind> = state
        .publications
        .iter()
        .filter_map(|publication| match &publication.outcome {
            PublishOutcome::Failed { kind, .. } => Some(*kind),
            _ => None,
        })
        .collect();
    assert_eq!(
        kinds,
        vec![FailureKind::PushRejected, FailureKind::HostPrerequisite],
        "the failures a previous build recorded read back as the kinds they were"
    );

    vcs.open_session(SessionRequest {
        placement: onevcs::Placement::Shared,
        resume_bundle: None,
        worktree_of: None,
        repo: "widgets".to_owned(),
        branch: Some("feature/after-the-bump".to_owned()),
        branch_name: None,
        branch_prefix: None,
        base: None,
        execution_checkout: None,
        pool: None,
        overflow: None,
        labels: Default::default(),
        refuse_conflicts: false,
        caller_merges_base: false,
    })
    .expect("a session over the seeded repository");
    let written = std::fs::read_to_string(&vcs_path).expect("a document");
    assert!(
        written.contains(&format!(r#""version": {STATE_VERSION}"#))
            && written.contains(r#""kind": "push-rejected""#)
            && written.contains(r#""kind": "host-prerequisite""#),
        "carried forward at this version, spelled as it was: {written}"
    );

    // …and the kind version 16 added is what the writer spells beside them, as the
    // golden this build writes holds it.
    assert!(
        VCS_FULL.contains(r#""kind": "cancelled""#)
            && VCS_FULL.contains(&format!(r#""version": {STATE_VERSION}"#)),
        "the golden holds a cancelled publication at this version: {VCS_FULL}"
    );
}

#[test]
fn a_version_14_document_reads_its_sessions_as_opened_clean_and_is_written_back_at_this_one() {
    // A consumer's checked-in scenario, written four builds back: the
    // version went up because a session may now carry the merge it opened over, and a
    // version 14 document's sessions carry none — which is what they were, since that
    // build opened no session over a merge. So every one reads with `conflict: None`,
    // and is written back that way: omitted, as nothing is.
    let home = Home::new();
    let vcs_path = home.path("vcs.json");
    let scenario: serde_json::Value =
        serde_json::from_str(VCS_V14).expect("the version 14 document is JSON");
    assert_eq!(scenario["version"], 14);
    let sessions = scenario["sessions"]
        .as_array()
        .expect("the previous document holds sessions");
    assert!(
        !sessions.is_empty()
            && sessions
                .iter()
                .all(|session| session.get("conflict").is_none()),
        "the previous document is the one whose sessions carry no conflict, or it proves nothing"
    );
    std::fs::write(&vcs_path, VCS_V14).expect("a document a previous build wrote");
    std::fs::write(home.path("host.json"), HOST_V14).expect("a document a previous build wrote");

    let vcs = FileVcs::create(&vcs_path).expect("the previous version reads");
    FileHost::create(home.path("host.json")).expect("the previous version reads");
    let state = vcs.state().expect("readable");
    assert_eq!(state.version, STATE_VERSION);
    assert_eq!(state.sessions.len(), sessions.len());
    assert!(
        state
            .sessions
            .iter()
            .all(|session| session.conflict.is_none()),
        "a session written before the field opened clean: {:?}",
        state.sessions
    );
    let adopted = vcs
        .adopt_session(state.sessions[0].token.clone())
        .expect("the previous document's session is adopted");
    assert_eq!(adopted.conflict, None);

    vcs.open_session(SessionRequest {
        placement: onevcs::Placement::Shared,
        resume_bundle: None,
        worktree_of: None,
        repo: "widgets".to_owned(),
        branch: Some("feature/after-the-bump".to_owned()),
        branch_name: None,
        branch_prefix: None,
        base: None,
        execution_checkout: None,
        pool: None,
        overflow: None,
        labels: Default::default(),
        refuse_conflicts: false,
        caller_merges_base: false,
    })
    .expect("a session over the seeded repository");
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&vcs_path).expect("a document"))
            .expect("JSON");
    assert_eq!(written["version"], STATE_VERSION);
    assert!(
        written["sessions"]
            .as_array()
            .expect("sessions")
            .iter()
            .all(|session| session.get("conflict").is_none()),
        "what no session holds is written as nothing: {written}"
    );

    // …and the field this version added is what the writer spells when it holds
    // something, as the golden this build writes holds it.
    let full: VcsState = serde_json::from_str(VCS_FULL).expect("the golden reads back");
    assert!(
        full.sessions
            .iter()
            .any(|session| session.conflict.is_some()),
        "the golden holds a session's conflict: {VCS_FULL}"
    );
    for field in ["\"conflict\"", "\"base_commit\"", "\"branch_tip\""] {
        assert!(
            VCS_FULL.contains(field),
            "the golden holds {field}: {VCS_FULL}"
        );
    }
}

#[test]
fn a_version_13_document_publishes_under_the_lifecycle_and_is_written_back_at_this_one() {
    // A consumer's checked-in scenario, written four builds back: version 14 was
    // the bump the draft lifecycle needed, because it needs three host fields and two
    // policy fields, and a version 13 document carries none of them — which is what
    // it said, since that build drafted nothing it was not asked to. So it reads with
    // every one of them absent, and a publication over it takes the defaults those
    // absences mean: approvals required, the lifecycle on, and a host whose branch
    // protection names the checks it was seeded as required.
    let home = Home::new();
    let vcs_path = home.path("vcs.json");
    let host_path = home.path("host.json");
    let scenario: serde_json::Value =
        serde_json::from_str(VCS_V13).expect("the version 13 document is JSON");
    assert_eq!(scenario["version"], 13);
    for absent in ["approvals", "drafts"] {
        assert!(
            scenario.get(absent).is_none(),
            "the version 13 document is the one with no {absent}, or it proves nothing"
        );
    }
    for absent in ["awaiting_checks", "checks_after_lift", "required_checks"] {
        assert!(
            !HOST_V13.contains(absent),
            "the version 13 host document is the one with no {absent}, or it proves nothing"
        );
    }
    std::fs::write(&vcs_path, VCS_V13).expect("a document a build two back wrote");
    std::fs::write(&host_path, HOST_V13).expect("a document a build two back wrote");

    let vcs = FileVcs::create(&vcs_path).expect("version 13 reads");
    let host = FileHost::create(&host_path).expect("version 13 reads");
    let state = vcs.state().expect("readable");
    assert_eq!(state.version, STATE_VERSION);
    assert_eq!((state.approvals, state.drafts), (None, None));
    let read = host.state().expect("readable");
    assert!(read.awaiting_checks.is_empty() && read.checks_after_lift.is_empty());
    assert_eq!(read.required_checks, None);

    vcs.open_session(SessionRequest {
        placement: onevcs::Placement::Shared,
        resume_bundle: None,
        worktree_of: None,
        repo: "widgets".to_owned(),
        branch: Some("feature/after-the-bump".to_owned()),
        branch_name: None,
        branch_prefix: None,
        base: None,
        execution_checkout: None,
        pool: None,
        overflow: None,
        labels: Default::default(),
        refuse_conflicts: false,
        caller_merges_base: false,
    })
    .expect("a session over the seeded repository");
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&vcs_path).expect("a document"))
            .expect("JSON");
    assert_eq!(written["version"], STATE_VERSION);
    assert!(
        written.get("approvals").is_none() && written.get("drafts").is_none(),
        "what nobody set is written as nothing: {written}"
    );

    // …and the fields this version added are what the writer spells when they hold
    // something, as the goldens this build writes hold them.
    for field in ["\"approvals\"", "\"drafts\"", "\"change-review-draft\""] {
        assert!(
            VCS_FULL.contains(field),
            "the golden holds {field}: {VCS_FULL}"
        );
    }
    for field in [
        "\"awaiting_checks\"",
        "\"checks_after_lift\"",
        "\"required_checks\"",
    ] {
        assert!(
            HOST_FULL.contains(field),
            "the golden holds {field}: {HOST_FULL}"
        );
    }
}

#[test]
fn a_version_12_document_reads_its_rows_as_unclassified_and_is_written_back_at_this_one() {
    // A consumer's checked-in scenario, written five builds back: the
    // version went up because a preserved row may now carry its retirement
    // classification, and a version 12 document's rows carry none — which is what they
    // said, since that build had none to record. So it reads, its rows read back with
    // no classification rather than an invented one, and the next write declares this
    // version and still writes none: no provider here classifies a row.
    let home = Home::new();
    let vcs_path = home.path("vcs.json");
    let host_path = home.path("host.json");
    let scenario: serde_json::Value =
        serde_json::from_str(VCS_V12).expect("the previous document is JSON");
    assert_eq!(scenario["version"], 12);
    assert!(
        !VCS_V12.contains("retirement"),
        "the previous document is the one whose rows carry no retirement, or it proves nothing"
    );
    std::fs::write(&vcs_path, VCS_V12).expect("a document a previous build wrote");
    std::fs::write(&host_path, HOST_V12).expect("a document a previous build wrote");

    let vcs = FileVcs::create(&vcs_path).expect("the previous version reads");
    FileHost::create(&host_path).expect("the previous version reads");
    let state = vcs.state().expect("readable");
    assert_eq!(state.version, STATE_VERSION);
    assert_eq!(state.preserved.len(), 1);
    assert_eq!(state.preserved[0].retirement, None);
    assert!(
        state.preserved[0].session.is_some() && state.preserved[0].on_origin.is_some(),
        "what version 12 recorded reads back beside what it did not: {:?}",
        state.preserved[0]
    );

    vcs.open_session(SessionRequest {
        placement: onevcs::Placement::Shared,
        resume_bundle: None,
        worktree_of: None,
        repo: "widgets".to_owned(),
        branch: Some("feature/after-the-bump".to_owned()),
        branch_name: None,
        branch_prefix: None,
        base: None,
        execution_checkout: None,
        pool: None,
        overflow: None,
        labels: Default::default(),
        refuse_conflicts: false,
        caller_merges_base: false,
    })
    .expect("a session over the seeded repository");
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&vcs_path).expect("a document"))
            .expect("JSON");
    assert_eq!(written["version"], STATE_VERSION);
    assert!(
        written["preserved"][0].get("retirement").is_none(),
        "a row nothing classified is written without a classification: {written}"
    );
    assert_eq!(
        written["preserved"][0]["on_origin"],
        scenario["preserved"][0]["on_origin"]
    );

    // …and the field this version added is what the writer spells when a row holds
    // one, as the golden this build writes holds it.
    assert!(
        VCS_FULL.contains(r#""retirement""#)
            && VCS_FULL.contains(r#""class": "superseded-with-changes""#)
            && VCS_FULL.contains(&format!(r#""version": {STATE_VERSION}"#)),
        "the golden holds a classified row at this version: {VCS_FULL}"
    );
}

#[test]
fn a_version_11_document_reads_its_rows_as_unlabelled_and_is_written_back_at_this_one() {
    // A consumer's checked-in scenario, written two builds back: the
    // version went up because a session may now be opened with labels, and a
    // preserved row names the session that answers for it and carries that session's
    // labels. A version 11 document recorded neither, so its rows read as rows that
    // name no session and carry no labels — which is what they were — and the next
    // write declares this version, keeps every field it had, and adds the labels of
    // the session it opened.
    let home = Home::new();
    let vcs_path = home.path("vcs.json");
    let host_path = home.path("host.json");
    let scenario: serde_json::Value =
        serde_json::from_str(VCS_V11).expect("the previous document is JSON");
    assert_eq!(scenario["version"], 11);
    assert!(
        !VCS_V11.contains("session_labels")
            && scenario["preserved"][0].get("session").is_none()
            && scenario["preserved"][0].get("labels").is_none(),
        "the previous document is the one whose rows name no session and carry no \
         labels, or it proves nothing"
    );
    std::fs::write(&vcs_path, VCS_V11).expect("a document a previous build wrote");
    std::fs::write(&host_path, HOST_V11).expect("a document a previous build wrote");

    let vcs = FileVcs::create(&vcs_path).expect("the previous version reads");
    FileHost::create(&host_path).expect("the previous version reads");
    let state = vcs.state().expect("readable");
    assert_eq!(state.version, STATE_VERSION);
    assert!(state.session_labels.is_empty());
    assert_eq!(state.preserved.len(), 1);
    assert_eq!(state.preserved[0].session, None);
    assert!(state.preserved[0].labels.is_empty());
    assert!(
        state.preserved[0].on_origin.is_some(),
        "what version 11 recorded reads back beside what it did not: {:?}",
        state.preserved[0]
    );

    // The next write carries it forward at this version and records what this
    // version added for the session it opened.
    vcs.open_session(SessionRequest {
        placement: onevcs::Placement::Shared,
        resume_bundle: None,
        worktree_of: None,
        repo: "widgets".to_owned(),
        branch: Some("feature/after-the-bump".to_owned()),
        branch_name: None,
        branch_prefix: None,
        base: None,
        execution_checkout: None,
        pool: None,
        overflow: None,
        labels: std::collections::BTreeMap::from([("run".to_owned(), "r-7".to_owned())]),
        refuse_conflicts: false,
        caller_merges_base: false,
    })
    .expect("a session over the seeded repository");
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&vcs_path).expect("a document"))
            .expect("JSON");
    assert_eq!(written["version"], STATE_VERSION);
    assert_eq!(written["session_labels"]["s-testing-2"]["run"], "r-7");
    assert_eq!(
        written["preserved"][0]["on_origin"],
        scenario["preserved"][0]["on_origin"]
    );
    assert!(
        written["preserved"][0]
            .get("session")
            .is_some_and(|s| s.is_null())
            && written["preserved"][0]["labels"] == serde_json::json!({}),
        "a row this build writes says it names no session, rather than saying nothing: \
         {written}"
    );

    // …and the fields this version added are what the writer spells, as the golden
    // this build writes holds them.
    assert!(
        VCS_FULL.contains(r#""session_labels""#)
            && VCS_FULL.contains(r#""session": "s-testing-1""#)
            && VCS_FULL.contains(&format!(r#""version": {STATE_VERSION}"#)),
        "the golden holds a labelled session and a row naming it at this version: {VCS_FULL}"
    );
}

#[test]
fn a_version_10_document_reads_its_rows_with_no_origin_and_is_written_back_at_this_one() {
    // A consumer's checked-in scenario, written two builds back: the version went up
    // there because a preserved row may now say where `onevcs preserve` put
    // its branch on the origin, and a version 10 document's rows say nothing about one
    // — which is what they said, since that build had no verb that could put a branch
    // there. So it reads, its rows read back with no origin rather than with a guessed
    // one, and the next write declares this version.
    let home = Home::new();
    let vcs_path = home.path("vcs.json");
    let host_path = home.path("host.json");
    assert!(
        VCS_V10.contains(r#""version": 10"#) && !VCS_V10.contains("on_origin"),
        "the version 10 document is the one written before a row could name an origin"
    );
    std::fs::write(&vcs_path, VCS_V10).expect("a document a previous build wrote");
    std::fs::write(&host_path, HOST_V10).expect("a document a previous build wrote");

    let vcs = FileVcs::create(&vcs_path).expect("the version 10 document reads");
    FileHost::create(&host_path).expect("the version 10 document reads");
    let state = vcs.state().expect("readable");
    assert_eq!(state.version, STATE_VERSION);
    assert_eq!(
        state.preserved[0].on_origin, None,
        "a row a build with no preserving verb wrote names no origin: {:?}",
        state.preserved[0]
    );

    // The next write declares this version, and still names no origin for that row:
    // reading a document forward must not invent an answer it never gave.
    vcs.open_session(SessionRequest {
        placement: onevcs::Placement::Shared,
        resume_bundle: None,
        worktree_of: None,
        repo: "widgets".to_owned(),
        branch: Some("feature/after-the-bump".to_owned()),
        branch_name: None,
        branch_prefix: None,
        base: None,
        execution_checkout: None,
        pool: None,
        overflow: None,
        labels: Default::default(),
        refuse_conflicts: false,
        caller_merges_base: false,
    })
    .expect("a session over the seeded repository");
    let written = std::fs::read_to_string(&vcs_path).expect("a document");
    assert!(
        written.contains(&format!(r#""version": {STATE_VERSION}"#))
            && !written.contains("on_origin"),
        "the carried-forward document declares this version and invents no origin: {written}"
    );

    // …and the field version 11 added is what the writer spells when a row holds one,
    // as the golden this build writes holds it.
    assert!(
        VCS_FULL.contains(r#""on_origin""#)
            && VCS_FULL.contains(&format!(r#""version": {STATE_VERSION}"#)),
        "the golden holds a preserved row on its origin at this version: {VCS_FULL}"
    );
}

#[test]
fn a_version_9_document_keeps_its_failures_and_is_written_back_at_this_one() {
    // A consumer's checked-in scenario, written two builds back: the version went up
    // there because a publication's failure may name `host-prerequisite`, and nothing a
    // version 9 document can hold changed spelling or meaning with it. So it reads, a
    // failure it recorded reads back as the same kind, and the next write declares this
    // version and spells that failure exactly as it was spelled.
    let home = Home::new();
    let vcs_path = home.path("vcs.json");
    let host_path = home.path("host.json");
    let mut scenario: serde_json::Value =
        serde_json::from_str(VCS_V9).expect("the version 9 document is JSON");
    assert_eq!(scenario["version"], 9);
    assert!(!VCS_V9.contains("host-prerequisite"));
    // The failure a version 9 build wrote for a push its merge path refused, added by
    // hand the way a consumer's scenario seeds one.
    scenario["publications"]
        .as_array_mut()
        .expect("the previous document holds publications")
        .push(serde_json::json!({
            "session": "s-testing-1",
            "branch": "feature/seeded",
            "policy": "local-direct",
            "outcome": {"failed": {
                "kind": "push-rejected",
                "reason": "push rejected: the hook found a secret in the diff",
            }},
        }));
    std::fs::write(
        &vcs_path,
        serde_json::to_string_pretty(&scenario).expect("a document"),
    )
    .expect("a document a previous build wrote");
    std::fs::write(&host_path, HOST_V9).expect("a document a previous build wrote");

    let vcs = FileVcs::create(&vcs_path).expect("the version 9 document reads");
    FileHost::create(&host_path).expect("the version 9 document reads");
    let state = vcs.state().expect("readable");
    assert_eq!(state.version, STATE_VERSION);
    assert_eq!(state.publications.len(), 2);
    assert!(
        matches!(
            state.publications[1].outcome,
            PublishOutcome::Failed {
                kind: FailureKind::PushRejected,
                ..
            }
        ),
        "a failure a previous build recorded reads back as the kind it was: {:?}",
        state.publications[1]
    );

    // The next write carries it forward at this version, spelled as it was.
    vcs.open_session(SessionRequest {
        placement: onevcs::Placement::Shared,
        resume_bundle: None,
        worktree_of: None,
        repo: "widgets".to_owned(),
        branch: Some("feature/after-the-bump".to_owned()),
        branch_name: None,
        branch_prefix: None,
        base: None,
        execution_checkout: None,
        pool: None,
        overflow: None,
        labels: Default::default(),
        refuse_conflicts: false,
        caller_merges_base: false,
    })
    .expect("a session over the seeded repository");
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&vcs_path).expect("a document"))
            .expect("a document is JSON");
    assert_eq!(written["version"], STATE_VERSION);
    assert_eq!(
        written["publications"][1]["outcome"]["failed"]["kind"],
        "push-rejected"
    );

    // …and the kind this version added is what the writer spells beside it, as the
    // golden this build writes holds both.
    assert!(
        VCS_FULL.contains(r#""kind": "push-rejected""#)
            && VCS_FULL.contains(r#""kind": "host-prerequisite""#)
            && VCS_FULL.contains(&format!(r#""version": {STATE_VERSION}"#)),
        "the golden holds a failure of each vocabulary at this version: {VCS_FULL}"
    );
}

#[test]
fn a_version_8_document_is_read_and_written_back_at_this_one() {
    // A consumer's checked-in scenario, written two builds back: the version went up
    // there because a draft reason gained a `kind` and the host gained the
    // descriptions it was handed, and a bump that refused every scenario already
    // written would make every consumer's suite the thing that has to change.
    let home = Home::new();
    let host_path = home.path("host.json");
    let vcs_path = home.path("vcs.json");
    std::fs::write(&host_path, HOST_V8).expect("a document a previous build wrote");
    std::fs::write(&vcs_path, VCS_V8).expect("a document a previous build wrote");
    assert!(
        HOST_V8.contains(r#""version": 8"#)
            && HOST_V8.contains(r#""drafts""#)
            && !HOST_V8.contains(r#""kind""#)
            && !HOST_V8.contains(r#""described""#),
        "the previous document is the one whose draft reason names no kind and that \
         holds no description, or it proves nothing"
    );

    let host = FileHost::create(&host_path).expect("the previous version reads");
    let vcs = FileVcs::create(&vcs_path).expect("the previous version reads");

    // Read as the shape this build writes, with everything it did hold intact.
    let state = host.state().expect("readable");
    assert_eq!(state.version, STATE_VERSION);
    assert_eq!(state.authenticated_user, "seeded-user");
    // The seeded identity reads back as the identity it names, past the two fields
    // the previous build wrote beside it, which nothing infers anything from any more.
    let repository = vcs.state().expect("readable");
    assert_eq!(repository.identities.len(), 1);
    assert_eq!(
        repository.identities[0].origin,
        "github.com/acme-corp/widgets"
    );
    assert_eq!(state.changes.len(), 2);
    assert_eq!(
        state.titles[&state.changes[0].id],
        "feat: the seeded change"
    );
    let carried = &state.checks[&state.changes[0].id];
    assert_eq!(carried.len(), 2);
    // Everything the previous document did hold reads back unchanged, the commit its
    // host attached a check to and the reason a change was drafted with included —
    // and that reason, which the previous build wrote without a kind, reads as the one
    // kind there was, with its four fields as they were.
    assert_eq!(carried[0].head, Some(onevcs::Sha("def456".to_owned())));
    assert_eq!(
        state.drafts[&state.changes[1].id],
        DraftReason::AwaitingRelease {
            awaiting: "github.com/acme-corp/widgets".to_owned(),
            target: TargetName::try_from("crate".to_owned()).expect("a target name"),
            reference: "feature/the-pinned-branch".to_owned(),
            because: "the dependency is pinned to a branch until its release arrives".to_owned(),
        },
        "a reason the previous build wrote without a kind reads as the one kind there was"
    );
    assert!(
        state.described.is_empty(),
        "a previous build could describe nothing, and its document says so by holding none"
    );
    assert_eq!(repository.version, STATE_VERSION);
    assert_eq!(repository.sessions.len(), 1);
    assert_eq!(repository.publications.len(), 1);
    assert_eq!(
        repository.preserved[0].landed,
        Landed::No,
        "everything the previous document did hold reads back unchanged: {:?}",
        repository.preserved[0]
    );

    // …and the next thing that writes writes this version, with the new field in it:
    // a document carried forward is carried forward, rather than read one way and
    // stored as something no build declares.
    let drafted = "## Why\n\nBecause the reviewer has to read something.\n";
    let held = DraftReason::AwaitingRelease {
        awaiting: "github.com/acme-corp/upstream".to_owned(),
        target: TargetName::try_from("crate".to_owned()).expect("a target name"),
        reference: "feature/the-pinned-branch".to_owned(),
        because: "the pin moves when the release lands".to_owned(),
    };
    let opened = host
        .for_repo(onevcs_testing::DEFAULT_SLUG)
        .expect("a host for the repository")
        .open_change(ChangeSpec {
            head: "feature/after-the-bump".to_owned(),
            base: "main".to_owned(),
            title: "feat: the change opened after the bump".to_owned(),
            body: Some(drafted.to_owned()),
            draft: Some(held.clone()),
            draft_awaiting_checks: false,
        })
        .expect("the change request opens");
    vcs.open_session(SessionRequest {
        placement: onevcs::Placement::Shared,
        resume_bundle: None,
        worktree_of: None,
        repo: "widgets".to_owned(),
        branch: Some("feature/after-the-bump".to_owned()),
        branch_name: None,
        branch_prefix: None,
        base: None,
        execution_checkout: None,
        pool: None,
        overflow: None,
        labels: Default::default(),
        refuse_conflicts: false,
        caller_merges_base: false,
    })
    .expect("a session over the seeded repository");

    for path in [&host_path, &vcs_path] {
        let written = std::fs::read_to_string(path).expect("a document");
        assert!(
            written.contains(&format!(r#""version": {STATE_VERSION}"#)),
            "a document this build wrote declares the version it wrote: {written}"
        );
    }
    assert_eq!(
        host.state().expect("readable").bodies[&opened.id],
        drafted,
        "a field of an earlier bump is written to the carried-forward document"
    );
    assert_eq!(
        host.state().expect("readable").drafts[&opened.id],
        held,
        "the reason a change request was drafted with is written to the carried-forward \
         document"
    );
    // …and a carried-forward document is written as this build's shape: every draft
    // reason in it, the one the previous build wrote without a kind included, is
    // written back naming its kind — the document says what this build answers, not
    // what the build that wrote it recorded.
    let carried = std::fs::read_to_string(&host_path).expect("a document");
    let written: serde_json::Value = serde_json::from_str(&carried).expect("a document is JSON");
    assert!(
        carried.contains(&format!(r#""version": {STATE_VERSION}"#))
            && written["drafts"]
                .as_object()
                .expect("the drafts map")
                .values()
                .all(|reason| reason["kind"] == "awaiting-release"),
        "a carried-forward document is written at this build's shape: {carried}"
    );
}
