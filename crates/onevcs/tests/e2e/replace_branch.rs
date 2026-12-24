//! Replacing a branch's head on its origin with a rewritten commit: `onevcs
//! replace-branch`.
//!
//! Every journey drives the compiled binary over a real bare origin and real clones: the
//! rewriting is real git, as a caller's is, every push is a real leased `git push`
//! through a real `pre-push` hook, and where a branch stands is read off the origin
//! itself. A refusal is held to the origin's whole ref listing, so a branch moved beside
//! the one named would fail it too.

// llmlint: ignore-file[e2e_not_mocked] the remote host's own decisioning is the one
// boundary an offline, credential-free gate cannot drive, and `world.rs` installs the
// program that answers it as `gh` — here so a journey can show that no change request is
// written to, and so the public-boundary journey has a destination the host calls
// public. Nothing else is substituted.

#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Output;

use crate::boundary::Boundary;
use crate::host::{Hosted, REVIEWED};
use crate::world::{local_direct, worktree_of, Fixture, World};

const BRANCH: &str = "feature/leaky";

/// Every ref of a bare origin and where it stands.
fn refs(world: &World, origin: &Path) -> String {
    world.git(
        origin,
        &["for-each-ref", "--format=%(refname) %(objectname)"],
    )
}

fn rev(world: &World, repo: &Path, name: &str) -> String {
    world.git(repo, &["rev-parse", name])
}

fn replace(world: &World, repo: &str, branch: &str, expect: &str, with: &str) -> Output {
    replace_scoped(world, repo, branch, expect, with, &[])
}

