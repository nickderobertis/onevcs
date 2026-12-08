//! The repository side, driven the way a consumer drives it.
//!
//! `onevcs session open` and `onevcs recoverable` are two of the commands whose
//! whole repository side is the interface, so they run here through
//! [`onevcs::run_with`] — the same entry point the binary takes, differing only in
//! what is behind the seam. The calls a command cannot reach without a real git
//! repository are made through [`Vcs`] itself, which is the interface a consumer
//! holds rather than an internal.

use clap::Parser;
use onevcs::cli::Cli;
use onevcs::{Holding, Provenance, Providers, Scope, SessionRequest, SessionToken, Vcs};
use onevcs_testing::{FileVcs, MemoryHost, MemoryVcs};

use crate::support::{full_vcs_state, identity, one_repository, Home};

/// One command line, run against these providers.
fn run(vcs: &dyn Vcs, args: &[&str]) -> u8 {
    let host = MemoryHost::new();
    let cli = Cli::parse_from(args);
    onevcs::run_with(
        &cli,
        Providers {
            vcs,
            hosting: &host,
        },
    )
}

#[test]
fn opening_a_session_records_it_and_emits_the_event_the_real_one_emits() {
    let home = Home::new();
    let vcs = MemoryVcs::seeded(one_repository());

    let code = run(
        &vcs,
        &[
            "onevcs",
            "session",
            "open",
            "widgets",
            "--branch",
            "feature/one",
        ],
    );

    assert_eq!(code, 0, "a session over a known repository opens");
    let state = vcs.state();
    assert_eq!(state.sessions.len(), 1);
    assert_eq!(state.sessions[0].branch, "feature/one");
    assert_eq!(state.sessions[0].base, "main");
    assert_eq!(
        state.session_identities[&state.sessions[0].token],
        identity().origin
    );

    let events = home.events(&state.sessions[0].token.0);
    assert_eq!(events.len(), 1, "one session open is one event");
    let opened = &events[0];
    assert_eq!(opened["kind"], "session-opened");
    assert_eq!(opened["source"], "vcs");
    assert_eq!(opened["v"], 1);
    assert_eq!(opened["seq"], 1);
    assert_eq!(opened["labels"]["identity"], identity().origin);
    assert_eq!(opened["labels"]["session"], state.sessions[0].token.0);
    assert_eq!(opened["payload"]["branch"], "feature/one");
    assert_eq!(opened["payload"]["base"], "main");
    assert_eq!(opened["payload"]["identity"], identity().origin);
    for named in [
        "token",
        "worktree",
        "clone",
        "execution_checkout",
        "publication_checkout",
    ] {
        assert!(
            opened["payload"][named].is_string(),
            "a session-opened event names its {named}"
        );
    }
    // Where the session was placed, which every implementation says: a provider that
    // keeps no pool places every session in a run root of its own, and a consumer
    // reading the field meets the same shape the real backend writes.
    assert_eq!(
        opened["payload"]["placement"],
        serde_json::json!({"kind": "run-root"})
    );
}

#[test]
fn a_session_that_refuses_conflicts_opens_clean_and_reports_none() {
    // A provider has no base to merge into a continued branch, so the opt-out has
    // nothing to refuse: the session opens exactly as it would without it, and
    // neither the session nor its event carries a `conflict`.
    let home = Home::new();
    let vcs = MemoryVcs::seeded(one_repository());

    let code = run(
        &vcs,
        &[
            "onevcs",
            "session",
            "open",
            "widgets",
            "--branch",
            "feature/one",
            "--refuse-conflicts",
        ],
    );

    assert_eq!(
        code, 0,
        "refusing conflicts refuses nothing that opens clean"
    );
    let state = vcs.state();
    assert_eq!(state.sessions.len(), 1);
    assert_eq!(state.sessions[0].branch, "feature/one");
    assert_eq!(state.sessions[0].conflict, None);
    let events = home.events(&state.sessions[0].token.0);
    assert_eq!(events.len(), 1, "one session open is one event");
    assert_eq!(events[0]["kind"], "session-opened");
    assert!(
        events[0]["payload"].get("conflict").is_none(),
        "a clean open carries no conflict key: {}",
        events[0]["payload"]
    );

    let again = vcs
        .open_session(SessionRequest {
            placement: onevcs::Placement::Shared,
            resume_bundle: None,
            worktree_of: None,
            repo: "widgets".to_owned(),
            branch: Some("feature/two".to_owned()),
            branch_name: None,
            branch_prefix: None,
            base: None,
            execution_checkout: None,
            pool: None,
            overflow: None,
            labels: Default::default(),
            refuse_conflicts: true,
            caller_merges_base: false,
        })
        .expect("the library's opt-out opens a clean session too");
    assert_eq!(again.conflict, None);
    assert!(
        serde_json::to_value(&again)
            .expect("a session serializes")
            .get("conflict")
            .is_none(),
        "and its JSON omits the key"
    );
}

