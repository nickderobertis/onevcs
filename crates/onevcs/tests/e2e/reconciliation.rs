//! A publication uploads only what it screened, and delivers a change once.
//!
//! Two defects, and the journeys that hold their repairs. The first is the mutable
//! head: a publication read the branch's tip, held it to the public boundary, and
//! pushed the branch *by name*, so a commit its worker made meanwhile reached origin
//! unscreened — and the merge it then asked for named no head at all, so a branch
//! somebody moved on the host merged whatever it pointed at. The second is a lost
//! machine: a publication whose merge the host performed after this host stopped
//! hearing about it must recognise that delivery when the session is published again —
//! branch deleted or not, extra commits or not — rather than deliver a second time.
//!
//! Every journey drives the real compiled binary or the real library over real git, a
//! real bare origin, and the substituted `gh` (`world.rs` documents it), which is the one
//! thing doubled: GitHub's own decisioning. The cancellation journeys are in-process for
//! the reason `publication_watch.rs` is — a cancellation is handed over only by a caller
//! embedding the crate.

#![cfg(unix)]

// llmlint: ignore-file[expensive_tests_stay_behind_their_own_edge] every journey here is a
// publication or a host read driven end to end — `publish.rs`, `host.rs`, `git.rs`,
// `status.rs`, `patience.rs`, the boundary and the `gh` double together — and a change
// anywhere along that path can upload or deliver twice, which is the e2e tier's own
// breadth, so they belong on its edge. The longest wait is the three-second bound a
// publication gives a host that never answers.
// llmlint: ignore-file[e2e_not_mocked] the remote host's own decisioning — which change
// requests exist, what their checks say, whether a conditional merge is honoured — is
// the one boundary an offline gate cannot drive, and `world.rs`'s program answers it as
// `gh`. Every origin is a real bare repository, every checkout a real clone, every push a
// real `git push` whose effect is read off the origin, and the one other program
// substituted is `git`, with itself, by `racing.rs`.

use std::path::Path;

use onevcs::{
    ChangeRequest, FailureKind, Providers, PublicationCancellation, PublishOutcome, PublishRequest,
    RemoteHost,
};

use crate::boundary::Boundary;
use crate::host::Hosted;
use crate::library::{hosted, origin_tip, worked};
use crate::racing::{origin_has, RacingCommit};
use crate::world::{inhabit, Check, World};

/// Asks the host for the merge once the checks settle, with the draft lifecycle off.
const DIRECT_READY: &str =
    "{publication: change-direct, approvals: none, drafts: {disabled: true}}";

fn green() -> Check {
    Check {
        name: "gate",
        status: "completed",
        conclusion: Some("success"),
        required: true,
    }
}

fn opened(world: &World) -> usize {
    world
        .host_calls()
        .iter()
        .filter(|call| call.starts_with("pr create "))
        .count()
}

fn merges_asked(world: &World) -> usize {
    world
        .host_calls()
        .iter()
        .filter(|call| call.starts_with("pr merge "))
        .count()
}

fn hosted_tip(world: &World, origin: &Path, branch: &str) -> String {
    world
        .git(origin, &["rev-parse", &format!("refs/heads/{branch}")])
        .trim()
        .to_owned()
}

fn on_base(world: &World, origin: &Path) -> String {
    world.git(origin, &["ls-tree", "-r", "--name-only", "main"])
}

fn recorded(world: &World, number: u32, key: &str) -> String {
    std::fs::read_to_string(world.path(format!("gh-state/pr-{number}.env")))
        .unwrap_or_else(|e| panic!("change request {number} was opened: {e}"))
        .lines()
        .find_map(|line| line.strip_prefix(&format!("{key}=")).map(str::to_owned))
        .unwrap_or_default()
}

