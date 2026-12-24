//! A `change-auto` or `change-direct` publication whose wait for the checks elapses
//! with none of them red leaves the change request armed to merge itself, rather than
//! stranded as a draft nothing will ever lift.
//!
//! Real git against a real bare origin, and the compiled binary run as a worker runs
//! it; the one thing substituted is the program answering as `gh`, which holds an armed
//! change and lands it with real git the moment its required checks go green — GitHub's
//! own auto-merge. Every bound is turned down so it is proved rather than waited out.
//! One journey drives the library in process, for the reason `library.rs` gives: the
//! `armed` field of the outcome is the seam's own word, which the command line renders
//! only as a sentence.

// llmlint: ignore-file[e2e_not_mocked] the remote host's own decisioning — its checks,
// whether it allows auto-merge, and its merge — is the one boundary an offline,
// credential-free gate cannot drive. `world.rs` installs a program that answers it as
// `gh` and substitutes nothing else: origins are real bare repositories, checkouts are
// real clones, every push is real git, and when that program merges a change it does so
// with real git against the same bare origin.

use onevcs::{ArmedMerge, FailureKind, Providers, PublishOutcome, PublishRequest};
use predicates::prelude::*;
use serde_json::Value;

use crate::honesty::inhabit;
use crate::host::Hosted;
use crate::library::{hosted, worked};
use crate::world::{Check, World};

const AUTO: &str = "{publication: change-auto, approvals: none}";
const DIRECT: &str = "{publication: change-direct, approvals: none}";

fn running() -> Check {
    Check {
        name: "gate",
        status: "in_progress",
        conclusion: None,
        required: true,
    }
}

fn passed() -> Check {
    Check {
        name: "gate",
        status: "completed",
        conclusion: Some("success"),
        required: true,
    }
}

fn failed() -> Check {
    Check {
        name: "gate",
        status: "completed",
        conclusion: Some("failure"),
        required: true,
    }
}

/// Publish `token` with the wait bounded at a second, as a worker would.
fn publish(hosted: &Hosted, token: &str) -> assert_cmd::assert::Assert {
    hosted
        .world
        .onevcs()
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1")
        .args(["publish", token])
        .assert()
}

/// The kinds a session's stream carries, in order.
fn kinds(world: &World, token: &str) -> Vec<String> {
    world
        .events(token)
        .iter()
        .filter_map(|event| event["kind"].as_str().map(str::to_owned))
        .collect()
}

/// How many times the host has been asked for its check rollup, which is what the
/// substituted host counts a moving rollup in.
fn rollup_readings(world: &World) -> usize {
    world
        .host_calls()
        .iter()
        .filter(|call| call.contains("/check-runs?per_page"))
        .count()
}

/// Whether the host was asked anything matching `prefix`.
fn asked(world: &World, prefix: &str) -> bool {
    world
        .host_calls()
        .iter()
        .any(|call| call.starts_with(prefix))
}

/// Either route counts, so a journey asserting nothing was asked cannot pass because
/// the read moved back to the `gh repo view` field no released `gh` has.
fn asked_auto_merge(world: &World) -> bool {
    world.host_calls().iter().any(|call| auto_merge_read(call)) || asked(world, "repo view")
}

fn auto_merge_read(call: &str) -> bool {
    call.starts_with("api graphql ")
        && call.contains("autoMergeAllowed")
        && call.contains("owner=acme-corp")
        && call.contains("name=hosted")
}

/// The one `merge-armed` a publication recorded.
fn armed_event(world: &World, token: &str) -> Value {
    let armed = world.events_of(token, "merge-armed");
    assert_eq!(armed.len(), 1, "{armed:?}");
    assert_eq!(armed[0]["phase"], "review");
    armed[0]["payload"].clone()
}