#[test]
fn a_session_naming_an_earlier_ones_directory_opens_where_it_always_does_and_says_why() {
    // A provider keeps no directories between sessions, so there is never an earlier
    // one to reuse: the open places the session as usual and declines, and a request
    // naming none reports nothing.
    let home = Home::new();
    let vcs = MemoryVcs::seeded(one_repository());
    let request = |worktree_of: Option<SessionToken>| SessionRequest {
        placement: onevcs::Placement::Shared,
        resume_bundle: None,
        repo: "widgets".to_owned(),
        branch: Some("feature/redo".to_owned()),
        branch_name: None,
        branch_prefix: None,
        base: None,
        execution_checkout: None,
        pool: None,
        overflow: None,
        labels: Default::default(),
        refuse_conflicts: false,
        caller_merges_base: false,
        worktree_of,
    };
    let first = vcs.open_session(request(None)).expect("a session opens");
    assert_eq!(first.worktree_reuse, None);
    let second = vcs
        .open_session(request(Some(first.token.clone())))
        .expect("a session naming an earlier one opens");
    assert_ne!(second.worktree, first.worktree);
    let opened = |token: &SessionToken| home.events(&token.0)[0]["payload"].clone();
    assert!(
        opened(&first.token).get("worktree_reuse").is_none(),
        "a request naming none writes the payload it always wrote"
    );
    assert_eq!(
        opened(&second.token)["worktree_reuse"],
        serde_json::to_value(&second.worktree_reuse).expect("serializes"),
        "the event carries what the open answered"
    );
    match second.worktree_reuse {
        Some(onevcs::WorktreeReuse::Declined { session, reason }) => {
            assert_eq!(session, first.token);
            assert!(reason.contains("keeps no session directories"), "{reason}");
        }
        other => panic!("declined, not {other:?}"),
    }
    assert_eq!(
        vcs.state().sessions[1].worktree_reuse,
        None,
        "what the provider records is the handle every later read returns"
    );
}

#[test]
fn a_session_over_a_repository_the_provider_does_not_know_is_refused() {
    let _home = Home::new();
    let vcs = MemoryVcs::seeded(one_repository());

    let code = run(&vcs, &["onevcs", "session", "open", "gadgets"]);

    assert_eq!(code, 2, "an unknown repository is invalid input");
    assert!(vcs.state().sessions.is_empty(), "and opens nothing");
}

#[test]
fn preserved_work_is_what_recoverable_reports() {
    let home = Home::new();
    let vcs = MemoryVcs::seeded(one_repository());
    let session = vcs
        .open_session(SessionRequest {
            placement: onevcs::Placement::Shared,
            resume_bundle: None,
            worktree_of: None,
            repo: "widgets".to_owned(),
            branch: Some("feature/interrupted".to_owned()),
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
        .expect("a session over a known repository");

    let preserved = vcs
        .preserve(&session, Provenance::IncompleteStep)
        .expect("work preserved onto the branch");

    assert_eq!(preserved.branch, "feature/interrupted");
    assert_eq!(preserved.base, "main");
    assert_eq!(preserved.provenance, Provenance::IncompleteStep);

    let rows = vcs.recoverable(Scope::All).expect("the preserved work");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].identity, identity().origin);
    assert_eq!(rows[0].branch.branch, "feature/interrupted");
    assert_eq!(
        rows[0].recover_command[..3],
        ["onevcs", "recover", "feature/interrupted"],
        "interrupted work names the verb that attests it"
    );
    assert_eq!(
        vcs.recoverable(Scope::Repo("widgets".to_owned()))
            .expect("scoped to the repository")
            .len(),
        1
    );
    // Preserving work does not finish the session, and the real implementation says so
    // for exactly this state: the process holding the session is this one, so the branch
    // is still being written to and the command beside it must not be run yet.
    let held = rows[0]
        .held_by
        .as_ref()
        .unwrap_or_else(|| panic!("an open session still holds its branch: {:#?}", rows[0]));
    assert_eq!(held.token, Some(session.token.clone()));
    assert_eq!(held.worktree, session.worktree);
    assert_eq!(held.holding, Holding::OwnerRunning);

    // The event the real implementation writes when it commits preserved work.
    let events = home.events(&session.token.0);
    assert_eq!(events.len(), 2);
    assert_eq!(events[1]["kind"], "commit-preserved");
    assert_eq!(events[1]["seq"], 2, "the sequence is monotonic per stream");
    assert_eq!(events[1]["payload"]["provenance"], "incomplete-step");
    assert_eq!(events[1]["payload"]["branch"], "feature/interrupted");
    assert_eq!(
        events[1]["payload"]["sha"]
            .as_str()
            .expect("a preserved commit names one")
            .len(),
        40,
        "a sha-shaped value, so a consumer's own parser meets what it expects"
    );

    // And the command that reads it runs against the same provider — both views of
    // it, because the wider one is a second method on the seam and a command that
    // reached past the provider for it would answer about this host's own state.
    assert_eq!(run(&vcs, &["onevcs", "recoverable", "--json"]), 0);
    assert_eq!(run(&vcs, &["onevcs", "recoverable", "--all", "--json"]), 0);
    assert_eq!(
        vcs.preserved(Scope::All).expect("every preserved branch"),
        vcs.recoverable(Scope::All).expect("the unpublished ones"),
        "this provider is handed work nobody published, so it withholds none of it"
    );

    // Closing the session is what ends the hold, which is why the answer is read when
    // the report is asked rather than frozen when the work was preserved. Last, because
    // closing writes an event of its own onto the stream counted above.
    vcs.close_session(&session.token)
        .expect("the session closes");
    let rows = vcs
        .recoverable(Scope::All)
        .expect("the preserved work again");
    assert!(
        rows[0].held_by.is_none(),
        "a closed session holds nothing: {:#?}",
        rows[0]
    );
}

