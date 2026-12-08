//! A session opened in the directory an earlier, closed session of the same identity
//! worked in (`SessionRequest::worktree_of`, `onevcs session open --worktree-of`).
//!
//! Real git, real bare origins, real slots and run roots under a real state root, every
//! session opened, worked in and closed through the compiled binary. What the open
//! reports is read off its own `--json`-shaped stdout and its `session-opened` event;
//! where a session went is read off the disk. The held-slot journey also asks the typed
//! `workspace_capacity`, which no binary prints, in process.

// llmlint: ignore-file[expensive_tests_stay_behind_their_own_edge] these journeys drive nothing but this crate's own `session open`, `session close` and `pool prune` over the same harness `pool.rs` uses, and every file under `crates/` that `onevcs-e2e` names as an input can change where a session is placed; all of them together run in about a second, so a project edge of their own would split one placement surface across two tiers to save nothing.
#![cfg(unix)]

use std::path::{Path, PathBuf};

use onevcs::{Bound, SessionRequest, SessionToken};
use serde_json::{json, Value};

use crate::honesty::inhabit;
use crate::lifecycle::{local_direct, orphan_working_in, stop_orphan, Fixture};
use crate::pool::{
    claim_slot, close, configure_workspaces, creation_identity, damage, diverge_in_checkout,
    pooled, sized, slot_of, Damage,
};
use crate::world::World;

/// Open a session and hand back what `session open` printed.
fn open(fixture: &Fixture, extra: &[&str]) -> Value {
    let assert = fixture
        .world
        .onevcs()
        .args(["session", "open", "project"])
        .args(extra)
        .assert()
        .success();
    serde_json::from_slice(&assert.get_output().stdout).expect("session open prints JSON")
}

fn token(session: &Value) -> String {
    session["token"].as_str().expect("a token").to_owned()
}

fn worktree(session: &Value) -> PathBuf {
    PathBuf::from(session["worktree"].as_str().expect("a worktree"))
}

/// The `worktree_reuse` the session's own opening event recorded.
fn reuse_recorded(fixture: &Fixture, session: &Value) -> Value {
    let opened = fixture.world.events_of(&token(session), "session-opened");
    assert_eq!(opened.len(), 1);
    opened[0]["payload"]["worktree_reuse"].clone()
}

/// Assert `session` reused `earlier`'s worktree at `at`, in its output and its event.
fn assert_reused(fixture: &Fixture, session: &Value, earlier: &str, at: &Path) {
    let expected = json!({
        "outcome": "reused",
        "session": earlier,
        "worktree": at.to_string_lossy(),
    });
    assert_eq!(session["worktree_reuse"], expected, "{session}");
    assert_eq!(worktree(session), at);
    assert_eq!(reuse_recorded(fixture, session), expected);
}

/// Assert `session` declined `earlier`'s directory for a reason naming `cause`.
fn assert_declined(fixture: &Fixture, session: &Value, earlier: &str, cause: &str) {
    let reuse = &session["worktree_reuse"];
    assert_eq!(reuse["outcome"], "declined", "{session}");
    assert_eq!(reuse["session"], earlier);
    let reason = reuse["reason"].as_str().expect("a reason");
    assert!(reason.contains(cause), "{reason:?} names {cause:?}");
    assert_eq!(&reuse_recorded(fixture, session), reuse);
}

/// Where the opening event says the session was placed.
fn placement(fixture: &Fixture, session: &Value) -> Value {
    fixture.world.events_of(&token(session), "session-opened")[0]["payload"]["placement"].clone()
}

fn subjects(fixture: &Fixture, worktree: &Path) -> String {
    fixture.world.git(worktree, &["log", "--format=%s"])
}

/// The lock file of a run root's occupancy lease, keyed as the crate keys it.
fn lease_of(fixture: &Fixture, run_root: &Path) -> PathBuf {
    use sha2::{Digest, Sha256};
    let digest = format!(
        "{:x}",
        Sha256::digest(format!("run:{}", run_root.display()).as_bytes())
    );
    fixture
        .world
        .home()
        .join("locks")
        .join(format!("{digest}.lock"))
}