#[test]
fn an_elapsed_wait_lifts_the_draft_and_arms_its_merge_and_a_later_publication_sees_it_land() {
    for policy in [AUTO, DIRECT] {
        let hosted = Hosted::new(policy);
        hosted.world.host_checks(&[running()]);
        let token = hosted.change("feature/armed", "feat: the armed thing");

        publish(&hosted, &token)
            .code(1)
            .stderr(predicate::str::contains("checks unsettled"))
            .stderr(predicate::str::contains("Its merge is armed"))
            .stderr(predicate::str::contains("once its required checks pass"));

        let head = hosted
            .branch_on_origin("feature/armed")
            .expect("the branch was pushed");
        let armed = armed_event(&hosted.world, &token);
        assert_eq!(
            armed["url"], "https://github.com/acme-corp/hosted/pull/1",
            "{policy}"
        );
        assert_eq!(armed["head"], head.as_str(), "{policy}");
        // Lifted before it was armed, since a host arms nothing on a draft — and the
        // repository was asked whether it allows auto-merge before either.
        let seen = kinds(&hosted.world, &token);
        let lifted = seen
            .iter()
            .position(|kind| kind == "draft-lifted")
            .unwrap_or_else(|| panic!("{policy}: the draft was lifted: {seen:?}"));
        let armed_at = seen.iter().position(|kind| kind == "merge-armed").unwrap();
        assert!(lifted < armed_at, "{policy}: {seen:?}");
        let calls = hosted.world.host_calls();
        let allowed = calls
            .iter()
            .position(|call| auto_merge_read(call))
            .expect("the repository was asked over GraphQL whether it allows auto-merge");
        let ready = calls
            .iter()
            .position(|call| call.starts_with("pr ready 1"))
            .expect("the draft was lifted");
        let merge = calls
            .iter()
            .position(|call| call.starts_with("pr merge 1") && call.contains("--auto"))
            .expect("the merge was armed");
        assert!(allowed < ready && ready < merge, "{policy}: {calls:?}");
        assert_eq!(
            hosted.origin_log().len(),
            1,
            "{policy}: nothing has landed yet"
        );

        // The checks pass on the host's clock while the next publication watches the
        // same change request — which it adopts rather than opening a second.
        hosted
            .world
            .host_checks_after(rollup_readings(&hosted.world) + 1, &[passed()]);
        hosted
            .world
            .onevcs()
            .args(["publish", &token])
            .assert()
            .success()
            .stdout(predicate::str::contains("merged at"));
        assert_eq!(
            hosted.origin_log()[0],
            "feat: the armed thing (#1)",
            "{policy}: the armed change landed"
        );
        assert_eq!(
            hosted
                .world
                .host_calls()
                .iter()
                .filter(|call| call.starts_with("pr create"))
                .count(),
            1,
            "{policy}: one change request, adopted the second time"
        );
        let opened = hosted.world.events_of(&token, "change-opened");
        assert_eq!(opened.len(), 2, "{policy}");
        assert_eq!(opened[0]["payload"]["url"], opened[1]["payload"]["url"]);
    }
}

/// The recorded real-`gh` read of `repository.autoMergeAllowed` (see that directory's
/// README): its argument vector, one argument a line, and GitHub's answer.
fn recorded_auto_merge_read() -> (String, Value) {
    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/graphql-recordings");
    let args = std::fs::read_to_string(dir.join("printobserver-auto-merge-allowed.args"))
        .expect("the recorded argument vector");
    let answer = std::fs::read_to_string(dir.join("printobserver-auto-merge-allowed.json"))
        .expect("the recorded answer");
    (
        args,
        serde_json::from_str(&answer).expect("the recorded answer is JSON"),
    )
}

/// What the substituted `gh` answers `args`, as a real `gh` call would be answered.
fn ask_the_substituted_gh(world: &World, args: &[&str]) -> std::process::Output {
    std::process::Command::new(world.path("bin/gh"))
        .args(args)
        .env("ONEVCS_FAKE_GH_STATE", world.path("gh-state"))
        .env("HOME", world.path(""))
        .output()
        .expect("the substituted host runs")
}