#[test]
fn preserving_the_same_branch_twice_reports_it_once() {
    let _home = Home::new();
    let vcs = MemoryVcs::seeded(one_repository());
    let session = vcs
        .open_session(SessionRequest {
            placement: onevcs::Placement::Shared,
            resume_bundle: None,
            worktree_of: None,
            repo: "github.com/acme-corp/widgets".to_owned(),
            branch: Some("feature/twice".to_owned()),
            branch_name: None,
            branch_prefix: None,
            base: Some("release".to_owned()),
            execution_checkout: None,
            pool: None,
            overflow: None,
            labels: Default::default(),
            refuse_conflicts: false,
            caller_merges_base: false,
        })
        .expect("a session named by its identity key");

    vcs.preserve(&session, Provenance::Complete).expect("once");
    vcs.preserve(&session, Provenance::Complete).expect("twice");

    let rows = vcs.recoverable(Scope::All).expect("the preserved work");
    assert_eq!(rows.len(), 1, "a branch preserved twice is one branch");
    assert_eq!(rows[0].branch.base, "release");
    assert_eq!(
        rows[0].recover_command[..3],
        ["onevcs", "publish-branch", "feature/twice"],
        "complete work names the verb that lands it"
    );
}

#[test]
fn preserving_a_session_the_provider_never_opened_is_refused() {
    let _home = Home::new();
    let vcs = MemoryVcs::seeded(one_repository());
    let stranger = onevcs::Session {
        sealed_bundle: None,
        worktree_reuse: None,
        token: SessionToken("s-elsewhere".to_owned()),
        worktree: std::path::PathBuf::from("/nowhere"),
        branch: "feature/stranger".to_owned(),
        base: "main".to_owned(),
        conflict: None,
    };

    let refused = vcs
        .preserve(&stranger, Provenance::Complete)
        .expect_err("a session this provider has no record of");

    assert!(
        refused.to_string().contains("s-elsewhere"),
        "the refusal names the session it could not place: {refused}"
    );
    assert!(vcs
        .adopt_session(SessionToken("s-elsewhere".to_owned()))
        .is_err());
}