fn records(fixture: &Fixture) -> usize {
    std::fs::read_dir(fixture.world.sessions_dir())
        .map(|entries| entries.count())
        .unwrap_or(0)
}

fn capacity(branch: &str, earlier: &str) -> onevcs::WorkspaceCapacity {
    onevcs::workspace_capacity(&SessionRequest {
        placement: onevcs::Placement::Shared,
        resume_bundle: None,
        repo: "project".to_owned(),
        branch: Some(branch.to_owned()),
        branch_name: None,
        branch_prefix: None,
        base: None,
        execution_checkout: None,
        pool: None,
        overflow: None,
        labels: Default::default(),
        refuse_conflicts: false,
        caller_merges_base: false,
        worktree_of: Some(SessionToken(earlier.to_owned())),
    })
    .expect("the capacity is answered")
}

#[test]
fn a_later_session_reopens_in_its_predecessors_slot_and_recuts_it_once_pruned() {
    let fixture = pooled(&sized(1, "unlimited"));
    let first = open(&fixture, &["--branch", "feature/redo"]);
    let first_token = token(&first);
    let slot_tree = worktree(&first);
    assert_eq!(slot_of(&slot_tree), Some(1));
    assert!(
        first.get("worktree_reuse").is_none(),
        "a request naming no earlier session reports no reuse: {first}"
    );
    fixture
        .world
        .commit_file(&slot_tree, "draft.txt", "draft\n", "feat: the first draft");
    assert_eq!(
        close(&fixture, &first_token)["returned"],
        json!({"slot": 1})
    );

    let second = open(
        &fixture,
        &["--branch", "feature/redo", "--worktree-of", &first_token],
    );
    let second_token = token(&second);
    assert_reused(&fixture, &second, &first_token, &slot_tree);
    assert_eq!(
        placement(&fixture, &second),
        json!({"kind": "slot", "slot": 1, "created": false})
    );
    assert!(
        subjects(&fixture, &slot_tree).contains("feat: the first draft"),
        "the reused worktree carries the first session's commit"
    );
    assert_eq!(
        close(&fixture, &second_token)["returned"],
        json!({"slot": 1}),
        "the slot is returned as any close returns it"
    );
    assert_eq!(
        fixture
            .world
            .git(&slot_tree, &["rev-parse", "--abbrev-ref", "HEAD"]),
        "HEAD"
    );

    // Pruned after the session closed, the slot is cut again at the same path.
    fixture
        .world
        .onevcs()
        .args(["pool", "prune", "project"])
        .assert()
        .success();
    assert!(!slot_tree.exists(), "the prune removed the slot");
    let third = open(
        &fixture,
        &["--branch", "feature/redo", "--worktree-of", &second_token],
    );
    assert_reused(&fixture, &third, &second_token, &slot_tree);
    assert_eq!(
        placement(&fixture, &third),
        json!({"kind": "slot", "slot": 1, "created": true})
    );
    assert!(subjects(&fixture, &slot_tree).contains("feat: the first draft"));
    assert_eq!(
        close(&fixture, &token(&third))["returned"],
        json!({"slot": 1})
    );
}

#[test]
fn a_later_session_reopens_at_its_predecessors_run_root_which_is_reaped_at_its_close() {
    let fixture = Fixture::local(&local_direct());
    let first = open(&fixture, &["--branch", "feature/redo"]);
    let first_token = token(&first);
    let tree = worktree(&first);
    let run_root = tree.parent().expect("a run root").to_path_buf();
    assert_eq!(
        run_root.parent().and_then(Path::file_name),
        Some("runs".as_ref())
    );
    fixture
        .world
        .commit_file(&tree, "draft.txt", "draft\n", "feat: the first draft");
    let first_clone = run_root.join("clone");
    let first_clone_born = std::fs::metadata(&first_clone)
        .and_then(|meta| meta.modified())
        .expect("the first session's clone");
    close(&fixture, &first_token);
    assert!(!tree.exists(), "the first close removed its worktree");

    let second = open(
        &fixture,
        &["--branch", "feature/redo", "--worktree-of", &first_token],
    );
    assert_reused(&fixture, &second, &first_token, &tree);
    assert_eq!(placement(&fixture, &second), json!({"kind": "run-root"}));
    assert!(subjects(&fixture, &tree).contains("feat: the first draft"));
    let second_clone_born = std::fs::metadata(&first_clone)
        .and_then(|meta| meta.modified())
        .expect("the second session's clone");
    assert!(
        second_clone_born > first_clone_born,
        "the session cut a clone of its own at that run root"
    );
    close(&fixture, &token(&second));
    assert!(
        !tree.exists(),
        "the reused worktree is removed at the second close as any session's is"
    );
    // And the run root itself goes the way any closed session's does: the next open's
    // reclamation takes it, since the branch it held was handed back.
    let next = open(&fixture, &[]);
    assert!(!run_root.exists(), "reclaimed as any closed run root is");
    close(&fixture, &token(&next));
}