#[test]
fn a_commit_made_as_the_publishing_push_starts_is_neither_uploaded_nor_merged() {
    // A public destination, a private repository registered beside it, and a session
    // whose screened commit is neutral. As the publishing push starts, the worker
    // commits a file naming the private repository. The origin, the change request and
    // the base must all carry the screened commit and nothing of the raced one.
    let host = Boundary::with_private(&[]);
    crate::registry::configure_rules(
        &host.world,
        format!("version: 4\nrules: []\ndefault: {DIRECT_READY}\n"),
    );
    let world = &host.world;
    world.host_checks(&[green()]);
    let branch = "raced-publication";
    let (token, worktree) = host.session(branch);
    world.commit_file(
        &worktree,
        "example.md",
        "a generic example\n",
        "docs: add an example",
    );
    let screened = world
        .git(&worktree, &["rev-parse", "HEAD"])
        .trim()
        .to_owned();

    let racing = RacingCommit::new(
        world,
        branch,
        "raced.md",
        "ported from hiddenco/quietharbor\n",
    );
    let mut command = world.onevcs();
    command.args(["publish", &token]);
    racing.around(&mut command);
    let output = command.output().expect("the binary runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let raced = racing.raced();

    assert!(
        !origin_has(world, &host.origin, &raced),
        "the commit no screen read was never uploaded"
    );
    assert_eq!(
        recorded(world, 1, "PR_HEAD_SHA"),
        screened,
        "the change request was opened at the screened commit"
    );
    let base = on_base(world, &host.origin);
    assert!(
        base.contains("example.md"),
        "the screened work landed: {base}"
    );
    assert!(
        !base.contains("raced.md"),
        "nothing unscreened merged: {base}"
    );
    let pushes = world.events_of(&token, "push");
    let [push] = pushes.as_slice() else {
        panic!("one publishing push: {pushes:#?}");
    };
    assert_eq!(
        push["payload"]["head"].as_str(),
        Some(screened.as_str()),
        "the push's record names the commit that was uploaded: {push}"
    );
    assert!(
        world
            .git_raw(
                &worktree,
                &[
                    "merge-base",
                    "--is-ancestor",
                    &raced,
                    &format!("refs/heads/{branch}")
                ],
            )
            .status
            .success(),
        "the raced commit stays on the branch, where its worker left it"
    );
}

#[test]
fn a_commit_made_while_a_local_publication_waits_its_turn_is_not_squashed_or_described() {
    // A `local-direct` publication screens its branch, and then waits its turn; the
    // worker commits meanwhile, under a subject that would outrank the screened one, a
    // closing reference and an attestation of the step its screened history left
    // incomplete. The squash, its subject, what it closes, the attestations it carries
    // and the commit it says it landed are the screened commit's alone.
    let host = Boundary::with_private(&[]);
    let world = &host.world;
    let branch = "raced-squash";
    let (token, worktree) = host.session(branch);
    world.commit_file(
        &worktree,
        "half.md",
        "half an example\n",
        "docs: half an example\n\nOnevcs-Status: incomplete",
    );
    let incomplete = world
        .git(&worktree, &["rev-parse", "HEAD"])
        .trim()
        .to_owned();
    world.commit_file(
        &worktree,
        "example.md",
        "a generic example\n",
        "docs: add an example",
    );
    let screened = world
        .git(&worktree, &["rev-parse", "HEAD"])
        .trim()
        .to_owned();
    // The turn's own fetch is the publication's second: the first is its sync.
    let racing = RacingCommit::new(world, branch, "raced.md", "raced work\n")
        .at("fetch", 2)
        .message(&format!(
            "feat!: committed while the publication was queued\n\nCloses #7\n\
             Onevcs-Recovered-Incomplete: {incomplete}\n"
        ));
    let mut command = world.onevcs();
    command.args(["publish", &token]);
    racing.around(&mut command);
    let output = command.output().expect("the binary runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let raced = racing.raced();
    assert_ne!(raced, screened);

    let landed = world.git(&host.origin, &["show", "-s", "--format=%B", "main"]);
    assert!(
        landed.starts_with("docs: add an example"),
        "the subject is the screened commit's: {landed}"
    );
    assert!(!landed.contains("queued"), "{landed}");
    assert!(!landed.contains("#7"), "nothing raced is closed: {landed}");
    assert!(
        !landed.contains("Onevcs-Recovered-Incomplete:"),
        "nothing raced attests the incomplete step: {landed}"
    );
    assert!(
        landed.contains(&format!("Onevcs-Landed-Commit: {screened}")),
        "the landed commit named is the screened one: {landed}"
    );
    let base = on_base(world, &host.origin);
    assert!(base.contains("example.md"), "{base}");
    assert!(
        !base.contains("raced.md"),
        "nothing raced was squashed: {base}"
    );
    assert!(!origin_has(world, &host.origin, &raced));
    assert!(
        world
            .git_raw(
                &worktree,
                &[
                    "merge-base",
                    "--is-ancestor",
                    &raced,
                    &format!("refs/heads/{branch}")
                ],
            )
            .status
            .success(),
        "the raced commit stays on the branch"
    );
}

#[test]
fn a_local_publication_resynced_after_its_turn_screens_what_the_resync_took_up() {
    // The base moves while a `local-direct` publication waits its turn, so the turn
    // syncs the branch again — taking up a commit its worker made meanwhile, which names
    // a private repository. The re-synced head is screened before its squash, and the
    // base takes nothing of it.
    let host = Boundary::with_private(&[]);
    let world = &host.world;
    let branch = "resynced-private";
    let (token, worktree) = host.session(branch);
    world.commit_file(
        &worktree,
        "example.md",
        "a generic example\n",
        "docs: add an example",
    );
    let landing = world.path("somebody-else");
    let moved = world.path("moved-base");
    let racing = RacingCommit::new(
        world,
        branch,
        "ported.md",
        "ported from hiddenco/quietharbor\n",
    )
    .at("fetch", 2)
    .also(&format!(
        "set -e\ngit clone -q '{origin}' '{dir}'\n\
         printf 'other\\n' > '{dir}/other.md'\n\
         git -C '{dir}' add other.md\n\
         git -C '{dir}' -c user.name=other -c user.email=other@example.com \
         commit -q -m 'docs: somebody else lands'\n\
         git -C '{dir}' push -q origin HEAD:main\n\
         git -C '{dir}' rev-parse HEAD > '{moved}'\n",
        origin = host.origin.display(),
        dir = landing.display(),
        moved = moved.display(),
    ));
    let mut command = world.onevcs();
    command.args(["publish", &token]);
    racing.around(&mut command);
    let output = command.output().expect("the binary runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "refused: {stderr}");
    assert!(
        stderr.contains("public output carries a term of a private repository"),
        "{stderr}"
    );
    let raced = racing.raced();
    let moved = std::fs::read_to_string(&moved).expect("the base moved during the turn");
    assert_eq!(
        hosted_tip(world, &host.origin, "main"),
        moved.trim(),
        "the base is where somebody else left it"
    );
    let base = on_base(world, &host.origin);
    assert!(!base.contains("ported.md"), "{base}");
    assert!(
        !base.contains("example.md"),
        "nothing of the branch landed: {base}"
    );
    assert!(!origin_has(world, &host.origin, &raced));
}

#[test]
fn a_head_moved_on_the_host_after_its_last_read_is_never_merged() {
    // Somebody pushes to the change request's branch between the publication's last
    // read of the head and its merge. The merge names the head that was screened, so the
    // host refuses it rather than merging what nobody screened.
    let hosted = Hosted::new(DIRECT_READY);
    let world = &hosted.world;
    world.host_checks(&[green()]);
    let token = hosted.change("feature/moved-before-merge", "feat: the screened work");
    let base_before = hosted.branch_on_origin("main");
    std::fs::write(
        world.path("gh-state/race-before-merge"),
        "pushed by somebody else\n",
    )
    .expect("the race is armed");

    let output = world
        .onevcs()
        .args(["publish", &token])
        .output()
        .expect("the binary runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "the merge was refused: {stderr}");
    assert!(
        world.path("gh-state/raced-head").exists(),
        "the head moved before the merge was asked for"
    );
    let merge = world
        .host_calls()
        .into_iter()
        .find(|call| call.starts_with("pr merge "))
        .expect("a merge was asked for");
    assert!(
        merge.contains("--match-head-commit"),
        "the merge names the head it may merge: {merge}"
    );
    assert_eq!(
        hosted.branch_on_origin("main"),
        base_before,
        "the base never moved: {stderr}"
    );
    assert_eq!(recorded(world, 1, "PR_STATE"), "OPEN");
}

#[test]
fn a_continued_session_reuses_the_change_request_its_branch_already_has_open() {
    // A named branch continues the work already on it, and its publication adopts the
    // change request open from that branch into that base rather than opening another.
    let hosted = Hosted::new(crate::host::OPEN);
    let world = &hosted.world;
    world.host_checks(&[green()]);
    let branch = "feature/continued";
    let first = hosted.change(branch, "feat: the first half");
    world.onevcs().args(["publish", &first]).assert().success();
    assert_eq!(opened(world), 1);
    let first_head = hosted.branch_on_origin(branch).expect("pushed");
    // The host reports the change request's head as wherever its branch now stands, so
    // the second push's checks are read on the commit it pushed.
    std::fs::write(world.path("gh-state/head-noticed-after"), "0").expect("a host setting");

    let assert = world
        .onevcs()
        .args(["session", "open", "hosted", "--branch", branch])
        .assert()
        .success();
    let stdout = assert.get_output().stdout.clone();
    let (second, worktree) = (
        crate::world::token_of(&stdout),
        crate::world::worktree_of(&stdout),
    );
    assert_eq!(
        world.git(&worktree, &["rev-parse", "HEAD"]).trim(),
        first_head,
        "a named branch continues the work on it rather than cutting at the base"
    );
    world.commit_file(&worktree, "two.txt", "two\n", "feat: the second half");
    world.onevcs().args(["publish", &second]).assert().success();
    assert_eq!(opened(world), 1, "the open change request was reused");
    assert_eq!(
        recorded(world, 1, "PR_HEAD"),
        branch,
        "the one change request is the branch's"
    );

    // A fresh session, named nothing, still cuts at the base.
    let assert = world
        .onevcs()
        .args(["session", "open", "hosted"])
        .assert()
        .success();
    let fresh = crate::world::worktree_of(&assert.get_output().stdout);
    assert_eq!(
        world.git(&fresh, &["rev-parse", "HEAD"]).trim(),
        hosted.branch_on_origin("main").expect("the base"),
    );
}

/// A session whose merge the host performed while this host never heard back: the
/// merge's answer is lost and every read of it after fails, so the publication ends
/// `pushed-unverified` with the change merged on the host. Its branch is then deleted
/// from the origin, as GitHub deletes a merged head. Answers the session's token, its
/// worktree, and the base the merge put on the origin.
fn delivered_unheard(hosted: &Hosted, branch: &str) -> (String, std::path::PathBuf, String) {
    let world = &hosted.world;
    world.host_checks(&[green()]);
    let assert = world
        .onevcs()
        .args(["session", "open", "hosted", "--branch", branch])
        .assert()
        .success();
    let stdout = assert.get_output().stdout.clone();
    let (token, worktree) = (
        crate::world::token_of(&stdout),
        crate::world::worktree_of(&stdout),
    );
    world.commit_file(&worktree, "one.txt", "one\n", "feat: the delivered work");
    world.host_does_not_answer("pr merge", "lost:1");
    world.host_does_not_answer("pr view", "server-error:always");
    let output = world
        .onevcs()
        .args(["publish", &token])
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "3")
        .output()
        .expect("the binary runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "the merge's answer was lost: {stderr}"
    );
    assert_eq!(recorded(world, 1, "PR_STATE"), "MERGED", "{stderr}");
    std::fs::remove_file(world.path("gh-state/unanswered")).expect("the host answers again");
    world.git(
        &hosted.origin,
        &["update-ref", "-d", &format!("refs/heads/{branch}")],
    );
    let base = hosted.branch_on_origin("main").expect("the base");
    (token, worktree, base)
}

#[test]
fn a_merge_whose_answer_was_lost_is_recognised_after_its_branch_was_deleted() {
    let hosted = Hosted::new(DIRECT_READY);
    let world = &hosted.world;
    let branch = "feature/delivered";
    let (token, _worktree, base) = delivered_unheard(&hosted, branch);
    let merges = merges_asked(world);

    let output = world
        .onevcs()
        .args(["publish", &token])
        .output()
        .expect("the binary runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert_eq!(opened(world), 1, "no second change request: {stderr}");
    assert_eq!(merges_asked(world), merges, "no second merge: {stderr}");
    assert_eq!(
        hosted.branch_on_origin("main"),
        Some(base),
        "the base carries the work once"
    );
    assert_eq!(
        hosted.branch_on_origin(branch),
        None,
        "the deleted branch was not pushed back"
    );
}

#[test]
fn a_delivery_at_the_very_head_is_recognised_after_its_base_was_rewound() {
    // The host merged the session's head and was never heard back; the base was then
    // rewound past that merge, so the branch, still at the delivered head, is not
    // carried by the base. The delivery is recognised from the host's merged head all
    // the same — nothing pushed, nothing opened or merged again — and with nothing
    // beyond that head, there are no extra commits to name.
    let hosted = Hosted::new(DIRECT_READY);
    let world = &hosted.world;
    let branch = "feature/delivered-then-rewound";
    let (token, _worktree, base) = delivered_unheard(&hosted, branch);
    let landing = recorded(world, 1, "PR_MERGE_COMMIT");
    assert_eq!(base, landing, "the merge is the base's tip");
    let rewound = world
        .git(&hosted.origin, &["rev-parse", "main^"])
        .trim()
        .to_owned();
    world.git(&hosted.origin, &["update-ref", "refs/heads/main", &rewound]);
    let merges = merges_asked(world);

    let output = world
        .onevcs()
        .args(["publish", &token])
        .output()
        .expect("the binary runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let answered = String::from_utf8_lossy(&output.stdout);
    assert!(
        answered.contains(&format!("merged at {landing}")),
        "the delivery is reported at its landing commit: {answered}"
    );
    assert!(
        !stderr.contains("not a second delivery"),
        "nothing lies beyond the delivered head: {stderr}"
    );
    assert_eq!(opened(world), 1, "no second change request: {stderr}");
    assert_eq!(merges_asked(world), merges, "no second merge: {stderr}");
    assert_eq!(
        hosted.branch_on_origin("main"),
        Some(rewound),
        "the base is where it was rewound to"
    );
    assert_eq!(hosted.branch_on_origin(branch), None, "nothing was pushed");
}

#[test]
fn commits_beyond_a_delivered_head_are_kept_and_not_delivered_a_second_time() {
    let hosted = Hosted::new(DIRECT_READY);
    let world = &hosted.world;
    let branch = "feature/delivered-and-more";
    let (token, worktree, base) = delivered_unheard(&hosted, branch);
    let delivered = recorded(world, 1, "PR_HEAD_SHA");
    let landing = recorded(world, 1, "PR_MERGE_COMMIT");
    world.commit_file(
        &worktree,
        "two.txt",
        "two\n",
        "feat: more work after the merge",
    );
    let extra = world
        .git(&worktree, &["rev-parse", "HEAD"])
        .trim()
        .to_owned();

    let output = world
        .onevcs()
        .args(["publish", &token])
        .output()
        .expect("the binary runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let answered = String::from_utf8_lossy(&output.stdout);
    assert!(
        answered.contains(&format!("merged at {landing}")),
        "the delivery is reported at its landing commit: {answered}"
    );
    for named in [&delivered, &landing, &extra] {
        assert!(
            stderr.contains(named.as_str()),
            "stderr names {named}: {stderr}"
        );
    }
    assert!(stderr.contains("not a second delivery"), "{stderr}");
    assert!(
        stderr.contains(&format!("from head {delivered}. ")),
        "the diagnostic reads as one sentence: {stderr}"
    );
    assert_eq!(opened(world), 1, "no second change request");
    assert_eq!(
        hosted.branch_on_origin("main"),
        Some(base),
        "nothing more landed"
    );
    assert_eq!(hosted.branch_on_origin(branch), None, "nothing was pushed");
    assert!(!origin_has(world, &hosted.origin, &extra));

    // The extra commit outlives the session: its close hands the branch back carrying
    // it, and the recovery report still lists the branch as owed.
    world
        .onevcs()
        .args(["session", "close", &token])
        .assert()
        .success();
    assert_eq!(
        world
            .git(
                &hosted.checkout,
                &["rev-parse", &format!("refs/heads/{branch}")]
            )
            .trim(),
        extra,
        "the handed-back branch carries the extra commit"
    );
    let listed = world
        .onevcs()
        .args(["recoverable", "--repo", "hosted", "--json"])
        .assert()
        .success();
    let rows: Vec<serde_json::Value> =
        serde_json::from_slice(&listed.get_output().stdout).expect("a JSON array");
    assert!(
        rows.iter().any(|row| row["branch"]["branch"] == branch),
        "the branch is still owed: {rows:#?}"
    );
}

#[test]
fn a_stacked_merge_into_the_branch_below_is_not_a_delivery_onto_the_root() {
    // A session stacked on the change below it publishes into that branch, and the host
    // merges it there without this host hearing back. The change below then lands on
    // the root and is deleted, so the session's next publication resolves to the root:
    // the merge its stream recorded queuing was into another base, and is not this
    // publication's delivery. The host is not asked about it, and the work since
    // publishes onto the root as any work does — one new change request, merged once.
    let hosted = Hosted::new(DIRECT_READY);
    let world = &hosted.world;
    world.host_checks(&[green()]);
    let (token, worktree) = crate::host::hosted_stack(&hosted, "feature/filter");
    world.host_does_not_answer("pr merge", "lost:1");
    world.host_does_not_answer("pr view", "server-error:always");
    let output = world
        .onevcs()
        .args(["publish", &token])
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "3")
        .output()
        .expect("the binary runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "the merge's answer was lost: {stderr}"
    );
    assert_eq!(recorded(world, 1, "PR_BASE"), "feature/engine", "{stderr}");
    assert_eq!(recorded(world, 1, "PR_STATE"), "MERGED", "{stderr}");
    std::fs::remove_file(world.path("gh-state/unanswered")).expect("the host answers again");
    crate::host::squash_the_change_below(&hosted, true);
    world.commit_file(
        &worktree,
        "two.txt",
        "two\n",
        "feat: more work after the merge",
    );

    let output = world
        .onevcs()
        .args(["publish", &token])
        .output()
        .expect("the binary runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(
        !stderr.contains("already delivered"),
        "a merge into the branch below is not read as this delivery: {stderr}"
    );
    assert_eq!(opened(world), 2, "the work since opened its own: {stderr}");
    assert_eq!(recorded(world, 2, "PR_BASE"), "main");
    assert_eq!(recorded(world, 2, "PR_STATE"), "MERGED");
    assert!(
        on_base(world, &hosted.origin).contains("two.txt"),
        "the work since landed on the root"
    );
}

#[test]
fn a_delivery_whose_merge_cannot_be_read_is_neither_pushed_nor_delivered_again() {
    // The session handed its change request to the host to land, and the host will not
    // say whether it merged. That is no answer, so nothing is pushed and nothing opened.
    let hosted = Hosted::new(DIRECT_READY);
    let world = &hosted.world;
    let branch = "feature/delivered-unread";
    let (token, worktree, base) = delivered_unheard(&hosted, branch);
    // Work beyond the delivery, so there is something to publish and the publication
    // has to know what was delivered before it can push.
    world.commit_file(
        &worktree,
        "two.txt",
        "two\n",
        "feat: more work after the merge",
    );
    world.host_does_not_answer("pr view", "server-error:always");

    let output = world
        .onevcs()
        .args(["publish", &token])
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "3")
        .output()
        .expect("the binary runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(2),
        "unanswered, not refused: {stderr}"
    );
    assert!(stderr.contains("nothing was pushed"), "{stderr}");
    assert_eq!(opened(world), 1, "no second change request: {stderr}");
    assert_eq!(hosted.branch_on_origin(branch), None, "nothing was pushed");
    assert_eq!(
        hosted.branch_on_origin("main"),
        Some(base),
        "nothing landed"
    );
}

/// GitHub, as a host written before `merged_head` sees it: every other method a
/// publication asks is answered by the real `GitHub`, and the merged head is not, so it
/// is the trait's own default that answers it.
struct BeforeMergedHead(onevcs::GitHub);

impl onevcs::Hosting for BeforeMergedHead {
    fn for_repo(&self, slug: &str) -> onevcs::Result<Box<dyn RemoteHost>> {
        Ok(Box::new(Self(onevcs::GitHub::new(slug)?)))
    }
}

impl RemoteHost for BeforeMergedHead {
    fn authenticated_user(&self) -> onevcs::Result<String> {
        self.0.authenticated_user()
    }
    fn open_change(&self, req: onevcs::ChangeSpec) -> onevcs::Result<ChangeRequest> {
        self.0.open_change(req)
    }
    fn find_changes(&self, head: &str, base: &str) -> onevcs::Result<Vec<ChangeRequest>> {
        self.0.find_changes(head, base)
    }
    fn change_checks(&self, cr: &ChangeRequest) -> onevcs::Result<onevcs::ChangeChecks> {
        self.0.change_checks(cr)
    }
    fn check_log(
        &self,
        cr: &ChangeRequest,
        check: &onevcs::Check,
    ) -> onevcs::Result<onevcs::ArtifactId> {
        self.0.check_log(cr, check)
    }
    fn merge(
        &self,
        cr: &ChangeRequest,
        policy: onevcs::MergePolicy,
    ) -> onevcs::Result<onevcs::MergeOutcome> {
        self.0.merge(cr, policy)
    }
    fn merged_at(&self, cr: &ChangeRequest) -> onevcs::Result<Option<onevcs::Sha>> {
        self.0.merged_at(cr)
    }
    fn merge_time(&self, cr: &ChangeRequest) -> onevcs::Result<Option<String>> {
        self.0.merge_time(cr)
    }
    fn mergeability(&self, cr: &ChangeRequest) -> onevcs::Result<onevcs::Mergeability> {
        self.0.mergeability(cr)
    }
    fn ready_for_review(&self, cr: &ChangeRequest) -> onevcs::Result<()> {
        self.0.ready_for_review(cr)
    }
    fn is_draft(&self, cr: &ChangeRequest) -> onevcs::Result<bool> {
        self.0.is_draft(cr)
    }
    fn required_checks_on(&self, base: &str) -> onevcs::Result<onevcs::RequiredChecks> {
        self.0.required_checks_on(base)
    }
    fn requires_up_to_date(&self, base: &str) -> onevcs::Result<bool> {
        self.0.requires_up_to_date(base)
    }
    fn allows_auto_merge(&self) -> onevcs::Result<bool> {
        self.0.allows_auto_merge()
    }
    fn visibility(&self) -> onevcs::Result<onevcs::Visibility> {
        self.0.visibility()
    }
    fn change_description(&self, cr: &ChangeRequest) -> onevcs::Result<onevcs::Description> {
        self.0.change_description(cr)
    }
    fn describe_change(
        &self,
        cr: &ChangeRequest,
        title: Option<&str>,
        body: &str,
    ) -> onevcs::Result<()> {
        self.0.describe_change(cr, title, body)
    }
    fn head_activity(&self, cr: &ChangeRequest) -> onevcs::Result<onevcs::HeadActivity> {
        self.0.head_activity(cr)
    }
}

#[test]
fn a_host_with_no_merged_head_read_publishes_a_queued_session_again_as_it_always_did() {
    // The session opened its change request and queued it to land, and the host merged
    // it unheard. Published again over a host that has no merged-head read at all — its
    // default answers that the read is not implemented — there is no answer to refuse
    // on and none to recognise a delivery from, so the publication goes on exactly as it
    // did before the check existed: the merged change request is not open, so the work
    // since opens its own, which merges onto the base. Nothing is refused for the host
    // lacking the read.
    let hosted = Hosted::new(DIRECT_READY);
    let world = &hosted.world;
    let branch = "feature/delivered-before-the-read";
    let (token, worktree, _base) = delivered_unheard(&hosted, branch);
    assert!(
        stream_has(world, &token, "merge-queued"),
        "the session recorded queuing its merge"
    );
    world.commit_file(
        &worktree,
        "two.txt",
        "two\n",
        "feat: more work after the merge",
    );
    assert!(
        matches!(
            BeforeMergedHead(onevcs::GitHub::new("acme-corp/hosted").expect("a repository"))
                .merged_head(&ChangeRequest {
                    id: onevcs::ChangeId("1".to_owned()),
                    url: url::Url::parse("https://github.com/acme-corp/hosted/pull/1")
                        .expect("a URL"),
                    head_sha: onevcs::Sha(recorded(world, 1, "PR_HEAD_SHA")),
                    base: "main".to_owned(),
                }),
            Err(onevcs::Error::NotImplemented { .. })
        ),
        "the host has no merged-head read"
    );
    let merges = merges_asked(world);

    inhabit(world);
    let published = onevcs::publish(
        &Providers {
            vcs: Providers::real().vcs,
            hosting: &BeforeMergedHead(
                onevcs::GitHub::new("acme-corp/hosted").expect("a repository"),
            ),
        },
        &onevcs::SessionToken(token.clone()),
        &PublishRequest::default(),
    )
    .expect("the publication runs");
    let PublishOutcome::Merged(_) = &published.outcome else {
        panic!("landed as before the check: {published:?}");
    };
    assert_eq!(
        opened(world),
        2,
        "the work since opened its own change request"
    );
    assert_eq!(recorded(world, 2, "PR_BASE"), "main");
    assert_eq!(recorded(world, 2, "PR_STATE"), "MERGED");
    assert_eq!(merges_asked(world), merges + 1, "one merge was asked for");
    assert!(
        on_base(world, &hosted.origin).contains("two.txt"),
        "the work since landed on the base"
    );
}

#[test]
fn a_branch_rewritten_past_its_delivered_head_is_refused_and_kept() {
    // The delivered head is no longer in the branch's history: the branch was rewritten
    // after its change merged. That is neither the delivery nor work beyond it.
    let hosted = Hosted::new(DIRECT_READY);
    let world = &hosted.world;
    let branch = "feature/delivered-then-rewritten";
    let (token, worktree, base) = delivered_unheard(&hosted, branch);
    world.git(&worktree, &["reset", "-q", "--hard", "HEAD~1"]);
    world.commit_file(
        &worktree,
        "other.txt",
        "other\n",
        "feat: a rewritten history",
    );
    let rewritten = world
        .git(&worktree, &["rev-parse", "HEAD"])
        .trim()
        .to_owned();

    let output = world
        .onevcs()
        .args(["publish", &token])
        .output()
        .expect("the binary runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(3), "a sync conflict: {stderr}");
    assert!(
        stderr.contains(&recorded(world, 1, "PR_HEAD_SHA")),
        "the refusal names the delivered head: {stderr}"
    );
    assert_eq!(opened(world), 1, "no second change request");
    assert_eq!(hosted.branch_on_origin(branch), None, "nothing was pushed");
    assert!(!origin_has(world, &hosted.origin, &rewritten));
    assert_eq!(
        hosted.branch_on_origin("main"),
        Some(base),
        "nothing landed"
    );
    assert_eq!(
        world
            .git(&worktree, &["rev-parse", &format!("refs/heads/{branch}")])
            .trim(),
        rewritten,
        "the rewritten work stays on its branch"
    );
}

#[test]
fn a_head_the_host_moved_to_private_content_is_refused_before_its_merge() {
    // Somebody pushes a commit naming a private repository onto the change request's
    // branch after its checks settle. The publication takes up that head to settle its
    // checks again, and screens it first — though no push of its own follows — so the
    // merge is never asked for.
    let host = Boundary::with_private(&[]);
    crate::registry::configure_rules(
        &host.world,
        format!("version: 4\nrules: []\ndefault: {DIRECT_READY}\n"),
    );
    let world = &host.world;
    world.host_notices_the_push_after(0);
    world.host_checks(&[green()]);
    let branch = "moved-to-private";
    let (token, worktree) = host.session(branch);
    world.commit_file(
        &worktree,
        "example.md",
        "a generic example\n",
        "docs: add an example",
    );
    let pusher = world.path("pusher");
    // The second reading of the rollup is the first after the checks settled.
    world.host_acts_at_reading(
        2,
        &format!(
            "set -e\ngit clone -q \"$ORIGIN\" '{dir}'\n\
             git -C '{dir}' checkout -q {branch}\n\
             printf 'ported from hiddenco/quietharbor\\n' > '{dir}/ported.md'\n\
             git -C '{dir}' add ported.md\n\
             git -C '{dir}' commit -q -m 'docs: port an example'\n\
             git -C '{dir}' push -q origin {branch}\n",
            dir = pusher.display(),
        ),
    );

    let output = world
        .onevcs()
        .args(["publish", &token])
        .output()
        .expect("the binary runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "refused: {stderr}");
    assert!(
        world.path("gh-state/on-reading/2.done").exists(),
        "the head moved on the host: {stderr}"
    );
    assert!(stderr.contains("recorded privately at "), "{stderr}");
    assert_eq!(merges_asked(world), 0, "no merge was asked for: {stderr}");
    let base = on_base(world, &host.origin);
    assert!(
        !base.contains("ported.md"),
        "nothing unscreened merged: {base}"
    );
    assert!(
        !base.contains("example.md"),
        "nothing merged at all: {base}"
    );
    assert_eq!(recorded(world, 1, "PR_STATE"), "OPEN");
}

struct When<F: Fn() -> bool>(F);

impl<F: Fn() -> bool> PublicationCancellation for When<F> {
    fn is_cancelled(&self) -> bool {
        (self.0)()
    }
}

fn stream_has(world: &World, token: &str, kind: &str) -> bool {
    std::fs::read_to_string(world.home().join(format!("streams/{token}.ndjson")))
        .is_ok_and(|stream| stream.contains(&format!("\"kind\":\"{kind}\"")))
}

#[test]
fn a_cancellation_stops_the_change_requests_opening_and_its_merge() {
    // Cancelled once the host has been asked whether a change request is open — after
    // the push, before any is opened: none is opened.
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, DIRECT_READY);
    world.install_fake_host(&origin);
    world.host_checks(&[green()]);
    let session = worked(&world, "feature/cancelled-at-create");
    let listed = || {
        world
            .host_calls()
            .iter()
            .any(|call| call.contains("/pulls?head="))
    };
    let published = onevcs::publish_with_cancellation(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
        &When(listed),
    )
    .expect("a cancelled publication is an outcome");
    let PublishOutcome::Failed { kind, reason, .. } = &published.outcome else {
        panic!("cancelled: {published:?}");
    };
    assert_eq!(*kind, FailureKind::Cancelled, "{reason}");
    assert!(reason.contains("no change request was opened"), "{reason}");
    assert!(
        origin_tip(&world, &origin, &session.branch).is_some(),
        "the push ran"
    );
    assert_eq!(opened(&world), 0, "no change request was opened");

    // Published again, and cancelled once the merge is queued — after its checks
    // settled, before the merge is asked for: no merge is asked for.
    let base = origin_tip(&world, &origin, "main");
    let token = session.token.0.clone();
    let queued = || stream_has(&world, &token, "merge-queued");
    let published = onevcs::publish_with_cancellation(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
        &When(queued),
    )
    .expect("a cancelled publication is an outcome");
    let PublishOutcome::Failed { kind, reason, .. } = &published.outcome else {
        panic!("cancelled: {published:?}");
    };
    assert_eq!(*kind, FailureKind::Cancelled, "{reason}");
    assert!(reason.contains("no merge was asked for"), "{reason}");
    assert_eq!(opened(&world), 1, "the change request was opened this time");
    assert_eq!(merges_asked(&world), 0, "no merge was asked for");
    assert_eq!(
        origin_tip(&world, &origin, "main"),
        base,
        "the base never moved"
    );
}

/// `change-auto` with the draft lifecycle off and no approvals: its merge is armed on
/// the host as soon as its checks let it, or when its watch elapses.
const AUTO_READY: &str = "{publication: change-auto, approvals: none, drafts: {disabled: true}}";

/// The cancelled ending, no merge request sent, no armed merge on the host or in the
/// stream, and the base where it was.
fn nothing_armed(
    world: &World,
    origin: &Path,
    token: &str,
    base: &Option<String>,
    published: &onevcs::Publication,
) {
    let PublishOutcome::Failed {
        kind,
        reason,
        armed,
        ..
    } = &published.outcome
    else {
        panic!("cancelled: {published:?}");
    };
    assert_eq!(*kind, FailureKind::Cancelled, "{reason}");
    assert!(reason.contains("no merge was asked for"), "{reason}");
    assert!(armed.is_none(), "no armed merge is reported: {armed:?}");
    assert_eq!(merges_asked(world), 0, "no merge was asked for");
    assert!(
        !world.path("gh-state/auto-1").exists(),
        "the host holds no armed merge"
    );
    assert!(
        world.events_of(token, "merge-armed").is_empty(),
        "no armed merge is recorded"
    );
    assert_eq!(
        &origin_tip(world, origin, "main"),
        base,
        "the base never moved"
    );
}

#[test]
fn a_cancellation_stops_an_automatic_merge_being_armed_and_a_later_publication_lands_once() {
    // Green checks, so the merge is armed straight from the watch — cancelled once the
    // merge is queued, which is recorded before the merge is asked for.
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, AUTO_READY);
    world.install_fake_host(&origin);
    world.host_checks(&[green()]);
    let session = worked(&world, "feature/cancelled-at-arming");
    let base = origin_tip(&world, &origin, "main");
    let token = session.token.0.clone();
    let queued = || stream_has(&world, &token, "merge-queued");
    let published = onevcs::publish_with_cancellation(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
        &When(queued),
    )
    .expect("a cancelled publication is an outcome");
    nothing_armed(&world, &origin, &token, &base, &published);
    assert_eq!(opened(&world), 1, "the change request was opened");

    // The `merge-queued` the cancelled run recorded is no delivery: published again,
    // the host is asked, answers that nothing merged, and the same change request is
    // merged once.
    let published = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("the publication runs");
    let PublishOutcome::Merged(_) = &published.outcome else {
        panic!("landed: {published:?}");
    };
    assert_eq!(opened(&world), 1, "no second change request");
    assert_eq!(merges_asked(&world), 1, "one merge was asked for");
    assert_ne!(origin_tip(&world, &origin, "main"), base, "the base moved");
}

#[test]
fn a_cancellation_after_a_watch_elapses_arms_no_merge() {
    // Checks that never settle, so the watch elapses and the publication goes to arm
    // the host's own merge — cancelled once it has read whether the repository allows
    // auto-merge, which is after the elapse and before the merge is asked for.
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, AUTO_READY);
    world.install_fake_host(&origin);
    world.host_checks(&[Check {
        name: "gate",
        status: "in_progress",
        conclusion: None,
        required: true,
    }]);
    let session = worked(&world, "feature/cancelled-after-elapse");
    let base = origin_tip(&world, &origin, "main");
    let token = session.token.0.clone();
    let read_the_setting = || {
        world
            .host_calls()
            .iter()
            .any(|call| call.starts_with("api graphql ") && call.contains("autoMergeAllowed"))
    };
    std::env::set_var("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1");
    let published = onevcs::publish_with_cancellation(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
        &When(read_the_setting),
    )
    .expect("a cancelled publication is an outcome");
    std::env::remove_var("ONEVCS_CHECKS_TIMEOUT_SECONDS");
    assert!(read_the_setting(), "the watch elapsed into arming");
    nothing_armed(&world, &origin, &token, &base, &published);
}

/// One merged, closed or open change request in the substituted host's records.
fn seed(world: &World, number: u32, head: &str, state: &str) {
    let sha = format!("{number:040x}");
    let mut record = format!(
        "PR_NUMBER={number}\nPR_URL=https://github.com/acme-corp/hosted/pull/{number}\n\
         PR_STATE={state}\nPR_HEAD={head}\nPR_BASE=main\nPR_HEAD_SHA={sha}\n"
    );
    if state == "MERGED" {
        record.push_str(&format!(
            "PR_MERGE_COMMIT={sha}\nPR_MERGED_AT=2026-12-01T00:00:00Z\n"
        ));
    } else {
        record.push_str("PR_MERGE_COMMIT=\n");
    }
    std::fs::write(world.path(format!("gh-state/pr-{number}.env")), record).expect("a record");
}

#[test]
fn the_merged_lookup_answers_every_page_and_the_open_lookup_stays_open_only() {
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, DIRECT_READY);
    world.install_fake_host(&origin);
    std::fs::create_dir_all(world.path("gh-state")).expect("the host's state");
    // More merged change requests from one head than one page holds, beside one open,
    // one closed unmerged, and merges from another head.
    let mut merged = Vec::new();
    for number in 1..=105 {
        seed(&world, number, "feature/landed", "MERGED");
        merged.push(number.to_string());
    }
    seed(&world, 106, "feature/landed", "OPEN");
    seed(&world, 107, "feature/landed", "CLOSED");
    for number in 108..=110 {
        seed(&world, number, "feature/elsewhere", "MERGED");
    }
    std::env::set_var("ONEVCS_GH", world.path("bin/gh"));
    std::env::set_var("ONEVCS_FAKE_GH_STATE", world.path("gh-state"));
    let host = onevcs::GitHub::new("acme-corp/hosted").expect("a repository");

    let found = host
        .find_merged_changes("feature/landed", "main")
        .expect("the host answers");
    let mut numbers: Vec<String> = found.iter().map(|change| change.id.0.clone()).collect();
    numbers.sort_by_key(|number| number.parse::<u32>().expect("a number"));
    assert_eq!(
        numbers, merged,
        "every merged change from that head, from every page"
    );
    assert!(found.iter().all(|change| change.base == "main"));
    assert!(
        found
            .iter()
            .all(|change| change.head_sha.0
                == format!("{:040x}", change.id.0.parse::<u32>().unwrap())),
        "each carries the head the host reports merging"
    );
    let listings = std::fs::read_to_string(world.path("gh-state/pull-listings.log"))
        .expect("the listings were recorded");
    assert_eq!(listings, "closed 1\nclosed 2\n", "two pages, and no more");

    // The open lookup is unchanged: the one open change request, and nothing merged.
    let open = host
        .find_changes("feature/landed", "main")
        .expect("the host answers");
    let open: Vec<&str> = open.iter().map(|change| change.id.0.as_str()).collect();
    assert_eq!(open, vec!["106"]);

    // None merged is an answer: empty, for a head nothing merged from.
    assert!(host
        .find_merged_changes("feature/never", "main")
        .expect("the host answers")
        .is_empty());

    // An entry this build cannot read refuses the whole read — on any page, a later one
    // after a page that read cleanly included — rather than answering without it.
    let record = |number: u32| world.path(format!("gh-state/pr-{number}.env"));
    let amended = |number: u32, line: &str, check: &dyn Fn()| {
        let kept = std::fs::read_to_string(record(number)).expect("a record");
        std::fs::write(record(number), format!("{kept}{line}\n")).expect("amended");
        check();
        std::fs::write(record(number), kept).expect("restored");
    };
    let refused = |what: &str| {
        let answer = host.find_merged_changes("feature/landed", "main");
        assert!(answer.is_err(), "{what} is refused: {answer:?}");
    };
    // The last record in the listing's order is on its second page.
    amended(99, "PR_URL=not-a-url", &|| {
        std::fs::remove_file(world.path("gh-state/pull-listings.log")).expect("reset");
        refused("an entry that is no URL");
        let listings = std::fs::read_to_string(world.path("gh-state/pull-listings.log"))
            .expect("the listings were recorded");
        assert_eq!(
            listings, "closed 1\nclosed 2\n",
            "refused on the second page"
        );
    });
    amended(7, "PR_HEAD_SHA=not-a-commit", &|| {
        refused("a head that is no commit")
    });
    amended(8, "PR_MERGED_AT_RAW=123", &|| {
        refused("a merged_at that is no time")
    });
    amended(8, "PR_MERGED_AT_RAW='\"not-a-time\"'", &|| {
        refused("a merged_at string that is no RFC 3339 time")
    });
    std::fs::write(world.path("gh-state/malformed"), "no-number").expect("malformed");
    refused("an entry with no number");
    std::fs::write(world.path("gh-state/malformed"), "listing-not-a-list").expect("malformed");
    refused("a listing that is not a list");
    std::fs::remove_file(world.path("gh-state/malformed")).expect("well-formed again");
    assert_eq!(
        host.find_merged_changes("feature/landed", "main")
            .expect("the host answers")
            .len(),
        105,
        "every record restored"
    );

    // A head or base git would not accept is refused before anything is asked.
    std::fs::remove_file(world.path("gh-state/pull-listings.log")).expect("reset");
    for (head, base) in [("feature..landed", "main"), ("feature/landed", "main..x")] {
        let answer = host.find_merged_changes(head, base);
        let Err(refused) = answer else {
            panic!("{head:?} into {base:?} is refused: {answer:?}");
        };
        assert!(
            refused
                .to_string()
                .contains("is a name git would not accept"),
            "{refused}"
        );
    }
    assert!(
        !world.path("gh-state/pull-listings.log").exists(),
        "nothing was listed for a name git would not accept"
    );

    // A merge is conditional on its head, so a head that would read as one of `gh`'s
    // flags is refused before the merge is asked for, under either merging policy.
    for policy in [
        onevcs::MergePolicy::ChangeDirect,
        onevcs::MergePolicy::ChangeAuto,
    ] {
        let at = ChangeRequest {
            id: onevcs::ChangeId("106".to_owned()),
            url: url::Url::parse("https://github.com/acme-corp/hosted/pull/106").expect("a URL"),
            head_sha: onevcs::Sha("--admin".to_owned()),
            base: "main".to_owned(),
        };
        let answer = host.merge(&at, policy);
        let Err(refused) = answer else {
            panic!("{policy:?}: a flag for a head is refused: {answer:?}");
        };
        assert!(
            refused.to_string().contains("change request head"),
            "{refused}"
        );
    }
    assert_eq!(merges_asked(&world), 0, "no merge was asked for");

    // A read that failed is no answer, never an empty one.
    world.host_does_not_answer("state=closed", "server-error:always");
    assert!(
        host.find_merged_changes("feature/landed", "main").is_err(),
        "an unanswered read refuses rather than saying nothing merged"
    );

    // And a host written before the read compiles, and is unanswered rather than empty.
    struct Earlier;
    impl RemoteHost for Earlier {
        fn authenticated_user(&self) -> onevcs::Result<String> {
            unreachable!("not driven")
        }
        fn open_change(&self, _: onevcs::ChangeSpec) -> onevcs::Result<ChangeRequest> {
            unreachable!("not driven")
        }
        fn find_changes(&self, _: &str, _: &str) -> onevcs::Result<Vec<ChangeRequest>> {
            unreachable!("not driven")
        }
        fn change_checks(&self, _: &ChangeRequest) -> onevcs::Result<onevcs::ChangeChecks> {
            unreachable!("not driven")
        }
        fn check_log(
            &self,
            _: &ChangeRequest,
            _: &onevcs::Check,
        ) -> onevcs::Result<onevcs::ArtifactId> {
            unreachable!("not driven")
        }
        fn merge(
            &self,
            _: &ChangeRequest,
            _: onevcs::MergePolicy,
        ) -> onevcs::Result<onevcs::MergeOutcome> {
            unreachable!("not driven")
        }
    }
    assert!(matches!(
        Earlier.find_merged_changes("feature/landed", "main"),
        Err(onevcs::Error::NotImplemented { operation }) if operation.contains("find_merged_changes")
    ));
}