#[test]
fn a_session_is_adopted_back_out_of_the_state_that_recorded_it() {
    let _home = Home::new();
    let vcs = MemoryVcs::seeded(one_repository());
    let opened = vcs
        .open_session(SessionRequest {
            placement: onevcs::Placement::Shared,
            resume_bundle: None,
            worktree_of: None,
            repo: "widgets".to_owned(),
            branch: None,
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
        .expect("a session");

    let adopted = vcs
        .adopt_session(opened.token.clone())
        .expect("the session it just opened");

    assert_eq!(adopted, opened);
    assert_eq!(
        adopted.branch, "onevcs/s-testing-1",
        "a request that names no branch derives one from the token"
    );
}

#[test]
fn a_file_backed_provider_carries_a_session_from_one_invocation_to_the_next() {
    let home = Home::new();
    let first = FileVcs::seeded(home.path("vcs.json"), one_repository()).expect("a provider");
    assert_eq!(
        run(
            &first,
            &[
                "onevcs",
                "session",
                "open",
                "widgets",
                "--branch",
                "feature/across"
            ]
        ),
        0
    );

    // A second provider over the same document, which is a second invocation as
    // far as anything driving it can tell.
    let second = FileVcs::create(home.path("vcs.json")).expect("attaches to what is there");
    let state = second.state().expect("readable");
    assert_eq!(state.sessions.len(), 1);
    let session = second
        .adopt_session(state.sessions[0].token.clone())
        .expect("the session the first invocation opened");
    assert_eq!(session.branch, "feature/across");
    assert!(
        session.worktree.is_dir(),
        "a file-backed session names a tree that exists, so a journey can write into it"
    );

    // And what the second one preserves is what the first one sees.
    second
        .preserve(&session, Provenance::Complete)
        .expect("preserved");
    assert_eq!(first.state().expect("readable").preserved.len(), 1);
}

#[test]
fn a_name_to_cut_is_taken_as_the_branch_and_naming_both_is_refused() {
    let home = Home::new();
    let vcs = MemoryVcs::seeded(one_repository());

    // A caller that proposes a name gets a session on it, through the same command
    // line the binary takes. What the real implementation does to a proposal beyond
    // this — the host's prefix, and the first free of `-2`, `-3`, … — is read out of
    // a state root and searched over checkouts and an origin no provider has, so it
    // is left to the real `onevcs` rather than approximated here.
    let code = run(
        &vcs,
        &[
            "onevcs",
            "session",
            "open",
            "widgets",
            "--branch-name",
            "feature/proposed",
        ],
    );
    assert_eq!(code, 0, "a proposal over a known repository opens");
    let state = vcs.state();
    assert_eq!(state.sessions.len(), 1);
    assert_eq!(state.sessions[0].branch, "feature/proposed");
    let events = home.events(&state.sessions[0].token.0);
    assert_eq!(events[0]["payload"]["branch"], "feature/proposed");

    // A name git would refuse is refused here naming it, rather than being
    // sanitized by a second copy of a grammar this crate would then have to hold to
    // the first.
    assert_ne!(
        run(
            &vcs,
            &[
                "onevcs",
                "session",
                "open",
                "widgets",
                "--branch-name",
                "feature/..slip",
            ],
        ),
        0,
        "a proposal git would refuse is refused"
    );

    // And a request naming a branch to continue *and* a name to cut is refused, as
    // the real implementation refuses it: that is about the shape of the request
    // rather than about anything a repository does, so a consumer proving it meets
    // the same answer on either side.
    let refused = vcs
        .open_session(SessionRequest {
            placement: onevcs::Placement::Shared,
            resume_bundle: None,
            worktree_of: None,
            repo: "widgets".to_owned(),
            branch: Some("feature/pinned".to_owned()),
            branch_name: Some("feature/proposed".to_owned()),
            branch_prefix: None,
            base: None,
            execution_checkout: None,
            pool: None,
            overflow: None,
            labels: Default::default(),
            refuse_conflicts: false,
            caller_merges_base: false,
        })
        .expect_err("a request naming both is refused");
    let said = refused.to_string();
    assert!(said.contains("feature/pinned"), "{said}");
    assert!(said.contains("feature/proposed"), "{said}");
    assert!(said.contains("two answers to one question"), "{said}");
    assert_eq!(
        vcs.state().sessions.len(),
        1,
        "nothing was opened for either refusal"
    );
}

#[test]
fn a_file_backed_repository_read_while_a_journey_reseeds_it_reads_one_whole_document() {
    // The repository side keeps its document the way the host does: a journey re-seeds
    // it while a provider in another thread reads it. A read landing inside a save —
    // which on Windows finds no file at all while the rename replaces it — must
    // instead wait for the save and read the whole document it left.
    let home = Home::new();
    let path = home.path("raced-vcs.json");
    let state = full_vcs_state();
    let whole = serde_json::to_value(&state).expect("the seeded document");
    let reader = FileVcs::seeded(&path, state.clone()).expect("seed the raced repository");
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let writer = {
        let done = std::sync::Arc::clone(&done);
        let path = path.clone();
        let state = state.clone();
        std::thread::spawn(move || {
            for _ in 0..400 {
                FileVcs::seeded(&path, state.clone()).expect("re-seed the raced repository");
            }
            done.store(true, std::sync::atomic::Ordering::SeqCst);
        })
    };
    let mut reads = 0_u32;
    while !done.load(std::sync::atomic::Ordering::SeqCst) {
        match reader.state() {
            Ok(read) => assert_eq!(
                serde_json::to_value(&read).expect("the document read"),
                whole,
                "read {reads} saw another document"
            ),
            Err(error) => panic!("read {reads} raced a save: {error}"),
        }
        reads += 1;
    }
    writer.join().expect("the re-seeding thread");
    assert!(reads > 0, "the reader never ran while the writer did");
}