#[test]
fn the_substituted_gh_answers_the_auto_merge_setting_as_the_real_one_does() {
    // gh 2.96.0 and 2.100.0 refuse `repo view --json autoMergeAllowed` while parsing
    // their arguments; a stand-in that answered it is what let a publication asking
    // there pass every journey while failing every real elapsed wait.
    let hosted = Hosted::new(AUTO);
    let viewed = ask_the_substituted_gh(
        &hosted.world,
        &[
            "repo",
            "view",
            "acme-corp/hosted",
            "--json",
            "autoMergeAllowed",
        ],
    );
    assert!(!viewed.status.success(), "{viewed:?}");
    assert!(
        String::from_utf8_lossy(&viewed.stderr)
            .starts_with("Unknown JSON field: \"autoMergeAllowed\"\nAvailable fields:\n"),
        "{viewed:?}"
    );

    // The GraphQL read, asked exactly as it was recorded against GitHub, is answered in
    // the shape GitHub answered it, whichever way the repository is set.
    let (args, recorded) = recorded_auto_merge_read();
    crate::recorded_shape::conforms(&recorded).expect("the recording is GitHub's shape");
    let args: Vec<&str> = args.lines().collect();
    for allowed in [true, false] {
        if !allowed {
            hosted.world.disallow_auto_merge();
        }
        let answered = ask_the_substituted_gh(&hosted.world, &args);
        assert!(answered.status.success(), "{answered:?}");
        let answer: Value =
            serde_json::from_slice(&answered.stdout).expect("the stand-in answers JSON");
        crate::recorded_shape::conforms(&answer)
            .unwrap_or_else(|why| panic!("allowed={allowed}: {why}: {answer}"));
        assert_eq!(
            answer["data"]["repository"]["autoMergeAllowed"], allowed,
            "{answer}"
        );
    }

    // A repository its variables do not name is not resolved, and never addresses a
    // path outside the world's own state.
    let unnamed: Vec<&str> = args
        .iter()
        .map(|arg| {
            if arg.starts_with("owner=") {
                "owner=.."
            } else {
                arg
            }
        })
        .collect();
    let refused = ask_the_substituted_gh(&hosted.world, &unnamed);
    assert!(!refused.status.success(), "{refused:?}");
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("Could not resolve to a Repository"),
        "{refused:?}"
    );
}

#[test]
fn an_elapsed_wait_reads_auto_merge_over_graphql_since_gh_repo_view_has_no_such_field() {
    let hosted = Hosted::new(AUTO);
    hosted.world.host_checks(&[running()]);
    let token = hosted.change("feature/graphql-armed", "feat: the graphql thing");
    publish(&hosted, &token)
        .code(1)
        .stderr(predicate::str::contains("checks unsettled"))
        .stderr(predicate::str::contains("Its merge is armed"))
        .stderr(predicate::str::contains("autoMergeAllowed").not());
    let head = hosted
        .branch_on_origin("feature/graphql-armed")
        .expect("the branch was pushed");
    assert_eq!(armed_event(&hosted.world, &token)["head"], head.as_str());

    // Asked once, over GraphQL, with the query that was recorded against GitHub.
    let calls = hosted.world.host_calls();
    let read: Vec<&String> = calls.iter().filter(|call| auto_merge_read(call)).collect();
    assert_eq!(read.len(), 1, "{calls:?}");
    let (recorded, _) = recorded_auto_merge_read();
    let expected = recorded
        .replace("owner=nickderobertis", "owner=acme-corp")
        .replace("name=printobserver", "name=hosted")
        .replace('\n', " ");
    assert_eq!(read[0].trim(), expected.trim(), "{calls:?}");
    assert!(!asked(&hosted.world, "repo view"), "{calls:?}");
    assert!(
        calls
            .iter()
            .any(|call| call.starts_with("pr merge 1") && call.contains("--auto")),
        "the merge was armed: {calls:?}"
    );
    assert_eq!(hosted.origin_log().len(), 1, "nothing has landed yet");
}