/// [`replace`], with the term-scope options `scope`.
fn replace_scoped(
    world: &World,
    repo: &str,
    branch: &str,
    expect: &str,
    with: &str,
    scope: &[&str],
) -> Output {
    world
        .onevcs()
        .args(["replace-branch", branch, "--repo", repo])
        .args(["--expect", expect, "--with", with])
        .args(scope)
        .output()
        .expect("the binary runs")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// Assert no replacement of [`BRANCH`] was recorded: its stream was never written.
fn recorded_nothing(world: &World) {
    let read = world
        .onevcs()
        .args(["events", "replace-branch-feature-leaky"])
        .output()
        .expect("the binary runs");
    assert!(stderr(&read).contains("no event stream"), "{read:?}");
}

/// What a replacement leaves as it was in a repository of this host's: every ref, what
/// `HEAD` names, and the index and working tree.
fn local_state(world: &World, repo: &Path) -> [String; 3] {
    [
        refs(world, repo),
        world.git(repo, &["rev-parse", "--symbolic-full-name", "HEAD"]),
        world.git(repo, &["status", "--porcelain=v2", "--untracked-files=all"]),
    ]
}

/// A registered repository whose origin holds [`BRANCH`] at `old`, and whose checkout
/// holds `new`: the same three commits with the middle one's content changed.
struct Rewritten {
    fixture: Fixture,
    old: String,
    new: String,
}

impl Rewritten {
    fn new() -> Self {
        let fixture = Fixture::local(&local_direct());
        let (world, checkout) = (&fixture.world, &fixture.checkout);
        world.git(checkout, &["checkout", "-q", "-b", BRANCH]);
        world.commit_file(checkout, "one.txt", "one\n", "feat: one");
        world.commit_file(checkout, "data.txt", "must not stay\n", "feat: data");
        world.commit_file(checkout, "three.txt", "three\n", "feat: three");
        world.git(checkout, &["push", "-q", "origin", BRANCH]);
        let old = rev(world, checkout, BRANCH);
        // On no branch, as a caller's rewriting tool may leave it.
        world.git(checkout, &["checkout", "-q", "--detach", "HEAD~2"]);
        world.commit_file(checkout, "data.txt", "clean\n", "feat: data");
        world.git(checkout, &["cherry-pick", &old]);
        let new = rev(world, checkout, "HEAD");
        world.git(checkout, &["checkout", "-q", "main"]);
        Self { fixture, old, new }
    }

    fn world(&self) -> &World {
        &self.fixture.world
    }

    fn refs(&self) -> String {
        refs(self.world(), &self.fixture.origin)
    }

    fn replace(&self) -> Output {
        replace(self.world(), "project", BRANCH, &self.old, &self.new)
    }

    /// Assert the verb refused with `code`, saying `said`, and that the origin is as
    /// `before` listed it.
    fn refused(&self, output: &Output, code: i32, said: &str, before: &str) {
        let wrote = stderr(output);
        assert_eq!(output.status.code(), Some(code), "{wrote}");
        assert!(wrote.contains(said), "it says {said:?}: {wrote}");
        assert_eq!(self.refs(), before, "the origin is unchanged");
        assert!(
            !wrote.contains("Fetch the branch") || code == 3,
            "only a failed lease sends the caller to fetch: {wrote}"
        );
    }

    /// Somebody else's clone of the origin, on [`BRANCH`] with a commit nobody pushed yet.
    fn somebody_elses(&self) -> PathBuf {
        let elsewhere = self.world().clone_of(&self.fixture.origin, "elsewhere");
        self.world().git(&elsewhere, &["checkout", "-q", BRANCH]);
        self.world()
            .commit_file(&elsewhere, "newer.txt", "newer\n", "feat: newer work");
        elsewhere
    }
}

#[test]
fn a_rewritten_branch_replaces_its_head_on_the_origin_and_one_event_says_so() {
    let rewritten = Rewritten::new();
    let world = rewritten.world();
    let (origin, checkout) = (&rewritten.fixture.origin, &rewritten.fixture.checkout);
    world.git(checkout, &["push", "-q", "origin", "main:feature/other"]);
    let before = rewritten.refs();
    // Uncommitted work beside the branch, which the push must not pick up or disturb.
    std::fs::write(checkout.join("unsaved.txt"), "unsaved\n").expect("work in progress");
    let local = local_state(world, checkout);

    // The repository by path here, and by alias in every journey below.
    let output = replace(
        world,
        &checkout.to_string_lossy(),
        BRANCH,
        &rewritten.old,
        &rewritten.new,
    );
    assert!(output.status.success(), "{}", stderr(&output));
    let said = String::from_utf8_lossy(&output.stdout).into_owned();
    for part in [
        &rewritten.old,
        &rewritten.new,
        "stay readable on the host by commit id",
    ] {
        assert!(said.contains(part), "{said}");
    }

    // The one ref moved, to the rewritten commit, and every other is where it was.
    assert_eq!(
        rewritten.refs(),
        before.replace(&rewritten.old, &rewritten.new)
    );
    assert_ne!(rewritten.old, rewritten.new);
    assert_eq!(local_state(world, checkout), local, "local copies stay");
    assert_eq!(
        world.git(origin, &["show", &format!("{BRANCH}:data.txt")]),
        "clean"
    );
    let subjects = world.git(origin, &["log", "--format=%s", BRANCH]);
    assert_eq!(
        subjects.lines().collect::<Vec<_>>(),
        [
            "feat: three",
            "feat: data",
            "feat: one",
            "chore: seed the repository"
        ]
    );

    let resolved = world.onevcs().args(["resolve", "project"]).output();
    let resolved: serde_json::Value =
        serde_json::from_slice(&resolved.expect("the binary runs").stdout).expect("one object");
    let events = world.events("replace-branch-feature-leaky");
    let [event] = events.as_slice() else {
        panic!("the replacement is recorded once: {events:#?}");
    };
    assert_eq!(event["kind"], "branch-replaced");
    assert_eq!(event["phase"], "development");
    assert_eq!(
        event["payload"],
        serde_json::json!({
            "identity": resolved["identity"],
            "branch": BRANCH,
            "remote": origin,
            "old_head": rewritten.old,
            "new_head": rewritten.new,
        })
    );
    // What the push was made from is gone with it.
    let scratch = world.home().join("workspaces/replacements");
    assert_eq!(std::fs::read_dir(scratch).expect("it is listed").count(), 0);
}

#[test]
fn an_annotated_tags_id_and_upper_case_ids_name_the_commits_they_stand_for() {
    let rewritten = Rewritten::new();
    let (world, checkout) = (rewritten.world(), &rewritten.fixture.checkout);
    world.git(
        checkout,
        &["tag", "-a", "-m", "clean", "v1", &rewritten.new],
    );
    let tag = rev(world, checkout, "v1");
    assert_ne!(tag, rewritten.new, "the tag is an object of its own");
    let output = replace(
        world,
        "project",
        BRANCH,
        &rewritten.old.to_uppercase(),
        &tag.to_uppercase(),
    );
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(rev(world, &rewritten.fixture.origin, BRANCH), rewritten.new);
}

#[test]
fn a_commit_another_checkout_holds_goes_to_the_origin_the_checks_were_made_against() {
    let rewritten = Rewritten::new();
    let world = rewritten.world();
    let origin = &rewritten.fixture.origin;
    // A second registered checkout, the only one with the commit, has no hook, and its
    // origin became a repository whose default branch is the one being replaced.
    let second = world.clone_of(origin, "second");
    world
        .onevcs()
        .args(["register", &second.to_string_lossy()])
        .assert()
        .success();
    let mirror = world.path("mirror.git");
    world.git(
        &second,
        &[
            "clone",
            "-q",
            "--bare",
            &origin.to_string_lossy(),
            &mirror.to_string_lossy(),
        ],
    );
    world.git(
        &mirror,
        &["symbolic-ref", "HEAD", &format!("refs/heads/{BRANCH}")],
    );
    world.git(
        &second,
        &["remote", "set-url", "origin", &mirror.to_string_lossy()],
    );
    world.git(&second, &["checkout", "-q", "--detach", &rewritten.old]);
    world.commit_file(&second, "data.txt", "cleaned elsewhere\n", "feat: data");
    let new = rev(world, &second, "HEAD");
    let (before, mirrored) = (rewritten.refs(), refs(world, &mirror));
    let runs = world.path("hook-runs");
    rewritten
        .fixture
        .verified_by(&format!("cat data.txt >>'{}'", runs.display()));

    let output = replace(world, "project", BRANCH, &rewritten.old, &new);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(
        refs(world, &mirror),
        mirrored,
        "the other origin is untouched"
    );
    assert_eq!(rewritten.refs(), before.replace(&rewritten.old, &new));
    let event = &world.events("replace-branch-feature-leaky")[0];
    assert_eq!(event["payload"]["remote"], serde_json::json!(origin));
    assert_eq!(
        std::fs::read_to_string(&runs).expect("the repository's hook ran"),
        "cleaned elsewhere\n"
    );
}

#[test]
fn a_branch_that_moved_on_the_origin_fails_the_lease_and_is_left_alone() {
    let rewritten = Rewritten::new();
    let world = rewritten.world();
    let elsewhere = rewritten.somebody_elses();
    world.git(&elsewhere, &["push", "-q", "origin", BRANCH]);
    let moved = rewritten.refs();
    let output = rewritten.replace();
    rewritten.refused(&output, 3, "the lease on \"feature/leaky\" failed", &moved);
    assert!(stderr(&output).contains(&rev(world, &elsewhere, "HEAD")));

    world.git(&elsewhere, &["push", "-q", "origin", "--delete", BRANCH]);
    let gone = rewritten.refs();
    let output = rewritten.replace();
    rewritten.refused(&output, 3, "the origin has no such branch", &gone);
    recorded_nothing(world);
}

#[test]
fn a_branch_that_moves_while_the_hook_runs_fails_the_lease_too() {
    let rewritten = Rewritten::new();
    let world = rewritten.world();
    let elsewhere = rewritten.somebody_elses();
    let newer = rev(world, &elsewhere, "HEAD");
    // Newer work lands after the verb read the origin and before its push reaches it.
    rewritten.fixture.verified_by(&format!(
        "unset $(git rev-parse --local-env-vars)\ngit -C '{}' push -q origin {BRANCH}",
        elsewhere.display()
    ));
    let output = rewritten.replace();
    let moved = rewritten.refs();
    rewritten.refused(&output, 3, "the lease on \"feature/leaky\" failed", &moved);
    assert_eq!(rev(world, &rewritten.fixture.origin, BRANCH), newer);
}

#[test]
fn base_branches_and_commits_that_replace_nothing_are_refused() {
    let rewritten = Rewritten::new();
    let world = rewritten.world();
    let (origin, checkout) = (&rewritten.fixture.origin, &rewritten.fixture.checkout);
    let (old, new) = (rewritten.old.as_str(), rewritten.new.as_str());
    let main = rev(world, checkout, "main");
    // The origin's default branch renamed since this host cloned it, so the base the
    // checkout registered and the origin's own default are two different branches.
    world.git(checkout, &["push", "-q", "origin", "main:trunk"]);
    world.git(origin, &["symbolic-ref", "HEAD", "refs/heads/trunk"]);
    let before = rewritten.refs();

    let missing = "0123456789abcdef0123456789abcdef01234567";
    for (branch, expect, with, said) in [
        ("main", main.as_str(), new, "is the registered base of"),
        ("trunk", &main, new, "is the default branch of the origin"),
        (BRANCH, old, missing, "does not exist in any checkout"),
        (BRANCH, old, old, "is the expected head"),
        (BRANCH, old, "HEAD", "is not a complete commit id"),
        (BRANCH, &old[..12], new, "is not a complete commit id"),
        ("feature/..", old, new, "is not a valid branch name"),
    ] {
        let output = replace(world, "project", branch, expect, with);
        rewritten.refused(&output, 2, said, &before);
        assert!(stderr(&output).contains("Nothing was pushed"));
    }
}

#[test]
fn an_origin_that_cannot_say_which_branch_is_its_default_refuses_the_verb() {
    let rewritten = Rewritten::new();
    let world = rewritten.world();
    let (origin, checkout) = (&rewritten.fixture.origin, &rewritten.fixture.checkout);
    let before = rewritten.refs();
    let away = world.path("away.git");
    std::fs::rename(origin, &away).expect("the origin goes away");
    let output = rewritten.replace();
    std::fs::rename(&away, origin).expect("the origin comes back");
    rewritten.refused(&output, 2, "ls-remote", &before);

    world.git(checkout, &["remote", "remove", "origin"]);
    let output = rewritten.replace();
    rewritten.refused(
        &output,
        2,
        "has no `origin` to replace a branch on",
        &before,
    );
}

#[test]
fn an_origin_whose_head_names_no_usable_branch_refuses_the_verb() {
    let rewritten = Rewritten::new();
    let world = rewritten.world();
    let origin = &rewritten.fixture.origin;
    // Another ref whose name ends in `HEAD` is advertised beside the origin's own, and
    // the branch it names is not the default one.
    world.git(origin, &["update-ref", "refs/heads/feature/other", "main"]);
    world.git(
        origin,
        &[
            "symbolic-ref",
            "refs/remotes/upstream/HEAD",
            "refs/heads/feature/other",
        ],
    );
    let main = rev(world, origin, "main");
    let refused = || {
        let before = rewritten.refs();
        let output = rewritten.replace();
        rewritten.refused(&output, 2, "names no default branch", &before);
    };
    world.git(origin, &["symbolic-ref", "HEAD", "refs/heads/gone"]);
    refused();
    world.git(origin, &["update-ref", "--no-deref", "HEAD", &main]);
    refused();
    // A default branch no verb could be given, which a remote may still name.
    world.git(origin, &["update-ref", "refs/heads/-dashed", &main]);
    world.git(origin, &["symbolic-ref", "HEAD", "refs/heads/-dashed"]);
    let before = rewritten.refs();
    let output = rewritten.replace();
    rewritten.refused(
        &output,
        2,
        "\"-dashed\" is a name git would not accept",
        &before,
    );
    recorded_nothing(world);

    // The advice in the refusal is what lets the verb through.
    world.git(origin, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    let output = rewritten.replace();
    assert!(output.status.success(), "{}", stderr(&output));
}

#[test]
fn an_origin_without_the_registered_base_refuses_the_verb_until_the_base_is_recorded_again() {
    let rewritten = Rewritten::new();
    let world = rewritten.world();
    let (origin, checkout) = (&rewritten.fixture.origin, &rewritten.fixture.checkout);
    // The default branch renamed on the host: `main` is gone, and this host still has it
    // recorded as the base.
    world.git(origin, &["branch", "-m", "main", "trunk"]);
    world.git(origin, &["symbolic-ref", "HEAD", "refs/heads/trunk"]);
    // Another ref whose name ends as the base's does is not the base.
    world.git(
        origin,
        &["update-ref", "refs/kept/refs/heads/main", "trunk"],
    );
    let before = rewritten.refs();
    let output = rewritten.replace();
    rewritten.refused(&output, 2, "\"main\", is missing from its origin", &before);
    assert!(stderr(&output).contains("Nothing was pushed"));
    recorded_nothing(world);

    // The advice in the refusal is what lets the verb through.
    for advised in ["git fetch origin", "git remote set-head origin trunk"] {
        assert!(stderr(&output).contains(advised), "{}", stderr(&output));
        let args = advised.split(' ').skip(1).collect::<Vec<_>>();
        world.git(checkout, &args);
    }
    let output = rewritten.replace();
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(
        rewritten.refs(),
        before.replace(&rewritten.old, &rewritten.new)
    );
}

#[test]
fn an_origin_that_will_not_say_where_the_branch_is_leaves_the_lease_to_the_push() {
    let rewritten = Rewritten::new();
    let world = rewritten.world();
    let checkout = &rewritten.fixture.checkout;
    let elsewhere = rewritten.somebody_elses();
    world.git(&elsewhere, &["push", "-q", "origin", BRANCH]);
    let moved = rewritten.refs();
    // The origin's own reader, which answers which branch is the default and then declines
    // the reads `silent` matches. The push asks through `receive-pack`, which still answers.
    let reads = world.path("origin-reads");
    let declining = |silent: &str| {
        let _ = std::fs::remove_file(&reads);
        let reader = world.path("upload-pack.sh");
        std::fs::write(
            &reader,
            format!(
                "echo read >>'{reads}'\ncase $(grep -c read '{reads}') in {silent}) exit 1;; \
                 esac\nexec git-upload-pack \"$@\"\n",
                reads = reads.display()
            ),
        )
        .expect("the reader is written");
        world.git(
            checkout,
            &[
                "config",
                "remote.origin.uploadpack",
                &format!("sh '{}'", reader.display()),
            ],
        );
    };

    // Declined before the push alone: the origin says afterwards where the branch is.
    declining("2");
    let output = rewritten.replace();
    rewritten.refused(&output, 3, "the lease on \"feature/leaky\" failed", &moved);
    let read = std::fs::read_to_string(&reads).expect("the origin was read");
    assert_eq!(read.lines().count(), 3, "the default, then twice the lease");

    // Declined afterwards too: what git wrote of the lease is all there is to report.
    declining("2|3");
    let output = rewritten.replace();
    rewritten.refused(&output, 1, "stale info", &moved);
    recorded_nothing(world);
}

#[test]
fn a_hooks_refusal_that_could_not_be_stored_is_still_the_refusal() {
    let rewritten = Rewritten::new();
    let before = rewritten.refs();
    rewritten
        .fixture
        .verified_by("echo 'the gate says no'; exit 1");
    // A file where the artifacts directory belongs, so no artifact can be written.
    let artifacts = rewritten.world().home().join("artifacts");
    assert!(!artifacts.exists(), "nothing has been stored yet");
    std::fs::write(&artifacts, "").expect("a file in the way");
    let output = rewritten.replace();
    rewritten.refused(&output, 1, "the gate says no", &before);
    let wrote = stderr(&output);
    assert!(wrote.contains("could not be stored anywhere"), "{wrote}");
    assert!(!wrote.contains("onevcs artifact cat"), "{wrote}");
    recorded_nothing(rewritten.world());
}

#[test]
fn the_pre_push_hook_rules_on_the_rewritten_tree_once() {
    let rewritten = Rewritten::new();
    let world = rewritten.world();
    let runs = world.path("hook-runs");
    let before = rewritten.refs();
    let ran = |verdict: &str| {
        rewritten.fixture.verified_by(&format!(
            "echo \"$(cat data.txt) against $ONEVCS_COMPARISON_BASE\" >>'{}'\n{verdict}",
            runs.display()
        ));
    };

    ran("echo 'the gate says no'; exit 1");
    let output = rewritten.replace();
    rewritten.refused(&output, 1, "the gate says no", &before);
    assert!(
        stderr(&output).contains("onevcs artifact cat"),
        "the refusal names where the hook's whole output is: {}",
        stderr(&output)
    );
    recorded_nothing(world);

    std::fs::remove_file(&runs).expect("the refusing hook ran");
    ran("true");
    let output = rewritten.replace();
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(
        std::fs::read_to_string(&runs).expect("the passing hook ran"),
        "clean against main\n",
        "once, in the tree being pushed, told the base it is compared with"
    );
    assert_eq!(
        rewritten.refs(),
        before.replace(&rewritten.old, &rewritten.new)
    );
}

#[test]
fn an_origin_that_declines_the_push_is_reported_as_that_and_not_as_the_lease() {
    let rewritten = Rewritten::new();
    let before = rewritten.refs();
    rewritten.world().install_pre_receive(
        &rewritten.fixture.origin,
        "echo 'this branch is protected' >&2; exit 1",
    );
    let output = rewritten.replace();
    rewritten.refused(&output, 1, "this branch is protected", &before);
    assert!(!stderr(&output).contains("the lease on"));
    recorded_nothing(rewritten.world());
}

#[test]
fn a_replacement_that_could_not_be_recorded_is_not_made() {
    let rewritten = Rewritten::new();
    let before = rewritten.refs();
    // A file where the streams directory belongs, so no stream can be opened.
    let streams = rewritten.world().home().join("streams");
    assert!(!streams.exists(), "nothing has been recorded yet");
    std::fs::write(&streams, "").expect("a file in the way");
    let output = rewritten.replace();
    rewritten.refused(&output, 2, "streams", &before);
}

#[test]
fn an_open_change_request_and_every_other_branch_are_left_to_the_host() {
    let hosted = Hosted::new(REVIEWED);
    let world = &hosted.world;
    let opened = world
        .onevcs()
        .args(["session", "open", "hosted", "--branch", BRANCH])
        .assert()
        .success();
    let stdout = &opened.get_output().stdout;
    let (token, worktree) = (crate::world::token_of(stdout), worktree_of(stdout));
    world.commit_file(&worktree, "data.txt", "must not stay\n", "feat: data");
    world
        .onevcs()
        .args(["publish", &token, "--draft"])
        .assert()
        .success();
    world.git(
        &hosted.checkout,
        &["push", "-q", "origin", "main:feature/other"],
    );
    let old = hosted.branch_on_origin(BRANCH).expect("it was published");
    // Rewritten in the session's worktree, so no registered checkout has the commit.
    std::fs::write(worktree.join("data.txt"), "clean\n").expect("the content is changed");
    world.git(&worktree, &["commit", "-q", "-a", "--amend", "--no-edit"]);
    let new = rev(world, &worktree, "HEAD");

    let before = refs(world, &hosted.origin);
    let calls = world.host_calls().len();
    let change = world.change_request(1);
    let copies = || [&hosted.checkout, &worktree].map(|copy| local_state(world, copy));
    let local = copies();
    let output = replace(world, "hosted", BRANCH, &old, &new);
    assert!(output.status.success(), "{}", stderr(&output));

    assert_eq!(refs(world, &hosted.origin), before.replace(&old, &new));
    // The one thing the host is asked is what the public boundary needs to know.
    let asked = world.host_calls().split_off(calls);
    assert!(
        asked.iter().all(|call| {
            call.contains("repos/acme-corp/hosted")
                && !["pulls", "-X", "--method", "graphql"]
                    .iter()
                    .any(|write| call.contains(write))
        }),
        "no call reads or writes a change request: {asked:#?}"
    );
    assert_eq!(world.change_request(1), change);
    assert_eq!(
        copies(),
        local,
        "the checkout's and the session's copies stay"
    );
    // A branch a session holds is recorded on that session's own stream.
    let [event] = &world.events_of(&token, "branch-replaced")[..] else {
        panic!("the session's stream carries the replacement once");
    };
    assert_eq!(event["payload"]["identity"], "github.com/acme-corp/hosted");
    assert_eq!(event["payload"]["new_head"], new.as_str());
}

#[test]
fn a_replacement_is_held_to_the_private_terms_of_the_scope_it_names() {
    let host = Boundary::with_private(&[]);
    host.private("otherhold/meadowlark", &[]);
    let world = &host.world;
    world.git(&host.public, &["checkout", "-q", "-b", BRANCH]);
    world.commit_file(&host.public, "a.md", "generic\n", "docs: add an example");
    world.git(&host.public, &["push", "-q", "origin", BRANCH]);
    let old = rev(world, &host.public, "HEAD");
    std::fs::write(host.public.join("a.md"), "from quietharbor\n").expect("a rewrite");
    world.git(
        &host.public,
        &["commit", "-q", "-a", "--amend", "--no-edit"],
    );
    let before = host.origin_refs();
    let new = rev(world, &host.public, "HEAD");
    let scoped = |expect: &str, with: &str, scope: &[&str]| {
        replace_scoped(world, "openwidget", BRANCH, expect, with, scope)
    };
    let owner = ["--term-scope", "github.com/hiddenco/quietharbor"];
    let other = ["--term-scope", "github.com/otherhold/meadowlark"];
    // Every scope that takes in the repository whose term the commit carries refuses it.
    host.refused(&scoped(&old, &new, &[]), "an added line", &before, "unset");
    host.refused(
        &scoped(&old, &new, &owner),
        "an added line",
        &before,
        "a scope naming the owner",
    );
    host.refused(
        &scoped(&old, &new, &[other, owner].concat()),
        "an added line",
        &before,
        "a scope naming both",
    );
    let output = scoped(&old, &new, &[&owner[..], &["--term-scope-empty"]].concat());
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(stderr(&output).contains("cannot be used with"));
    assert_eq!(
        host.origin_refs(),
        before,
        "the two flags exclude each other"
    );

    // A scope without that repository lets it through, and so does the empty one.
    let output = scoped(&old, &new, &other);
    host.published(&output, &before, "a scope naming another repository");
    assert_eq!(host.origin_refs(), before.replace(&old, &new));
    std::fs::write(host.public.join("a.md"), "quietharbor again\n").expect("a rewrite");
    world.git(
        &host.public,
        &["commit", "-q", "-a", "--amend", "--no-edit"],
    );
    let newer = rev(world, &host.public, "HEAD");
    let after = host.origin_refs();
    host.refused(&scoped(&new, &newer, &[]), "an added line", &after, "unset");
    let output = scoped(&new, &newer, &["--term-scope-empty"]);
    host.published(&output, &after, "an empty scope");
    assert_eq!(host.origin_refs(), before.replace(&old, &newer));
}

#[test]
fn the_help_names_what_is_refused_and_that_the_old_commits_stay_readable() {
    let world = World::new();
    let output = world
        .onevcs()
        .args(["replace-branch", "--help"])
        .output()
        .expect("the binary runs");
    let help = String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for stated in [
        "Refuses, pushing nothing",
        "the identity's registered base or the origin's default branch",
        "not the expected head, which is the lease failing",
        "does not exist in the repository, or equals the expected head",
        "does not have the registered base, or names no default branch",
        "`pre-push` hook refuses",
        "stay readable on the host by commit id, and in any fork or clone",
    ] {
        assert!(help.contains(stated), "help states {stated:?}: {help}");
    }
}