#[test]
fn a_slot_another_session_holds_is_waited_for_and_then_reused() {
    let fixture = pooled(&sized(1, "unlimited"));
    inhabit(&fixture.world);
    let first = open(&fixture, &["--branch", "feature/redo"]);
    let first_token = token(&first);
    let slot_tree = worktree(&first);
    close(&fixture, &first_token);
    let holder = open(&fixture, &["--branch", "feature/other"]);
    let holder_token = token(&holder);
    assert_eq!(worktree(&holder), slot_tree, "the holder took the slot");

    let held = capacity("feature/redo", &first_token);
    assert!(!held.admitted, "{held:?}");
    assert_eq!(held.admits, Bound::Bounded(0));
    assert_eq!(held.waiting_on, Some(SessionToken(holder_token.clone())));

    let before = records(&fixture);
    let refused = fixture
        .world
        .onevcs()
        .args([
            "session",
            "open",
            "project",
            "--branch",
            "feature/redo",
            "--worktree-of",
            &first_token,
        ])
        .assert()
        .code(4);
    let stderr = String::from_utf8_lossy(&refused.get_output().stderr).into_owned();
    assert!(stderr.contains(&holder_token), "{stderr}");
    assert!(stderr.contains("slot 1"), "{stderr}");
    assert_eq!(records(&fixture), before, "nothing was opened");

    close(&fixture, &holder_token);
    let freed = capacity("feature/redo", &first_token);
    assert!(freed.admitted);
    assert_eq!(freed.waiting_on, None);
    let second = open(
        &fixture,
        &["--branch", "feature/redo", "--worktree-of", &first_token],
    );
    assert_reused(&fixture, &second, &first_token, &slot_tree);
    close(&fixture, &token(&second));
}

#[test]
fn an_unknown_an_open_and_another_identitys_session_are_declined_and_placed_as_usual() {
    let fixture = pooled(&sized(1, "unlimited"));

    let unknown = open(&fixture, &["--worktree-of", "s-nobody"]);
    assert_declined(&fixture, &unknown, "s-nobody", "no session");
    assert_eq!(
        placement(&fixture, &unknown),
        json!({"kind": "slot", "slot": 1, "created": true}),
        "placed as an open naming nobody is"
    );

    // Still open: the slot is the open session's, so this one overflows.
    let still_open = open(&fixture, &["--worktree-of", &token(&unknown)]);
    assert_declined(&fixture, &still_open, &token(&unknown), "still open");
    assert_eq!(
        placement(&fixture, &still_open),
        json!({"kind": "run-root"})
    );
    close(&fixture, &token(&still_open));
    close(&fixture, &token(&unknown));

    // A session of another identity, closed, is still not this identity's to reuse.
    let elsewhere = fixture.world.bare_origin("elsewhere");
    let elsewhere_checkout = fixture.world.clone_of(&elsewhere, "elsewhere");
    fixture
        .world
        .onevcs()
        .args(["register", &elsewhere_checkout.to_string_lossy()])
        .assert()
        .success();
    let foreign = fixture
        .world
        .onevcs()
        .args(["session", "open", "elsewhere"])
        .assert()
        .success();
    let foreign: Value =
        serde_json::from_slice(&foreign.get_output().stdout).expect("session open prints JSON");
    close(&fixture, &token(&foreign));
    let crossed = open(&fixture, &["--worktree-of", &token(&foreign)]);
    assert_declined(&fixture, &crossed, &token(&foreign), "not of");
    assert_eq!(
        placement(&fixture, &crossed),
        json!({"kind": "slot", "slot": 1, "created": false})
    );
    assert_ne!(worktree(&crossed), worktree(&foreign));
    close(&fixture, &token(&crossed));
}