#[test]
fn an_armed_change_whose_check_goes_red_ends_the_next_publication_as_checks_failed() {
    for policy in [AUTO, DIRECT] {
        let hosted = Hosted::new(policy);
        hosted.world.host_checks(&[running()]);
        let token = hosted.change("feature/armed-red", "feat: the armed thing");
        publish(&hosted, &token)
            .code(1)
            .stderr(predicate::str::contains("Its merge is armed"));

        hosted.world.host_checks(&[failed()]);
        hosted
            .world
            .onevcs()
            .args(["publish", &token])
            .assert()
            .code(1)
            .stderr(predicate::str::contains("required check failed"))
            .stderr(predicate::str::contains(
                "required check \"gate\" concluded failure",
            ));
        assert_eq!(
            hosted.origin_log().len(),
            1,
            "{policy}: a red change never lands"
        );
        assert_eq!(
            hosted.world.events_of(&token, "merge-armed").len(),
            1,
            "{policy}: a red ending arms nothing more"
        );
    }
}

#[test]
fn a_still_unsettled_wait_over_an_armed_change_ends_armed_again() {
    let hosted = Hosted::new(AUTO);
    hosted.world.host_checks(&[running()]);
    let token = hosted.change("feature/armed-again", "feat: the armed thing");
    publish(&hosted, &token).code(1);
    publish(&hosted, &token)
        .code(1)
        .stderr(predicate::str::contains("Its merge is armed"));
    assert_eq!(hosted.world.events_of(&token, "merge-armed").len(), 2);
    assert_eq!(hosted.origin_log().len(), 1);
}

#[test]
fn a_repository_that_does_not_allow_auto_merge_keeps_the_draft_unarmed_and_says_why() {
    // The repository saying no, and a read of the setting that failed — refused by the
    // host, or answered without the field — are told apart: only GraphQL's own answer
    // is the repository disallowing it, and a failed read names that read and what the
    // host said.
    const UNREAD: &str = "Whether the repository allows auto-merge could not be read";
    const DISALLOWED: &str = "The repository does not allow auto-merge";
    const READ: &str = "GitHub's GraphQL read of repository.autoMergeAllowed for acme-corp/hosted";
    for (shape, said, unsaid) in [
        ("disallowed", vec![DISALLOWED], vec![UNREAD, READ]),
        (
            "refused",
            vec![
                UNREAD,
                READ,
                "Resource not accessible by personal access token (repository)",
            ],
            vec![DISALLOWED],
        ),
        (
            "fieldless",
            vec![UNREAD, READ, "without saying whether it allows auto-merge"],
            vec![DISALLOWED],
        ),
    ] {
        let hosted = Hosted::new(AUTO);
        hosted.world.host_checks(&[running()]);
        match shape {
            "disallowed" => hosted.world.disallow_auto_merge(),
            "refused" => hosted.world.refuse_auto_merge_read(),
            _ => hosted.world.answer_auto_merge_without_the_field(),
        }
        let token = hosted.change("feature/unarmed", "feat: the unarmed thing");

        let mut ended = publish(&hosted, &token)
            .code(1)
            .stderr(predicate::str::contains("checks unsettled"))
            .stderr(predicate::str::contains(
                "nothing lifted it or armed its merge",
            ))
            .stderr(predicate::str::contains("Its merge is armed").not());
        for text in &said {
            ended = ended.stderr(predicate::str::contains(*text));
        }
        for text in &unsaid {
            ended = ended.stderr(predicate::str::contains(*text).not());
        }
        assert!(
            hosted
                .world
                .host_calls()
                .iter()
                .any(|call| auto_merge_read(call)),
            "{shape}: the setting was read over GraphQL"
        );
        assert!(
            hosted.world.events_of(&token, "merge-armed").is_empty(),
            "{shape}"
        );
        assert!(
            !asked(&hosted.world, "pr ready") && !asked(&hosted.world, "pr merge"),
            "{shape}: nothing was changed on the host: {:?}",
            hosted.world.host_calls()
        );
        assert!(
            !hosted.world.path("gh-state/ready-1").exists(),
            "{shape}: the draft is still a draft"
        );
    }
}

