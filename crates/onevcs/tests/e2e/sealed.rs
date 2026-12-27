//! Sealed placement and release through the real CLI, git, and bare origins.

// llmlint: ignore-file[e2e_not_mocked] only the remote host API is a fake gh,
// because gate is offline and credential-free. Clone placement, bundle creation,
// release object transfer and publication pushes all run real git against real repos.

use std::path::{Path, PathBuf};

use predicates::prelude::*;
use serde_json::Value;

use crate::world::Fixture;

fn open(fixture: &Fixture, root: &Path, extra: &[&str]) -> (String, PathBuf) {
    fixture.open(
        &[
            &[
                "--sealed-root",
                &root.to_string_lossy(),
                "--branch",
                "feature/sealed",
            ][..],
            extra,
        ]
        .concat(),
    )
}

fn json(fixture: &Fixture, args: &[&str]) -> Value {
    let output = fixture
        .world
        .onevcs()
        .args(args)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    serde_json::from_slice(&output).expect("command returns JSON")
}

fn prepare(fixture: &Fixture, token: &str) -> Value {
    json(fixture, &["session", "prepare-release", token])
}

fn release(fixture: &Fixture, token: &str, tree: &str) -> Value {
    json(
        fixture,
        &[
            "session",
            "release",
            token,
            "--tree",
            tree,
            "--subject",
            "feat: approved output",
            "--body",
            "Public explanation",
        ],
    )
}

fn no_branch(fixture: &Fixture, at: &Path) {
    assert!(!fixture
        .world
        .git_raw(at, &["rev-parse", "--verify", "refs/heads/feature/sealed"])
        .status
        .success());
}

fn objects(fixture: &Fixture, at: &Path) -> String {
    fixture
        .world
        .git(at, &["cat-file", "--batch-all-objects", "--batch"])
}

// llmlint: ignore-block[expensive_tests_stay_behind_their_own_edge] this suite is not
// expensive: 12 new tests took 0.380 s and 31 focused tests took 0.793 s. Keeping these
// short lifecycle journeys on the existing e2e edge preserves the gate's fixture
// ownership; a separate edge would add graph maintenance without material savings.
#[test]
fn sealed_close_bundles_dirty_work_and_resume_continues_without_shared_placement() {
    let fixture = Fixture::local(&crate::world::local_direct());
    let root = fixture.world.home().join("confidential");
    let (token, worktree) = open(&fixture, &root, &["--pool", "2"]);
    let run = worktree.parent().expect("run root").to_owned();
    assert!(run.starts_with(root.join("onevcs")));
    assert!(run.join("clone").is_dir());
    assert!(!fixture.world.home().join("workspaces").exists());
    let record: Value = serde_json::from_slice(
        &std::fs::read(fixture.world.home().join(format!("sessions/{token}.json")))
            .expect("record"),
    )
    .expect("JSON");
    assert_eq!(record["sealed"], true);
    let mut normalized = record.clone();
    for (key, value) in [
        ("token", "<token>"),
        ("identity", "<identity>"),
        ("sealed_root", "<root>"),
        ("sealed_base", "<base>"),
    ] {
        normalized[key] = serde_json::json!(value);
    }
    for key in [
        "clone",
        "worktree",
        "run_root",
        "execution_checkout",
        "publication_checkout",
    ] {
        normalized[key] = serde_json::json!("<path>");
    }
    normalized["owner_pid"] = serde_json::json!(0);
    normalized["owner_started"] = serde_json::json!(0);
    let golden: Value =
        serde_json::from_str(include_str!("../golden/session-record-v4-sealed.json"))
            .expect("sealed record golden");
    assert_eq!(normalized, golden);

    assert!(record.get("slot").is_none());
    fixture.world.commit_file(
        &worktree,
        "tracked.txt",
        "first\n",
        "feat: private intermediate",
    );
    std::fs::write(worktree.join("tracked.txt"), "edited\n").expect("edit");
    std::fs::write(worktree.join("new.txt"), "untracked\n").expect("new file");
    std::fs::write(worktree.join(".gitignore"), "ignored.txt\n").expect("ignore");
    std::fs::write(worktree.join("ignored.txt"), "not carried\n").expect("ignored file");
    fixture
        .world
        .onevcs()
        .args(["sweep", "--min-age-hours", "0"])
        .assert()
        .success();
    fixture
        .world
        .onevcs()
        .args([
            "reclaim",
            "feature/sealed",
            "--repo",
            "project",
            "--discard",
        ])
        .assert()
        .failure();
    assert_eq!(
        std::fs::read_to_string(worktree.join("new.txt")).expect("sealed root untouched"),
        "untracked\n"
    );
    let closed = json(&fixture, &["session", "close", &token]);
    let bundle = PathBuf::from(closed["sealed_bundle"].as_str().expect("bundle path"));
    assert_eq!(bundle, root.join("onevcs/bundles/feature-sealed.bundle"));
    assert!(bundle.is_file());
    assert!(!run.exists());
    no_branch(&fixture, &fixture.checkout);
    no_branch(&fixture, &fixture.origin);
    let reopened = json(
        &fixture,
        &[
            "session",
            "open",
            "project",
            "--sealed-root",
            &root.to_string_lossy(),
            "--from-bundle",
            &bundle.to_string_lossy(),
        ],
    );
    let resumed = reopened["token"]
        .as_str()
        .expect("resumed token")
        .to_owned();
    let worktree = PathBuf::from(reopened["worktree"].as_str().expect("resumed worktree"));
    assert_eq!(reopened["branch"], "feature/sealed");
    assert_eq!(
        std::fs::read_to_string(worktree.join("tracked.txt")).expect("resumed edit"),
        "edited\n"
    );
    assert_eq!(
        std::fs::read_to_string(worktree.join("new.txt")).expect("resumed untracked file"),
        "untracked\n"
    );
    assert!(!worktree.join("ignored.txt").exists());
    let history = fixture.world.git(&worktree, &["log", "--format=%B"]);
    assert!(history.contains("feat: private intermediate"));
    assert!(history.contains("incomplete"), "{history}");
    json(&fixture, &["session", "close", &resumed]);
    no_branch(&fixture, &fixture.checkout);
}