#[test]
fn a_slot_bound_to_another_lender_is_declined_and_placed_as_usual() {
    let fixture = pooled(&sized(2, "0"));
    let other = fixture.world.clone_of(&fixture.origin, "other");
    fixture
        .world
        .onevcs()
        .args(["register", &other.to_string_lossy()])
        .assert()
        .success();
    let first = open(&fixture, &[]);
    close(&fixture, &token(&first));
    let lent = open(
        &fixture,
        &[
            "--execution-checkout",
            "other",
            "--worktree-of",
            &token(&first),
        ],
    );
    assert_declined(
        &fixture,
        &lent,
        &token(&first),
        "bound to the execution checkout",
    );
    assert_eq!(
        placement(&fixture, &lent),
        json!({"kind": "slot", "slot": 2, "created": true}),
        "a slot of its own lender, as an open naming nobody gets"
    );
    close(&fixture, &token(&lent));
}

#[test]
fn a_slot_the_pool_no_longer_admits_is_declined_and_placed_as_usual() {
    let fixture = pooled(&sized(2, "0"));
    let one = open(&fixture, &[]);
    let two = open(&fixture, &[]);
    assert_eq!(slot_of(&worktree(&two)), Some(2));
    close(&fixture, &token(&one));
    close(&fixture, &token(&two));
    fixture
        .world
        .onevcs()
        .args(["pool", "prune", "project"])
        .assert()
        .success();
    configure_workspaces(&fixture.world, sized(1, "0"));
    let later = open(&fixture, &["--worktree-of", &token(&two)]);
    assert_declined(&fixture, &later, &token(&two), "admits no slot 2");
    assert_eq!(
        placement(&fixture, &later),
        json!({"kind": "slot", "slot": 1, "created": true})
    );
    close(&fixture, &token(&later));
}

#[test]
fn a_run_root_path_something_else_occupies_is_declined_and_left_alone() {
    let fixture = Fixture::local(&local_direct());
    let first = open(&fixture, &[]);
    let run_root = worktree(&first).parent().expect("a run root").to_path_buf();
    close(&fixture, &token(&first));
    std::fs::create_dir_all(&run_root).expect("something else at the path");
    std::fs::write(run_root.join("theirs.txt"), "not a session's\n").expect("a file");
    // llmlint: ignore[tests_mirror_real_usage] occupancy is an advisory lease no command holds across time, so a process at work at that path is staged by holding the run root's own occupancy lease, keyed as the crate keys it, while the real CLI meets it.
    let _occupant = World::occupy(&lease_of(&fixture, &run_root));

    let later = open(&fixture, &["--worktree-of", &token(&first)]);
    assert_declined(&fixture, &later, &token(&first), "occupied");
    assert_eq!(placement(&fixture, &later), json!({"kind": "run-root"}));
    assert_eq!(
        worktree(&later).parent().and_then(Path::file_name),
        Some(token(&later).as_ref()),
        "an ordinary run root of its own"
    );
    assert_eq!(
        std::fs::read_to_string(run_root.join("theirs.txt")).expect("left alone"),
        "not a session's\n"
    );
    close(&fixture, &token(&later));
}

#[test]
fn a_leftover_run_root_whose_clone_holds_an_unreached_branch_is_declined_with_the_branch_intact() {
    let fixture = Fixture::local(&local_direct());
    let first = open(&fixture, &[]);
    let first_token = token(&first);
    let tree = worktree(&first);
    let clone = tree.parent().expect("a run root").join("clone");
    let branch = first["branch"].as_str().expect("a branch").to_owned();
    fixture.world.commit_file(
        &tree,
        "only-here.txt",
        "only here\n",
        "feat: only in the clone",
    );
    let tip = fixture.world.git(&tree, &["rev-parse", "HEAD"]);
    // The checkout holds another commit under the name, so the hand-back cannot copy
    // the session's and its clone is the only place that commit is.
    diverge_in_checkout(&fixture, &branch);
    let closed = close(&fixture, &first_token);
    assert!(closed["retained"].is_string(), "{closed}");

    let later = open(&fixture, &["--worktree-of", &first_token]);
    assert_declined(&fixture, &later, &first_token, &branch);
    assert_ne!(worktree(&later), tree, "placed as an open naming nobody is");
    assert_eq!(
        fixture
            .world
            .git(&clone, &["rev-parse", &format!("refs/heads/{branch}")]),
        tip,
        "the branch only that clone held is intact"
    );
    close(&fixture, &token(&later));
}