#[test]
fn a_rate_limited_auto_merge_read_is_reported_as_the_host_not_answering() {
    // The read follows an elapsed watch, so its bound leaves no room to wait out the
    // reset; what must survive is the refusal's own spelling — a host that did not
    // answer, which `patience.rs` recognises only while it begins the reason unprefixed —
    // and never the repository disallowing auto-merge.
    let hosted = Hosted::new(AUTO);
    hosted.world.host_checks(&[running()]);
    hosted
        .world
        .host_does_not_answer("autoMergeAllowed", "rate-limited-for:3600");
    let token = hosted.change("feature/limited", "feat: the limited thing");

    publish(&hosted, &token)
        .code(1)
        .stderr(predicate::str::contains(
            "could not be read (invalid input: the host did not answer: GitHub's GraphQL API \
             (gh api graphql) is refused for its rate limit",
        ))
        .stderr(predicate::str::contains("does not allow auto-merge").not())
        .stderr(predicate::str::contains("Its merge is armed").not());
    assert!(hosted.world.events_of(&token, "merge-armed").is_empty());
    assert!(!asked(&hosted.world, "pr ready") && !asked(&hosted.world, "pr merge"));
}

#[test]
fn an_elapsed_wait_over_a_skipped_required_check_lifts_and_arms_nothing() {
    // The host's auto-merge reads a skipped required check as satisfied, and a
    // repository whose workflow does not run again on the lift would merge with it never
    // run — so a wait that elapses over one, on a draft or on a ready change, under
    // either policy that merges, is left exactly as it was and names every skipped check.
    for policy in [
        AUTO,
        DIRECT,
        "{publication: change-direct, approvals: none, drafts: {disabled: true}}",
    ] {
        let hosted = Hosted::new(policy);
        let skipped = |name| Check {
            name,
            status: "completed",
            conclusion: Some("skipped"),
            required: true,
        };
        hosted
            .world
            .host_checks(&[running(), skipped("lint"), skipped("docs")]);
        let token = hosted.change("feature/skipped", "feat: the skipped thing");

        hosted
            .world
            .onevcs()
            .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1")
            .env("ONEVCS_DRAFT_CHECKS_GRACE_SECONDS", "600")
            .args(["publish", &token])
            .assert()
            .code(1)
            .stderr(predicate::str::contains("checks unsettled"))
            .stderr(predicate::str::contains("\"lint\""))
            .stderr(predicate::str::contains("\"docs\""))
            .stderr(predicate::str::contains(
                "concluded skipped, which the host's auto-merge would read as passed",
            ))
            .stderr(predicate::str::contains(
                "lifted nothing and armed no merge",
            ))
            .stderr(predicate::str::contains("Its merge is armed").not());
        assert!(
            hosted.world.events_of(&token, "merge-armed").is_empty(),
            "{policy}"
        );
        assert!(
            !asked(&hosted.world, "pr ready") && !asked(&hosted.world, "pr merge"),
            "{policy}: nothing was lifted or armed: {:?}",
            hosted.world.host_calls()
        );
    }
}

#[test]
fn an_elapsed_wait_arms_over_a_skip_the_host_counts_and_not_over_one_a_lift_runs_again() {
    // `gate` is still running when the wait elapses. A skipped `lint` whose workflow no
    // lift runs again is satisfied, so the change is left to its merge; one whose workflow
    // runs on `ready_for_review` could merge before that run, so it is not. The bound is
    // spent by the first reading, which a watch always finishes before it ends.
    for (types, armed) in [("[opened]", true), ("[opened, ready_for_review]", false)] {
        let hosted = Hosted::new(AUTO);
        let lint = Check {
            name: "lint",
            status: "completed",
            conclusion: Some("skipped"),
            required: true,
        };
        hosted.world.host_checks(&[running(), lint]);
        hosted.world.host_workflow_file(
            "ci",
            &format!("name: ci\non: {{pull_request: {{types: {types}}}}}\njobs: {{}}\n"),
        );
        let token = hosted.change("feature/elapsed-skip", "feat: the elapsed skip");

        let ended = hosted
            .world
            .onevcs()
            .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "0.05")
            .args(["publish", &token])
            .assert()
            .code(1);

        let said = String::from_utf8_lossy(&ended.get_output().stderr).into_owned();
        assert_eq!(
            said.contains("Its merge is armed"),
            armed,
            "{types}: {said}"
        );
        assert_eq!(
            said.contains("Required check \"lint\" concluded skipped")
                && said.contains("its workflow runs on `ready_for_review`"),
            !armed,
            "{types}: {said}"
        );
        assert_eq!(
            hosted.world.events_of(&token, "merge-armed").len(),
            usize::from(armed),
            "{types}"
        );
        assert_eq!(asked(&hosted.world, "pr merge"), armed, "{types}");
    }
}