#[test]
fn sealed_release_carries_only_the_screened_tree_and_public_message() {
    let fixture = Fixture::on_github(
        "{publication: change-open, approvals: none}",
        "acme-corp/sealed",
    );
    let root = fixture.world.home().join("confidential");
    let (token, worktree) = open(&fixture, &root, &[]);
    let run = worktree.parent().expect("run root").to_owned();
    let base = fixture
        .world
        .git(&worktree, &["rev-parse", "HEAD"])
        .trim()
        .to_owned();
    let canary = "sealed-canary-never-export-4939";
    fixture.world.commit_file(
        &worktree,
        "canary.txt",
        canary,
        "feat: hidden first message",
    );
    let first = fixture
        .world
        .git(&worktree, &["rev-parse", "HEAD"])
        .trim()
        .to_owned();
    std::fs::remove_file(worktree.join("canary.txt")).expect("remove canary");
    fixture.world.git(&worktree, &["add", "-A"]);
    fixture
        .world
        .git(&worktree, &["commit", "-m", "feat: hidden second message"]);
    let second = fixture
        .world
        .git(&worktree, &["rev-parse", "HEAD"])
        .trim()
        .to_owned();
    fixture
        .world
        .commit_file(&worktree, "approved.txt", "old\n", "feat: internal work");
    std::fs::write(worktree.join("approved.txt"), "approved edit\n").expect("edit");
    std::fs::write(worktree.join("added.txt"), "approved new\n").expect("new file");
    std::fs::write(worktree.join(".gitignore"), "ignored.txt\n").expect("ignore");
    std::fs::write(worktree.join("ignored.txt"), "excluded\n").expect("ignored file");
    let before_calls = fixture.world.host_calls();
    let before_origin = objects(&fixture, &fixture.origin);
    for args in [
        vec!["publish", &token],
        vec!["preserve", "feature/sealed", "--repo", "project"],
        vec!["change", "describe", &token, "--body", "Public explanation"],
    ] {
        fixture
            .world
            .onevcs()
            .args(args)
            .assert()
            .failure()
            .stderr(predicate::str::contains("not-released"));
    }
    assert_eq!(fixture.world.host_calls(), before_calls);
    assert_eq!(objects(&fixture, &fixture.origin), before_origin);
    no_branch(&fixture, &fixture.checkout);
    let candidate = prepare(&fixture, &token);
    assert_eq!(candidate["base"], base);
    assert_eq!(prepare(&fixture, &token), candidate);
    let tree = candidate["tree"].as_str().expect("tree");
    assert_eq!(
        fixture
            .world
            .git(&worktree, &["show", &format!("{tree}:approved.txt")]),
        "approved edit"
    );
    assert_eq!(
        fixture
            .world
            .git(&worktree, &["show", &format!("{tree}:added.txt")]),
        "approved new"
    );
    assert!(!fixture
        .world
        .git_raw(
            &worktree,
            &["cat-file", "-e", &format!("{tree}:ignored.txt")]
        )
        .status
        .success());
    fixture
        .world
        .onevcs()
        .args([
            "session",
            "release",
            &token,
            "--tree",
            tree,
            "--subject",
            "",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("nonempty"));
    let released = release(&fixture, &token, tree);
    assert_eq!(released["tree"], tree);
    assert_eq!(released["branch"], "feature/sealed");
    let commit = released["commit"].as_str().expect("commit");
    assert_eq!(
        fixture
            .world
            .git(
                &fixture.checkout,
                &["rev-list", "--count", &format!("{base}..feature/sealed")]
            )
            .trim(),
        "1"
    );
    assert_eq!(
        fixture
            .world
            .git(&fixture.checkout, &["show", "-s", "--format=%P", commit])
            .trim(),
        base
    );
    assert_eq!(
        fixture
            .world
            .git(&fixture.checkout, &["show", "-s", "--format=%B", commit])
            .trim(),
        "feat: approved output\n\nPublic explanation"
    );
    assert_eq!(
        fixture
            .world
            .git(&fixture.checkout, &["rev-parse", "feature/sealed^{tree}"])
            .trim(),
        tree
    );
    fixture
        .world
        .onevcs()
        .args([
            "session",
            "release",
            &token,
            "--tree",
            tree,
            "--subject",
            "feat: duplicate",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("already released"));
    fixture
        .world
        .onevcs()
        .args(["publish", &token, "--draft"])
        .assert()
        .success();
    assert!(fixture
        .world
        .host_calls()
        .iter()
        .any(|call| call.contains("pr create")));
    assert_eq!(
        fixture
            .world
            .git(&fixture.origin, &["rev-parse", "feature/sealed^{tree}"])
            .trim(),
        tree
    );
    for at in [&fixture.checkout, &fixture.origin] {
        let exported = objects(&fixture, at);
        for forbidden in [canary, "hidden first message", "hidden second message"] {
            assert!(
                !exported.contains(forbidden),
                "exported {forbidden} to {}",
                at.display()
            );
        }
        for original in [&first, &second] {
            assert!(!fixture
                .world
                .git_raw(at, &["cat-file", "-e", original])
                .status
                .success());
        }
    }
    fixture
        .world
        .onevcs()
        .args(["session", "close", &token])
        .assert()
        .success();
    assert!(!run.exists());
    assert_eq!(
        fixture
            .world
            .git(&fixture.checkout, &["rev-parse", "feature/sealed"])
            .trim(),
        commit
    );
}

#[test]
fn sealed_candidate_changes_refuse_without_export_and_close_bundles_the_latest_work() {
    let fixture = Fixture::local(&crate::world::local_direct());
    let root = fixture.world.home().join("confidential");
    let (token, worktree) = open(&fixture, &root, &[]);
    std::fs::write(worktree.join("new.txt"), "screened\n").expect("new file");
    let candidate = prepare(&fixture, &token);
    let shared = objects(&fixture, &fixture.checkout);
    let origin = objects(&fixture, &fixture.origin);
    std::fs::write(worktree.join("new.txt"), "changed after screen\n").expect("edit");
    fixture
        .world
        .onevcs()
        .args([
            "session",
            "release",
            &token,
            "--tree",
            candidate["tree"].as_str().expect("tree"),
            "--subject",
            "feat: public",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("candidate-changed"));
    no_branch(&fixture, &fixture.checkout);
    assert_eq!(objects(&fixture, &fixture.checkout), shared);
    assert_eq!(objects(&fixture, &fixture.origin), origin);
    std::fs::write(worktree.join("untracked.txt"), "latest dirty work\n").expect("untracked file");
    let closed = json(&fixture, &["session", "close", &token]);
    let (resumed, worktree) = open(
        &fixture,
        &root,
        &[
            "--from-bundle",
            closed["sealed_bundle"].as_str().expect("bundle"),
        ],
    );
    assert_eq!(
        std::fs::read_to_string(worktree.join("new.txt")).expect("continued candidate"),
        "changed after screen\n"
    );
    assert_eq!(
        std::fs::read_to_string(worktree.join("untracked.txt")).expect("continued dirty work"),
        "latest dirty work\n"
    );
    json(&fixture, &["session", "close", &resumed]);
}

#[test]
fn sealed_operations_refuse_shared_sessions_and_invalid_placement() {
    let fixture = Fixture::local(&crate::world::local_direct());
    fixture
        .world
        .onevcs()
        .args(["session", "open", "project", "--sealed-root", "relative"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("absolute"));
    let (token, _) = fixture.open(&[]);
    fixture
        .world
        .onevcs()
        .args(["session", "prepare-release", &token])
        .assert()
        .failure()
        .stderr(predicate::str::contains("shared"));
    fixture
        .world
        .onevcs()
        .args([
            "session",
            "release",
            &token,
            "--tree",
            "anything",
            "--subject",
            "feat: public",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("shared"));
    fixture
        .world
        .onevcs()
        .args(["session", "close", &token])
        .assert()
        .success();
}

#[test]
fn sealed_record_version_leaves_shared_session_format_unchanged() {
    let fixture = Fixture::local(&crate::world::local_direct());
    let (token, _) = fixture.open(&["--branch", "feature/stateful"]);
    let path = fixture.world.sessions_dir().join(format!("{token}.json"));
    let previous: Value =
        serde_json::from_slice(&std::fs::read(&path).expect("record")).expect("JSON");
    assert_eq!(previous["version"], 3);
    let golden: Value = serde_json::from_str(include_str!("../golden/session-record-v3.json"))
        .expect("previous golden");
    assert_eq!(
        previous
            .as_object()
            .expect("record object")
            .keys()
            .collect::<Vec<_>>(),
        golden
            .as_object()
            .expect("golden object")
            .keys()
            .collect::<Vec<_>>()
    );
    fixture
        .world
        .onevcs()
        .args(["session", "close", &token])
        .assert()
        .success();
    let current: Value =
        serde_json::from_slice(&std::fs::read(path).expect("record")).expect("JSON");
    assert_eq!(current["version"], 3);
    assert_eq!(current["state"], "closed");
    assert!(current.get("sealed_root").is_none());
}

fn refuse_open(fixture: &Fixture, root: &Path, extra: &[&str], reason: &str) {
    fixture
        .world
        .onevcs()
        .args([
            "session",
            "open",
            "project",
            "--sealed-root",
            &root.to_string_lossy(),
        ])
        .args(extra)
        .assert()
        .failure()
        .stderr(predicate::str::contains(reason));
}

#[test]
fn sealed_open_validates_bundle_arguments_and_cleans_failed_runs() {
    let fixture = Fixture::local(&crate::world::local_direct());
    let root = fixture.world.home().join("sealed");
    let (shared, _) = fixture.open(&[]);
    refuse_open(&fixture, &root, &["--worktree-of", &shared], "reuse");
    refuse_open(
        &fixture,
        &root,
        &["--branch", "feature/a", "--branch-name", "other"],
        "both",
    );
    refuse_open(&fixture, &root, &["--branch", "main"], "also this session");
    refuse_open(
        &fixture,
        &root,
        &[
            "--from-bundle",
            &root.join("missing.bundle").to_string_lossy(),
        ],
        "resume bundle",
    );
    let bad = fixture.world.path("invalid.bundle");
    std::fs::write(&bad, "not a bundle").expect("bad input");
    refuse_open(
        &fixture,
        &root,
        &["--from-bundle", &bad.to_string_lossy()],
        "bundle",
    );
    fixture.world.git(&fixture.checkout, &["branch", "extra"]);
    let multiple = fixture.world.path("multiple.bundle");
    fixture.world.git(
        &fixture.checkout,
        &[
            "bundle",
            "create",
            &multiple.to_string_lossy(),
            "main",
            "extra",
        ],
    );
    refuse_open(
        &fixture,
        &root,
        &["--from-bundle", &multiple.to_string_lossy()],
        "exactly one branch",
    );
    fixture.world.git(&fixture.checkout, &["tag", "only-tag"]);
    let tag = fixture.world.path("tag.bundle");
    fixture.world.git(
        &fixture.checkout,
        &["bundle", "create", &tag.to_string_lossy(), "only-tag"],
    );
    refuse_open(
        &fixture,
        &root,
        &["--from-bundle", &tag.to_string_lossy()],
        "exactly one branch",
    );
    let one = fixture.world.path("one.bundle");
    fixture.world.git(
        &fixture.checkout,
        &["bundle", "create", &one.to_string_lossy(), "extra"],
    );
    refuse_open(
        &fixture,
        &root,
        &[
            "--from-bundle",
            &one.to_string_lossy(),
            "--branch-name",
            "new",
        ],
        "branch-name",
    );
    refuse_open(
        &fixture,
        &root,
        &[
            "--from-bundle",
            &one.to_string_lossy(),
            "--branch",
            "different",
        ],
        "requested branch",
    );
    let failed_root = fixture.world.home().join("failed");
    refuse_open(&fixture, &failed_root, &["--base", "missing"], "missing");
    for identity in std::fs::read_dir(failed_root.join("onevcs")).expect("identity container") {
        assert_eq!(
            std::fs::read_dir(identity.expect("identity").path())
                .expect("no partial run")
                .count(),
            0
        );
    }
    fixture
        .world
        .onevcs()
        .args(["session", "close", &shared])
        .assert()
        .success();
}

#[test]
fn sealed_open_names_new_branches_and_continues_an_execution_branch() {
    let fixture = Fixture::local(&crate::world::local_direct());
    let root = fixture.world.home().join("sealed");
    for extra in [vec![], vec!["--branch-name", "sealed proposal"]] {
        let opened = json(
            &fixture,
            &[
                &[
                    "session",
                    "open",
                    "project",
                    "--sealed-root",
                    &root.to_string_lossy(),
                ][..],
                &extra,
            ]
            .concat(),
        );
        let token = opened["token"].as_str().expect("token");
        let branch = opened["branch"].as_str().expect("branch");
        assert!(if extra.is_empty() {
            branch.contains(token)
        } else {
            branch.contains("sealed-proposal")
        });
        json(&fixture, &["session", "close", token]);
    }
    fixture
        .world
        .git(&fixture.checkout, &["checkout", "-b", "feature/continued"]);
    fixture.world.commit_file(
        &fixture.checkout,
        "existing.txt",
        "continued\n",
        "feat: prior public work",
    );
    let prior = fixture.world.git(&fixture.checkout, &["rev-parse", "HEAD"]);
    fixture.world.git(&fixture.checkout, &["checkout", "main"]);
    let (token, worktree) = fixture.open(&[
        "--sealed-root",
        &root.to_string_lossy(),
        "--branch",
        "feature/continued",
    ]);
    assert_eq!(fixture.world.git(&worktree, &["rev-parse", "HEAD"]), prior);
    assert_eq!(
        std::fs::read_to_string(worktree.join("existing.txt")).expect("existing work"),
        "continued\n"
    );
    json(&fixture, &["session", "close", &token]);
}

#[test]
fn sealed_prepare_and_close_refuse_unfinished_merges_wrong_branches_and_occupants() {
    let fixture = Fixture::local(&crate::world::local_direct());
    let root = fixture.world.home().join("sealed");
    let (token, worktree) = open(&fixture, &root, &[]);
    let base = fixture.world.git(&worktree, &["rev-parse", "HEAD"]);
    fixture
        .world
        .commit_file(&worktree, "conflict.txt", "ours\n", "feat: ours");
    fixture
        .world
        .git(&worktree, &["checkout", "-b", "other", &base]);
    fixture
        .world
        .commit_file(&worktree, "conflict.txt", "theirs\n", "feat: theirs");
    fixture
        .world
        .git(&worktree, &["checkout", "feature/sealed"]);
    assert!(!fixture
        .world
        .git_raw(&worktree, &["merge", "other"])
        .status
        .success());
    for args in [
        vec!["session", "prepare-release", &token],
        vec![
            "session",
            "release",
            &token,
            "--tree",
            "unused",
            "--subject",
            "feat: public",
        ],
        vec!["session", "close", &token],
    ] {
        fixture
            .world
            .onevcs()
            .args(args)
            .assert()
            .failure()
            .stderr(predicate::str::contains("merge"));
    }
    fixture.world.git(&worktree, &["merge", "--abort"]);
    fixture.world.git(&worktree, &["checkout", "other"]);
    fixture
        .world
        .onevcs()
        .args(["session", "prepare-release", &token])
        .assert()
        .failure()
        .stderr(predicate::str::contains("session branch"));
    fixture
        .world
        .git(&worktree, &["checkout", "feature/sealed"]);
    // The occupant works in a directory below the worktree, so what is held is that
    // anywhere inside the tree counts, and the refusal names it by the pid this journey
    // was handed for it — on every platform, Windows included.
    let inside = worktree.join("nested");
    std::fs::create_dir_all(&inside).expect("a directory inside the session's tree");
    // On Windows the occupant is handed the directory spelled in upper case, which is
    // the same directory there and a different string from the one the session
    // record holds — so what is held is that a holder is named however its working
    // directory is spelled. Linux and macOS answer a working directory resolved.
    let spelled = if cfg!(windows) {
        PathBuf::from(inside.to_string_lossy().to_uppercase())
    } else {
        inside.clone()
    };
    let mut occupant = crate::world::working_in(&spelled);
    let named = format!("pid {} in ", occupant.id());
    let refused = fixture
        .world
        .onevcs()
        .args(["session", "close", &token])
        .assert();
    let intact = worktree.join(".git").exists() && inside.is_dir();
    occupant.kill().expect("stop this test's child");
    occupant.wait().expect("reap this test's child");
    // Named with what this host could establish about it: the journey that started it
    // as its parent and how long it has run, on every platform. Windows has no state
    // to answer for a process — only its threads have one — so there it reads as
    // unanswered rather than as a word nobody reported.
    let refused = refused
        .failure()
        .stderr(predicate::str::contains(
            "still working inside its run root",
        ))
        .stderr(predicate::str::contains(named))
        .stderr(predicate::str::contains(format!(
            "parent pid {}",
            std::process::id()
        )))
        .stderr(predicate::str::contains("running for "));
    if cfg!(windows) {
        refused.stderr(predicate::str::contains("state unanswered"));
    }
    assert!(
        intact,
        "a refused close leaves the session's tree where it was"
    );
    assert!(
        !root.join("onevcs/bundles").exists(),
        "nothing was bundled for a close that refused"
    );
    let closed = json(&fixture, &["session", "close", &token]);
    assert!(
        !worktree.exists(),
        "once the occupant exits, the close removes the tree"
    );
    assert_eq!(json(&fixture, &["session", "close", &token]), closed);
    for args in [
        vec!["session", "prepare-release", &token],
        vec![
            "session",
            "release",
            &token,
            "--tree",
            "unused",
            "--subject",
            "feat: public",
        ],
    ] {
        fixture
            .world
            .onevcs()
            .args(args)
            .assert()
            .failure()
            .stderr(predicate::str::contains("closed"));
    }
}

#[test]
fn sealed_release_messages_and_dirty_released_close_keep_shared_behavior() {
    let fixture = Fixture::local(&crate::world::local_direct());
    let root = fixture.world.home().join("sealed");
    for body in [None, Some("")] {
        let (token, worktree) = open(&fixture, &root, &[]);
        std::fs::write(worktree.join("approved.txt"), "approved\n").expect("edit");
        let candidate = prepare(&fixture, &token);
        let tree = candidate["tree"].as_str().expect("tree");
        for subject in ["   ", "feat: first\nsecond", "feat: first\rsecond"] {
            fixture
                .world
                .onevcs()
                .args([
                    "session",
                    "release",
                    &token,
                    "--tree",
                    tree,
                    "--subject",
                    subject,
                ])
                .assert()
                .failure()
                .stderr(predicate::str::contains("nonempty line"));
        }
        let mut args = vec![
            "session",
            "release",
            &token,
            "--tree",
            tree,
            "--subject",
            "feat: public",
        ];
        if let Some(body) = body {
            args.extend(["--body", body]);
        }
        let released = json(&fixture, &args);
        assert_eq!(
            fixture.world.git(
                &fixture.checkout,
                &[
                    "show",
                    "-s",
                    "--format=%B",
                    released["commit"].as_str().expect("commit")
                ]
            ),
            "feat: public"
        );
        let conflicting = fixture.world.git(
            &fixture.checkout,
            &[
                "commit-tree",
                tree,
                "-p",
                candidate["base"].as_str().expect("base"),
                "-m",
                "feat: concurrent public work",
            ],
        );
        fixture.world.git(
            &fixture.checkout,
            &["update-ref", "refs/heads/feature/sealed", &conflicting],
        );
        fixture
            .world
            .onevcs()
            .args(["session", "close", &token])
            .assert()
            .failure()
            .stderr(predicate::str::contains("retained"));
        assert!(worktree.is_dir());
        fixture.world.git(
            &fixture.checkout,
            &[
                "update-ref",
                "refs/heads/feature/sealed",
                released["commit"].as_str().expect("released commit"),
            ],
        );
        std::fs::write(worktree.join("later.txt"), "after release\n").expect("later shared work");
        fixture
            .world
            .onevcs()
            .args(["session", "close", &token])
            .assert()
            .success();
        assert!(!worktree.parent().expect("run root").exists());
        assert_eq!(
            fixture
                .world
                .git(&fixture.checkout, &["show", "feature/sealed:later.txt"]),
            "after release"
        );
        fixture
            .world
            .git(&fixture.checkout, &["branch", "-D", "feature/sealed"]);
    }
}

#[test]
fn sealed_library_boundaries_refuse_shared_resume_nul_messages_and_default_providers() {
    use onevcs::{ReleaseMessage, SessionToken, Vcs};
    let fixture = Fixture::local(&crate::world::local_direct());
    crate::world::inhabit(&fixture.world);
    let mut request: onevcs::SessionRequest = serde_json::from_value(
        serde_json::json!({"repo":"project", "resume_bundle":"unused.bundle"}),
    )
    .expect("request");
    assert!(onevcs::Git
        .open_session(request.clone())
        .expect_err("shared resume refused")
        .to_string()
        .contains("sealed-root"));
    request.resume_bundle = None;
    request.placement = onevcs::Placement::Sealed {
        root: fixture.world.home().join("sealed"),
    };
    let session = onevcs::Git.open_session(request).expect("sealed session");
    let providers = onevcs::Providers::real();
    let candidate = onevcs::prepare_release(&providers, &session.token).expect("candidate");
    for message in [
        ReleaseMessage {
            subject: "feat: bad\0subject".to_owned(),
            body: None,
        },
        ReleaseMessage {
            subject: "feat: public".to_owned(),
            body: Some("bad\0body".to_owned()),
        },
    ] {
        assert!(
            onevcs::release_session(&providers, &session.token, &candidate.tree, &message)
                .expect_err("NUL refused")
                .to_string()
                .contains("NUL")
        );
    }
    assert!(onevcs::Git
        .preserve(&session, onevcs::Provenance::Complete)
        .expect_err("unreleased preservation refused")
        .to_string()
        .contains("not-released"));
    onevcs::close_session(&providers, &session.token).expect("sealed close");
    let vcs = onevcs_testing::MemoryVcs::new();
    let providers = onevcs::Providers {
        vcs: &vcs,
        ..providers
    };
    let token = SessionToken("shared-provider".to_owned());
    assert!(onevcs::prepare_release(&providers, &token)
        .expect_err("default refusal")
        .to_string()
        .contains("shared"));
    assert!(onevcs::release_session(
        &providers,
        &token,
        &candidate.tree,
        &ReleaseMessage {
            subject: "feat: public".to_owned(),
            body: None
        }
    )
    .expect_err("default refusal")
    .to_string()
    .contains("shared"));
}

// llmlint: ignore-block[tests_mirror_real_usage] corrupt persisted records are an
// external file input no successful command produces. Writing each broken document
// is necessary to exercise the real CLI reader before it touches the paths it names.
#[test]
fn sealed_record_reader_rejects_inconsistent_metadata_and_paths_before_touching_them() {
    let fixture = Fixture::local(&crate::world::local_direct());
    let root = fixture.world.home().join("sealed");
    let (token, worktree) = open(&fixture, &root, &[]);
    let path = fixture.world.sessions_dir().join(format!("{token}.json"));
    let original: Value =
        serde_json::from_slice(&std::fs::read(&path).expect("record")).expect("JSON");
    for (key, value, reason) in [
        ("sealed_root", Value::Null, "sealed metadata"),
        ("sealed_root", serde_json::json!("relative"), "absolute"),
        ("sealed", serde_json::json!(false), "sealed: true"),
        ("sealed_base", Value::Null, "sealed_base"),
        ("sealed_base", serde_json::json!("bad"), "sealed_base"),
        (
            "released_commit",
            serde_json::json!("bad"),
            "released_commit",
        ),
        (
            "sealed_bundle",
            serde_json::json!("relative.bundle"),
            "bundle directory",
        ),
        (
            "sealed_bundle",
            serde_json::json!(fixture.world.path("outside.bundle")),
            "bundle directory",
        ),
        (
            "sealed_bundle",
            serde_json::json!(root.join("onevcs/bundles/feature-sealed.bundle")),
            "open sealed",
        ),
        (
            "clone",
            serde_json::json!(fixture.checkout),
            "sealed record paths",
        ),
        (
            "worktree",
            serde_json::json!(fixture.checkout),
            "sealed record paths",
        ),
        (
            "run_root",
            serde_json::json!(fixture.checkout),
            "sealed record paths",
        ),
        ("slot", serde_json::json!(1), "pool slot"),
    ] {
        let mut broken = original.clone();
        broken[key] = value;
        std::fs::write(&path, serde_json::to_vec(&broken).expect("broken record"))
            .expect("file input");
        fixture
            .world
            .onevcs()
            .args(["session", "prepare-release", &token])
            .assert()
            .failure()
            .stderr(predicate::str::contains(reason));
        assert!(worktree.is_dir());
        assert!(fixture.checkout.is_dir());
    }
    let mut broken = original.clone();
    broken["released_commit"] = original["sealed_base"].clone();
    broken["sealed_bundle"] = serde_json::json!(root.join("onevcs/bundles/invalid.bundle"));
    std::fs::write(&path, serde_json::to_vec(&broken).expect("broken record")).expect("file input");
    fixture
        .world
        .onevcs()
        .args(["session", "prepare-release", &token])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot have sealed_bundle"));
    let mut wrong_branch = original.clone();
    wrong_branch["state"] = serde_json::json!("closed");
    wrong_branch["sealed_bundle"] =
        serde_json::json!(root.join("onevcs/bundles/another-branch.bundle"));
    std::fs::write(
        &path,
        serde_json::to_vec(&wrong_branch).expect("wrong branch record"),
    )
    .expect("file input");
    fixture
        .world
        .onevcs()
        .args(["session", "prepare-release", &token])
        .assert()
        .failure()
        .stderr(predicate::str::contains("sealed_bundle path"));
    std::fs::write(
        &path,
        serde_json::to_vec(&original).expect("original record"),
    )
    .expect("restore valid input");
    json(&fixture, &["session", "close", &token]);
}
// llmlint: ignore-end[tests_mirror_real_usage]

#[test]
fn sealed_commit_refuses_gitlinks_nobody_declared_with_a_url_and_leaves_the_tree_as_it_was() {
    use crate::gitlinks::{declare, half_staged_work, nested_repository, standing, WORK_FILES};

    let fixture = Fixture::local(&crate::world::local_direct());
    let root = fixture.world.home().join("confidential");
    let (token, worktree) = open(&fixture, &root, &[]);
    half_staged_work(&fixture.world, &worktree);
    nested_repository(&fixture.world, &worktree, "vendor/undeclared");
    let files = [&WORK_FILES[..], &["vendor/undeclared/lib.txt"]].concat();
    let before = standing(&fixture.world, &worktree, &files);
    fixture
        .world
        .onevcs()
        .args(["session", "prepare-release", &token])
        .assert()
        .failure()
        .stderr(predicate::str::contains("\"vendor/undeclared\""))
        .stderr(predicate::str::contains("Remove each one, or declare it"));
    assert_eq!(standing(&fixture.world, &worktree, &files), before);

    // Declared, but with no URL for one and an empty one for the other: both named.
    std::fs::remove_dir_all(worktree.join("vendor")).expect("the nested repository removed");
    nested_repository(&fixture.world, &worktree, "vendor/nourl");
    nested_repository(&fixture.world, &worktree, "vendor/emptyurl");
    declare(
        &worktree,
        "[submodule \"nourl\"]\n\tpath = vendor/nourl\n\
         [submodule \"emptyurl\"]\n\tpath = vendor/emptyurl\n\turl =\n",
    );
    let files = [&WORK_FILES[..], &[".gitmodules"]].concat();
    let before = standing(&fixture.world, &worktree, &files);
    fixture
        .world
        .onevcs()
        .args(["session", "prepare-release", &token])
        .assert()
        .failure()
        .stderr(predicate::str::contains("\"vendor/nourl\""))
        .stderr(predicate::str::contains("\"vendor/emptyurl\""));
    assert_eq!(standing(&fixture.world, &worktree, &files), before);
    no_branch(&fixture, &fixture.checkout);

    // With the nested repositories gone the same work is committed as it always was.
    std::fs::remove_dir_all(worktree.join("vendor")).expect("the nested repositories removed");
    std::fs::remove_file(worktree.join(".gitmodules")).expect("the declarations removed");
    prepare(&fixture, &token);
    assert_eq!(
        fixture.world.git(&worktree, &["status", "--porcelain"]),
        "",
        "the work is committed"
    );
    json(&fixture, &["session", "close", &token]);
}

#[test]
fn sealed_commit_refuses_a_committed_submodule_whose_declaration_was_taken_away() {
    use crate::gitlinks::{
        committed_submodule, declare, half_staged_work, standing, undeclare, DECLARED,
        UNDECLARINGS, WORK_FILES,
    };

    let fixture = Fixture::local(&crate::world::local_direct());
    let root = fixture.world.home().join("confidential");
    let (token, worktree) = open(&fixture, &root, &[]);
    committed_submodule(&fixture.world, &worktree);
    let head = fixture.world.git(&worktree, &["rev-parse", "HEAD"]);
    half_staged_work(&fixture.world, &worktree);
    let files = [&WORK_FILES[..], &[".gitmodules", "vendor/lib/lib.txt"]].concat();

    for (how, undeclaring) in UNDECLARINGS {
        undeclare(&worktree, undeclaring);
        let before = standing(&fixture.world, &worktree, &files);
        fixture
            .world
            .onevcs()
            .args(["session", "prepare-release", &token])
            .assert()
            .failure()
            .stderr(predicate::str::contains("\"vendor/lib\""))
            .stderr(predicate::str::contains("nothing was committed"));
        assert_eq!(
            standing(&fixture.world, &worktree, &files),
            before,
            "{how}: the tree is as it was"
        );
        assert_eq!(
            fixture.world.git(&worktree, &["rev-parse", "HEAD"]),
            head,
            "{how}"
        );
        declare(&worktree, DECLARED);
    }
    no_branch(&fixture, &fixture.checkout);

    // Declared again, the same work is committed as it always was.
    prepare(&fixture, &token);
    assert_eq!(
        fixture.world.git(&worktree, &["status", "--porcelain"]),
        "",
        "the work is committed"
    );
    json(&fixture, &["session", "close", &token]);
}

// llmlint: ignore-end[expensive_tests_stay_behind_their_own_edge]

fn preserve(fixture: &Fixture, branch: &str) -> assert_cmd::assert::Assert {
    fixture
        .world
        .onevcs()
        .args(["preserve", branch, "--repo", "project"])
        .assert()
}

fn preserve_refused(fixture: &Fixture, branch: &str) {
    let before = objects(fixture, &fixture.origin);
    preserve(fixture, branch)
        .failure()
        .stderr(predicate::str::contains(
            "not-released: release the sealed session before exporting it",
        ));
    assert_eq!(objects(fixture, &fixture.origin), before);
}

fn tip(fixture: &Fixture, at: &Path, branch: &str) -> String {
    fixture
        .world
        .git(at, &["rev-parse", &format!("refs/heads/{branch}")])
        .trim()
        .to_owned()
}

fn attempt(fixture: &Fixture, root: &Path, name: &str, extra: &[&str]) -> String {
    let (token, worktree) = open(fixture, root, extra);
    fixture.world.commit_file(
        &worktree,
        &format!("{name}.txt"),
        name,
        &format!("feat: withheld {name}"),
    );
    token
}

/// Close one unreleased attempt, and answer the bundle it left.
fn hold(fixture: &Fixture, token: &str) -> String {
    json(fixture, &["session", "close", token])["sealed_bundle"]
        .as_str()
        .expect("an unreleased close names its bundle")
        .to_owned()
}

fn close_handing_back(fixture: &Fixture, token: &str) {
    fixture
        .world
        .onevcs()
        .args(["session", "close", token])
        .assert()
        .success();
}

/// Open an attempt, commit to it, and release it. The session is left open.
fn released_attempt(fixture: &Fixture, root: &Path, extra: &[&str]) -> (String, String) {
    let token = attempt(fixture, root, "approved", extra);
    let candidate = prepare(fixture, &token);
    let released = release(fixture, &token, candidate["tree"].as_str().expect("tree"));
    let commit = released["commit"].as_str().expect("commit").to_owned();
    (token, commit)
}

fn commit_on(fixture: &Fixture, branch: &str, file: &str) {
    let at = &fixture.checkout;
    fixture.world.git(at, &["checkout", "-q", branch]);
    fixture
        .world
        .commit_file(at, file, "shared\n", "feat: shared follow-up");
    fixture.world.git(at, &["checkout", "-q", "main"]);
}

fn record_of(fixture: &Fixture, token: &str) -> (PathBuf, Value) {
    let path = fixture.world.sessions_dir().join(format!("{token}.json"));
    let record =
        serde_json::from_slice(&std::fs::read(&path).expect("session record")).expect("JSON");
    (path, record)
}

#[test]
fn preserve_carries_a_released_attempt_past_held_and_superseded_ones() {
    let fixture = Fixture::local(&crate::world::local_direct());
    let root = fixture.world.home().join("confidential");
    // A retry supersedes earlier attempts only where it continues a shared branch.
    fixture
        .world
        .git(&fixture.checkout, &["branch", "feature/sealed", "main"]);
    let first = attempt(&fixture, &root, "first", &[]);
    hold(&fixture, &first);
    let second = attempt(&fixture, &root, "second", &[]);
    let bundle = hold(&fixture, &second);
    let resumed = attempt(&fixture, &root, "resumed", &["--from-bundle", &bundle]);
    hold(&fixture, &resumed);

    let superseded = attempt(&fixture, &root, "superseded", &[]);
    let (retry, _) = fixture.open(&["--branch", "feature/sealed"]);
    close_handing_back(&fixture, &retry);
    let (_, record) = record_of(&fixture, &superseded);
    assert_eq!(record["state"], "open");
    assert_eq!(record["retried_by"], retry.as_str());
    let last = attempt(&fixture, &root, "last", &[]);
    hold(&fixture, &last);
    assert!(record_of(&fixture, &last).1.get("retried_by").is_none());

    let (current, commit) = released_attempt(&fixture, &root, &[]);
    preserve(&fixture, "feature/sealed").success();
    assert_eq!(tip(&fixture, &fixture.origin, "feature/sealed"), commit);

    // Work made on the branch after its release is nobody's sealed commit.
    close_handing_back(&fixture, &current);
    commit_on(&fixture, "feature/sealed", "after.txt");
    preserve(&fixture, "feature/sealed").success();
    assert_eq!(
        tip(&fixture, &fixture.origin, "feature/sealed"),
        tip(&fixture, &fixture.checkout, "feature/sealed")
    );
    assert_ne!(tip(&fixture, &fixture.origin, "feature/sealed"), commit);
    assert!(!objects(&fixture, &fixture.origin).contains("feat: withheld"));
}

#[test]
fn preserve_refuses_a_branch_an_unreleased_sealed_session_holds() {
    let fixture = Fixture::local(&crate::world::local_direct());
    let root = fixture.world.home().join("confidential");
    let (released, commit) = released_attempt(&fixture, &root, &[]);
    close_handing_back(&fixture, &released);
    let holder = attempt(&fixture, &root, "holder", &[]);
    preserve_refused(&fixture, "feature/sealed");

    hold(&fixture, &holder);
    preserve(&fixture, "feature/sealed").success();
    assert_eq!(tip(&fixture, &fixture.origin, "feature/sealed"), commit);
}

#[test]
fn preserve_refuses_a_head_that_reaches_any_unreleased_sealed_commit() {
    let fixture = Fixture::local(&crate::world::local_direct());
    let root = fixture.world.home().join("confidential");
    let (held, worktree) = open(&fixture, &root, &[]);
    for name in ["one", "two"] {
        fixture
            .world
            .commit_file(&worktree, name, name, "feat: withheld");
    }
    // Only the attempt's first commit leaves the seal, so its tip is not what is found.
    fixture.world.git(&worktree, &["branch", "early", "HEAD~1"]);
    for branch in ["feature/early", "feature/other"] {
        fixture.world.git(
            &fixture.checkout,
            &[
                "fetch",
                "-q",
                &worktree.to_string_lossy(),
                &format!("refs/heads/early:refs/heads/{branch}"),
            ],
        );
    }
    commit_on(&fixture, "feature/other", "on-top.txt");
    // Read out of the open session's own clone, then out of its closed record.
    preserve_refused(&fixture, "feature/other");
    hold(&fixture, &held);
    preserve_refused(&fixture, "feature/other");

    let (current, _) = released_attempt(&fixture, &root, &[]);
    preserve(&fixture, "feature/sealed").success();
    close_handing_back(&fixture, &current);
    let at = &fixture.checkout;
    fixture.world.git(at, &["checkout", "-q", "feature/sealed"]);
    fixture
        .world
        .git(at, &["merge", "-q", "--no-edit", "feature/early"]);
    fixture.world.git(at, &["checkout", "-q", "main"]);
    preserve_refused(&fixture, "feature/sealed");
}

#[test]
fn preserve_does_not_take_shared_history_an_attempt_continued_for_its_own() {
    let fixture = Fixture::local(&crate::world::local_direct());
    let root = fixture.world.home().join("confidential");
    fixture
        .world
        .git(&fixture.checkout, &["branch", "feature/sealed", "main"]);
    commit_on(&fixture, "feature/sealed", "prior.txt");
    let first = attempt(&fixture, &root, "first", &[]);
    let bundle = hold(&fixture, &first);
    let resumed = attempt(&fixture, &root, "resumed", &["--from-bundle", &bundle]);
    hold(&fixture, &resumed);
    preserve(&fixture, "feature/sealed").success();
    assert_eq!(
        tip(&fixture, &fixture.origin, "feature/sealed"),
        tip(&fixture, &fixture.checkout, "feature/sealed")
    );
    assert!(!objects(&fixture, &fixture.origin).contains("feat: withheld"));
}

// llmlint: ignore-block[tests_mirror_real_usage] the record an earlier build closed, and
// one damaged on disk, are file input this build's own commands never write.
#[test]
fn preserve_judges_an_attempt_with_no_recorded_commits_by_what_the_push_carries() {
    let fixture = Fixture::local(&crate::world::local_direct());
    let root = fixture.world.home().join("confidential");
    let held = attempt(&fixture, &root, "held", &[]);
    hold(&fixture, &held);
    let (path, mut record) = record_of(&fixture, &held);
    record
        .as_object_mut()
        .expect("record object")
        .remove("sealed_commits")
        .expect("a close records its commits");
    std::fs::write(&path, serde_json::to_vec(&record).expect("JSON")).expect("older record");

    let (current, commit) = released_attempt(&fixture, &root, &[]);
    preserve(&fixture, "feature/sealed").success();
    assert_eq!(tip(&fixture, &fixture.origin, "feature/sealed"), commit);

    close_handing_back(&fixture, &current);
    commit_on(&fixture, "feature/sealed", "after.txt");
    preserve_refused(&fixture, "feature/sealed");
    fixture.world.git(
        &fixture.checkout,
        &["branch", "feature/unrelated", "feature/sealed"],
    );
    preserve(&fixture, "feature/unrelated").success();
}

#[test]
fn a_held_close_records_its_commits_and_a_damaged_list_is_refused() {
    let fixture = Fixture::local(&crate::world::local_direct());
    let root = fixture.world.home().join("confidential");
    let (token, worktree) = open(&fixture, &root, &[]);
    fixture
        .world
        .commit_file(&worktree, "held.txt", "held\n", "feat: withheld");
    let commit = fixture.world.git(&worktree, &["rev-parse", "HEAD"]);
    hold(&fixture, &token);
    let (path, record) = record_of(&fixture, &token);
    assert_eq!(record["sealed_commits"], serde_json::json!([commit.trim()]));

    let mut normalized = record.clone();
    for (key, value) in [
        ("token", "<token>"),
        ("identity", "<identity>"),
        ("sealed_root", "<root>"),
        ("sealed_base", "<base>"),
        ("sealed_bundle", "<path>"),
        ("clone", "<path>"),
        ("worktree", "<path>"),
        ("run_root", "<path>"),
        ("execution_checkout", "<path>"),
        ("publication_checkout", "<path>"),
    ] {
        normalized[key] = serde_json::json!(value);
    }
    normalized["sealed_commits"] = serde_json::json!(["<commit>"]);
    normalized["owner_pid"] = serde_json::json!(0);
    normalized["owner_started"] = serde_json::json!(0);
    let golden: Value = serde_json::from_str(include_str!(
        "../golden/session-record-v4-sealed-closed.json"
    ))
    .expect("closed sealed record golden");
    assert_eq!(normalized, golden);

    let mut incomplete = record.clone();
    incomplete["sealed_commits"] = serde_json::json!(["bad"]);
    let mut unbundled = record.clone();
    unbundled["sealed_bundle"] = Value::Null;
    let mut shared = record.clone();
    for key in ["sealed", "sealed_root", "sealed_base", "sealed_bundle"] {
        shared[key] = Value::Null;
    }
    for (broken, reason) in [
        (incomplete, "incomplete commit object ID"),
        (unbundled, "requires sealed_bundle"),
        (shared, "without sealed_root"),
    ] {
        std::fs::write(&path, serde_json::to_vec(&broken).expect("JSON")).expect("damaged record");
        preserve(&fixture, "feature/sealed")
            .failure()
            .stderr(predicate::str::contains(reason));
    }
}
// llmlint: ignore-end[tests_mirror_real_usage]