#[test]
fn a_slot_a_live_maintenance_run_claims_is_waited_for_and_names_no_session() {
    let fixture = pooled(&sized(1, "unlimited"));
    inhabit(&fixture.world);
    let first = open(&fixture, &["--branch", "feature/redo"]);
    let first_token = token(&first);
    let slot = worktree(&first).parent().expect("the slot").to_path_buf();
    close(&fixture, &first_token);
    let worker = orphan_working_in(&fixture.checkout);
    // llmlint: ignore[tests_mirror_real_usage] `pool maintain` claims a slot only with its own pid for exactly as long as its command runs, so a live claim the open has to wait on is staged the way `pool.rs`'s maintenance journeys stage one — `claim_slot` writes the declared record naming a process this journey started; every assertion goes through `workspace_capacity` and `session open`.
    claim_slot(&slot.join("slot.json"), worker, creation_identity(worker));

    let held = capacity("feature/redo", &first_token);
    assert!(!held.admitted, "{held:?}");
    assert_eq!(held.admits, Bound::Bounded(0));
    assert_eq!(held.waiting_on, None, "a maintenance run is no session");
    fixture
        .world
        .onevcs()
        .args([
            "session",
            "open",
            "project",
            "--branch",
            "feature/redo",
            "--worktree-of",
            &first_token,
        ])
        .assert()
        .code(4)
        .stderr(predicates::str::contains(format!(
            "is held by a maintenance run, pid {worker}"
        )));
    stop_orphan(worker);
}

#[test]
fn a_broken_slot_of_the_earlier_session_is_recreated_in_place_and_reused() {
    let fixture = pooled(&sized(1, "unlimited"));
    let first = open(&fixture, &["--branch", "feature/redo"]);
    let first_token = token(&first);
    let slot_tree = worktree(&first);
    close(&fixture, &first_token);
    damage(slot_tree.parent().expect("the slot"), Damage::LoseWorktree);
    let second = open(
        &fixture,
        &["--branch", "feature/redo", "--worktree-of", &first_token],
    );
    assert_reused(&fixture, &second, &first_token, &slot_tree);
    assert_eq!(
        placement(&fixture, &second),
        json!({"kind": "slot", "slot": 1, "created": true})
    );
    close(&fixture, &token(&second));
}

#[test]
fn a_pooled_identitys_run_root_is_declined_where_its_overflow_admits_none() {
    let fixture = pooled(&sized(1, "0"));
    let first = open(&fixture, &["--pool", "0", "--overflow", "unlimited"]);
    assert_eq!(placement(&fixture, &first), json!({"kind": "run-root"}));
    close(&fixture, &token(&first));
    let later = open(&fixture, &["--worktree-of", &token(&first)]);
    assert_declined(&fixture, &later, &token(&first), "admits no run root now");
    assert_eq!(
        placement(&fixture, &later),
        json!({"kind": "slot", "slot": 1, "created": true})
    );
    close(&fixture, &token(&later));
}

#[test]
fn a_branch_an_open_session_holds_is_resumed_and_the_reuse_declined_naming_it() {
    let fixture = pooled(&sized(2, "unlimited"));
    let earlier = open(&fixture, &[]);
    close(&fixture, &token(&earlier));
    let holder = open(&fixture, &["--branch", "feature/held"]);
    let resumed = open(
        &fixture,
        &[
            "--branch",
            "feature/held",
            "--worktree-of",
            &token(&earlier),
        ],
    );
    assert_eq!(token(&resumed), token(&holder), "the open session, resumed");
    assert_eq!(resumed["worktree_reuse"]["outcome"], "declined");
    let reason = resumed["worktree_reuse"]["reason"]
        .as_str()
        .expect("a reason");
    assert!(reason.contains(&token(&holder)), "{reason}");
    close(&fixture, &token(&holder));
}