#[test]
fn a_held_draft_and_a_draft_kept_for_review_are_never_lifted_and_change_open_is_unchanged() {
    // A draft held by its session is never watched, so no wait can elapse over it.
    let hosted = Hosted::new(AUTO);
    hosted.world.host_checks(&[running()]);
    let token = hosted.change("feature/held", "feat: the held thing");
    hosted
        .world
        .onevcs()
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1")
        .args(["publish", &token, "--draft"])
        .assert()
        .success()
        .stdout(predicate::str::contains("open as a draft"));
    assert!(!asked(&hosted.world, "pr ready"));
    assert!(!asked_auto_merge(&hosted.world));
    assert!(hosted.world.events_of(&token, "merge-armed").is_empty());

    // `change-open`, whether its green draft would be kept for review or lifted, asks
    // for no merge: an elapsed wait ends as it always did, and nothing is armed.
    for policy in [
        "{publication: change-open, approvals: required}",
        "{publication: change-open, approvals: none}",
    ] {
        let hosted = Hosted::new(policy);
        hosted.world.host_checks(&[running()]);
        let token = hosted.change("feature/open", "feat: the open thing");
        publish(&hosted, &token)
            .code(1)
            .stderr(predicate::str::contains("checks unsettled"))
            .stderr(predicate::str::contains("armed").not());
        assert!(
            !asked(&hosted.world, "pr ready")
                && !asked(&hosted.world, "pr merge")
                && !asked_auto_merge(&hosted.world),
            "{policy}: {:?}",
            hosted.world.host_calls()
        );
        assert!(hosted.world.events_of(&token, "merge-armed").is_empty());
    }
}

#[test]
fn the_identitys_wait_seconds_bounds_the_watch_when_no_process_bound_is_set() {
    let hosted =
        Hosted::new("{publication: change-auto, approvals: none, checks: {wait_seconds: 1}}");
    hosted.world.host_checks(&[running()]);
    let token = hosted.change("feature/bounded", "feat: the bounded thing");

    let started = std::time::Instant::now();
    hosted
        .world
        .onevcs()
        .env_remove("ONEVCS_CHECKS_TIMEOUT_SECONDS")
        .args(["publish", &token])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("within 1s"))
        .stderr(predicate::str::contains("Its merge is armed"));
    assert!(
        started.elapsed() < std::time::Duration::from_secs(15),
        "the rules file's one second bounded the watch, not the shipped hour"
    );

    // …and the process-wide bound still outranks it.
    let token = hosted.change("feature/bounded-env", "feat: the env-bounded thing");
    hosted
        .world
        .onevcs()
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "2")
        .args(["publish", &token])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("within 2s"));
}

#[test]
fn the_library_answers_an_armed_ending_with_the_change_and_its_head() {
    let world = World::new();
    inhabit(&world);
    std::env::set_var("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1");
    let (origin, _identity) = hosted(&world, AUTO);
    world.install_fake_host(&origin);
    world.host_checks(&[running()]);
    let session = worked(&world, "feature/library-armed");

    let published = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("the publication runs");
    let PublishOutcome::Failed {
        kind,
        reason,
        retained,
        armed,
    } = &published.outcome
    else {
        panic!("an elapsed wait is a failure: {published:?}");
    };
    assert_eq!(*kind, FailureKind::ChecksUnsettled);
    assert!(reason.contains("Its merge is armed"), "{reason}");
    assert!(retained.is_some(), "the branch is handed back as before");
    let head = world.git(&origin, &["rev-parse", "feature/library-armed"]);
    assert_eq!(
        armed.as_ref(),
        Some(&ArmedMerge {
            change: onevcs::Url::parse("https://github.com/acme-corp/hosted/pull/1")
                .expect("a URL"),
            head,
        })
    );
    // The field is in the outcome's serialized form, and absent from every other one.
    let serialized = serde_json::to_value(&published.outcome).expect("it serializes");
    assert_eq!(
        serialized["failed"]["armed"]["change"],
        "https://github.com/acme-corp/hosted/pull/1"
    );
    let unarmed = serde_json::to_value(PublishOutcome::Failed {
        kind: FailureKind::ChecksUnsettled,
        reason: "the host had not settled".to_owned(),
        retained: None,
        armed: None,
    })
    .expect("it serializes");
    assert!(unarmed["failed"].get("armed").is_none(), "{unarmed}");
}

#[test]
fn publish_branch_and_recover_end_an_elapsed_wait_armed_as_a_session_publication_does() {
    for verb in ["publish-branch", "recover"] {
        let hosted = Hosted::new(AUTO);
        hosted.world.install_pre_push(&hosted.checkout, "exit 0");
        hosted.world.host_checks(&[running()]);
        let world = &hosted.world;
        world.git(
            &hosted.checkout,
            &["checkout", "-q", "-b", "feature/keyed", "main"],
        );
        world.commit_file(
            &hosted.checkout,
            "one.txt",
            "one\n",
            "feat: the keyed thing",
        );
        if verb == "recover" {
            world.git(
                &hosted.checkout,
                &[
                    "commit",
                    "-q",
                    "--allow-empty",
                    "-m",
                    &format!(
                        "chore: preserve work on feature/keyed\n\n{}",
                        crate::support::documented_trailer(
                            "Status",
                            &crate::support::documented_default_prefix()
                        ),
                    ),
                ],
            );
        }
        world.git(&hosted.checkout, &["checkout", "-q", "main"]);

        world
            .onevcs()
            .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1")
            .args([
                verb,
                "feature/keyed",
                "--repo",
                &hosted.checkout.to_string_lossy(),
            ])
            .assert()
            .code(1)
            .stderr(predicate::str::contains("Its merge is armed"));
        let head = hosted
            .branch_on_origin("feature/keyed")
            .expect("the branch was pushed");
        let armed = armed_event(world, &format!("{verb}-feature-keyed"));
        assert_eq!(armed["head"], head.as_str(), "{verb}");
        assert!(asked(world, "pr ready 1"), "{verb}: lifted");
        assert_eq!(hosted.origin_log().len(), 1, "{verb}: nothing landed yet");
        assert!(
            world
                .git(&hosted.checkout, &["branch", "--list", "feature/keyed"])
                .contains("feature/keyed"),
            "{verb}: the branch is kept where it was found"
        );
    }
}

#[test]
fn a_ready_change_auto_merge_armed_by_its_watch_ends_marked_armed_when_the_wait_elapses() {
    // With the draft lifecycle off the change opens ready, its checks settle green and
    // `change-auto` arms the host's merge under the merge turn — which the host holds,
    // its mergeability not yet computed. The check then runs again on the same head, so
    // the turn is released and the checks settle again outside it; when that wait
    // elapses, the merge the watch armed is the armed one — it is not asked for again,
    // nothing is lifted, and the ending says so.
    let hosted =
        Hosted::new("{publication: change-auto, approvals: none, drafts: {disabled: true}}");
    hosted.world.host_checks(&[passed()]);
    hosted.world.host_mergeability("UNKNOWN", "UNKNOWN");
    // Green at the settlement and at the re-verification under the turn; running from
    // the reading the armed merge's wait makes.
    hosted.world.host_checks_after(2, &[running()]);
    let token = hosted.change("feature/ready-armed", "feat: the ready thing");

    publish(&hosted, &token)
        .code(1)
        .stderr(predicate::str::contains("checks unsettled"))
        .stderr(predicate::str::contains("Its merge is armed"));
    let head = hosted
        .branch_on_origin("feature/ready-armed")
        .expect("the branch was pushed");
    assert_eq!(armed_event(&hosted.world, &token)["head"], head.as_str());
    let calls = hosted.world.host_calls();
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.starts_with("pr merge 1") && call.contains("--auto"))
            .count(),
        1,
        "armed once, by the watch: {calls:?}"
    );
    assert!(
        !asked(&hosted.world, "pr ready"),
        "nothing to lift: {calls:?}"
    );
    assert!(
        !asked_auto_merge(&hosted.world),
        "an armed merge is not asked about again: {calls:?}"
    );
    assert_eq!(hosted.origin_log().len(), 1, "nothing landed yet");
}