#[test]
fn a_token_that_is_no_token_and_a_pool_of_nought_are_declined_and_placed_as_usual() {
    let fixture = pooled(&sized(1, "unlimited"));
    let unusable = open(&fixture, &["--worktree-of", "../elsewhere"]);
    assert_declined(
        &fixture,
        &unusable,
        "../elsewhere",
        "is not a session token",
    );
    assert_eq!(
        placement(&fixture, &unusable),
        json!({"kind": "slot", "slot": 1, "created": true})
    );
    close(&fixture, &token(&unusable));

    let fresh = open(
        &fixture,
        &["--pool", "0", "--worktree-of", &token(&unusable)],
    );
    assert_declined(&fixture, &fresh, &token(&unusable), "pool is 0");
    assert_eq!(placement(&fixture, &fresh), json!({"kind": "run-root"}));
    close(&fixture, &token(&fresh));
}

#[test]
fn a_slot_a_leftover_worker_is_still_inside_is_declined_and_placed_as_usual() {
    let fixture = pooled(&sized(1, "unlimited"));
    let first = open(&fixture, &[]);
    let slot_tree = worktree(&first);
    close(&fixture, &token(&first));
    // A worker the dispatch left behind, still writing into the returned tree.
    std::fs::write(slot_tree.join("still-writing.log"), "...\n").expect("its output");
    let worker = orphan_working_in(&slot_tree);
    let later = open(&fixture, &["--worktree-of", &token(&first)]);
    stop_orphan(worker);
    assert_declined(
        &fixture,
        &later,
        &token(&first),
        "still working inside slot 1",
    );
    assert_eq!(placement(&fixture, &later), json!({"kind": "run-root"}));
    close(&fixture, &token(&later));
}

#[test]
fn closing_the_earlier_session_again_leaves_the_later_ones_reused_run_root_alone() {
    let fixture = Fixture::local(&local_direct());
    let first = open(&fixture, &["--branch", "feature/redo"]);
    let tree = worktree(&first);
    close(&fixture, &token(&first));
    let second = open(
        &fixture,
        &["--branch", "feature/redo", "--worktree-of", &token(&first)],
    );
    assert_reused(&fixture, &second, &token(&first), &tree);
    std::fs::write(tree.join("in-progress.txt"), "the later session's\n").expect("work");
    // The earlier record names the same run root, and is no longer what owns it.
    fixture
        .world
        .onevcs()
        .args(["session", "close", &token(&first)])
        .assert()
        .success();
    assert_eq!(
        std::fs::read_to_string(tree.join("in-progress.txt")).expect("left alone"),
        "the later session's\n"
    );
    assert_eq!(
        fixture
            .world
            .git(&tree, &["rev-parse", "--abbrev-ref", "HEAD"]),
        "feature/redo"
    );
    close(&fixture, &token(&second));
}

#[test]
fn a_pooled_identitys_run_root_is_reused_where_its_overflow_admits_one_and_counted_against_it() {
    let fixture = pooled(&sized(1, "1"));
    inhabit(&fixture.world);
    let first = open(&fixture, &["--pool", "0"]);
    assert_eq!(placement(&fixture, &first), json!({"kind": "run-root"}));
    let tree = worktree(&first);
    close(&fixture, &token(&first));
    let second = open(&fixture, &["--worktree-of", &token(&first)]);
    assert_reused(&fixture, &second, &token(&first), &tree);
    assert_eq!(placement(&fixture, &second), json!({"kind": "run-root"}));
    // It spends the overflow as any run root under `runs/` does.
    let ordinary = onevcs::workspace_capacity(&SessionRequest {
        placement: onevcs::Placement::Shared,
        resume_bundle: None,
        repo: "project".to_owned(),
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
        worktree_of: None,
    })
    .expect("the capacity is answered");
    assert_eq!(ordinary.overflow_in_use, 1, "{ordinary:?}");
    close(&fixture, &token(&second));
}