#[test]
fn a_merge_armed_by_the_watch_ends_unmarked_when_a_required_check_was_skipped() {
    // The ready `change-auto` watch armed the host's merge once its checks let it
    // through, before anything elapsed; the check then ran again, and a required check
    // skipped when that wait elapses means the ending claims no armed merge of its own,
    // asks the host for nothing further, and says that the merge its watch armed stands.
    let hosted =
        Hosted::new("{publication: change-auto, approvals: none, drafts: {disabled: true}}");
    let skipped = || Check {
        name: "lint",
        status: "completed",
        conclusion: Some("skipped"),
        required: true,
    };
    hosted.world.host_checks(&[passed(), skipped()]);
    hosted.world.host_mergeability("UNKNOWN", "UNKNOWN");
    hosted.world.host_checks_after(2, &[running(), skipped()]);
    let token = hosted.change("feature/armed-skipped", "feat: the armed skipped thing");

    publish(&hosted, &token)
        .code(1)
        .stderr(predicate::str::contains("\"lint\""))
        .stderr(predicate::str::contains(
            "left with the merge its watch had already armed",
        ))
        .stderr(predicate::str::contains("Its merge is armed").not());
    assert!(hosted.world.events_of(&token, "merge-armed").is_empty());
    let calls = hosted.world.host_calls();
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.starts_with("pr merge 1"))
            .count(),
        1,
        "only the watch's own arming: {calls:?}"
    );
    assert!(!asked_auto_merge(&hosted.world) && !asked(&hosted.world, "pr ready"));
}

#[test]
fn a_merge_armed_by_the_watch_over_a_satisfied_skip_ends_marked_armed_when_the_wait_elapses() {
    // Every required check stays satisfied, a skip no lift runs again among them, and the
    // host holds the merge its watch armed until the bound: the skip takes nothing from an
    // ending that says that merge is armed, which is asked for once and lands nothing yet.
    let hosted =
        Hosted::new("{publication: change-auto, approvals: none, drafts: {disabled: true}}");
    let skipped = Check {
        name: "lint",
        status: "completed",
        conclusion: Some("skipped"),
        required: true,
    };
    hosted.world.host_checks(&[passed(), skipped]);
    hosted
        .world
        .host_workflow_file("ci", "name: ci\non: [push, pull_request]\njobs: {}\n");
    hosted.world.host_mergeability("UNKNOWN", "UNKNOWN");
    let token = hosted.change("feature/armed-satisfied", "feat: the armed satisfied thing");

    // Spent before the merge is armed, so the first reading after it ends the wait.
    hosted
        .world
        .onevcs()
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "0.05")
        .args(["publish", &token])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("the host had not merged"))
        .stderr(predicate::str::contains("Its merge is armed"))
        .stderr(predicate::str::contains("concluded skipped").not());
    let settled = hosted.world.events_of(&token, "checks-settled");
    assert_eq!(settled[0]["payload"]["verdict"], "passed-with-skipped");
    let head = hosted
        .branch_on_origin("feature/armed-satisfied")
        .expect("the branch was pushed");
    assert_eq!(armed_event(&hosted.world, &token)["head"], head.as_str());
    let calls = hosted.world.host_calls();
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.starts_with("pr merge 1"))
            .count(),
        1,
        "only the watch's own arming: {calls:?}"
    );
    assert_eq!(hosted.origin_log().len(), 1, "nothing landed yet");
}
