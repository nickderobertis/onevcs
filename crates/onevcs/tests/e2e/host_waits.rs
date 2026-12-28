//! A publication whose push landed waits out a host that did not answer it, inside its
//! watch's bound (onevcs#229).
//!
//! Every journey here drives the real binary against the substituted `gh`, which
//! refuses or fails the calls each one names the way GitHub does — a `403` carrying
//! `x-ratelimit-remaining: 0` and the reset, a `502`, or no HTTP response at all — and
//! records the moment of every call it was asked, so what is held is not only the
//! outcome but that nothing was sent to the host before the moment it named.

// llmlint: ignore-file[expensive_tests_stay_behind_their_own_edge] what these journeys
// exercise is the publication's own merge path — `publish.rs`, `patience.rs`, `host.rs`,
// `gh.rs` and the `gh` double — which is exactly what the e2e tier's inputs are keyed
// on, so an edge of their own would rerun on the same changes; their waits are the
// two-second resets the behaviour is about, not a cost an unrelated change pays.
// llmlint: ignore-file[e2e_not_mocked] GitHub is the boundary these journeys are about,
// and the states they need — an allowance spent until a named reset, a 502, no response
// at all, an answer lost after the host acted — are ones a real host cannot be put in on
// demand from an offline, credential-free gate. What stands in for it is the crate's one
// `gh` double, reached through the `ONEVCS_GH` seam the contract names for exactly this,
// answering with GitHub's documented status lines and rate-limit headers; the binary,
// git, its hooks, the origin and every parse and decision in between are real.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use predicates::prelude::*;

use crate::host::{Hosted, AUTOMATED};
use crate::publish_branch::stderr_of;
use crate::world::{token_of, worktree_of, Check, World};

/// The one required check every journey here passes.
fn green() -> Check {
    Check {
        name: "gate",
        status: "completed",
        conclusion: Some("success"),
        required: true,
    }
}

/// A `change-auto` host whose one required check is green: a publication that reads
/// it lands, which is what makes "the outcome the host's later answers decide" a merge.
fn hosted() -> Hosted {
    let hosted = Hosted::new(AUTOMATED);
    hosted.world.host_checks(&[green()]);
    hosted
}

/// The `host-wait` events on `stream`, by payload.
fn waits(hosted: &Hosted, stream: &str) -> Vec<serde_json::Value> {
    hosted
        .world
        .events_of(stream, "host-wait")
        .into_iter()
        .map(|event| event["payload"].clone())
        .collect()
}

/// Seconds since the epoch of an RFC 3339 stamp this crate writes.
fn epoch(stamp: &str) -> f64 {
    let at = time::OffsetDateTime::parse(stamp, &time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|e| panic!("{stamp:?} is a moment: {e}"));
    at.unix_timestamp_nanos() as f64 / 1e9
}

/// The moments of every call to the host whose arguments contain `text`.
fn calls_to(hosted: &Hosted, text: &str) -> Vec<f64> {
    hosted
        .world
        .host_call_times()
        .into_iter()
        .filter(|(_, call)| call.contains(text))
        .map(|(at, _)| at)
        .collect()
}

/// What the substituted host says to one call: its exit status, stdout and stderr.
type Said = (Option<i32>, String, String);

fn asked_of_the_host(world: &World, path: &str) -> Said {
    let output = std::process::Command::new(world.path("bin/gh"))
        .args(["api", path])
        .env("ONEVCS_FAKE_GH_STATE", world.path("gh-state"))
        .output()
        .expect("the substituted host runs");
    let text = |bytes| String::from_utf8(bytes).expect("text");
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

#[test]
fn a_call_made_while_the_host_changes_state_is_answered_in_one_of_the_two_states() {
    // Every kind of flip the host reads the contents of: a rule that comes and goes, one
    // whose reset the host works out itself, a file rewritten longer and shorter, and a
    // phase that comes and goes as a directory.
    type Flip = fn(&World);
    let flips: [(&str, &str, Flip, Flip); 5] = [
        (
            "a rate limit until a stated moment",
            "repos/acme-corp/hosted/actions/runs/1",
            |world| world.host_does_not_answer("/actions/runs/1 ", "rate-limited:4102444800"),
            World::host_answers_again,
        ),
        (
            "a rate limit counted from its first refusal",
            "repos/acme-corp/hosted/actions/runs/1",
            |world| world.host_does_not_answer("/actions/runs/1 ", "rate-limited-for:3600"),
            World::host_answers_again,
        ),
        (
            "classic protection",
            "repos/acme-corp/hosted/branches/main/protection/required_status_checks",
            |world| world.host_classic_protection(&["build", "lint", "test"]),
            |world| world.host_classic_protection(&["gate"]),
        ),
        (
            "the checks",
            "repos/acme-corp/hosted/rules/branches/main",
            |world| {
                world.host_checks(&[
                    green(),
                    Check {
                        name: "lint",
                        ..green()
                    },
                ])
            },
            |world| world.host_checks(&[green()]),
        ),
        (
            "a phase",
            "repos/acme-corp/hosted/commits/0a1b2c3d/check-runs?per_page=100",
            |world| {
                world.host_phase(
                    0,
                    &[Check {
                        name: "phased",
                        ..green()
                    }],
                    None,
                    None,
                )
            },
            World::host_forgets_phases,
        ),
    ];
    for (what, path, there, back) in flips {
        let world = World::new();
        world.install_fake_host(&world.path("origin.git"));
        world.host_checks(&[green()]);
        there(&world);
        let on = asked_of_the_host(&world, path);
        back(&world);
        let off = asked_of_the_host(&world, path);
        assert_ne!(on, off, "{what}: the two states read differently");

        let heard = Mutex::new(Vec::new());
        let enough = || {
            let heard = heard.lock().expect("the answers");
            heard.len() >= 60 && heard.contains(&on) && heard.contains(&off)
        };
        let began = Instant::now();
        let over = || enough() || began.elapsed() > Duration::from_secs(60);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    while !over() {
                        let said = asked_of_the_host(&world, path);
                        heard.lock().expect("the answers").push(said);
                    }
                });
            }
            while !over() {
                there(&world);
                std::thread::sleep(Duration::from_millis(3));
                back(&world);
                std::thread::sleep(Duration::from_millis(3));
            }
        });

        assert!(enough(), "{what}: too few answers, or one state never seen");
        for said in heard.into_inner().expect("the answers") {
            assert!(
                said == on || said == off,
                "{what}: {said:?} is neither {on:?} nor {off:?}"
            );
        }
    }
}

#[test]
fn a_host_that_fails_a_number_of_calls_fails_that_many_of_the_calls_made_at_once() {
    let world = World::new();
    world.install_fake_host(&world.path("origin.git"));
    world.host_does_not_answer("/actions/runs/1 ", "server-error:7");

    let failed = std::thread::scope(|scope| {
        let askers: Vec<_> = (0..20)
            .map(|_| {
                scope.spawn(|| asked_of_the_host(&world, "repos/acme-corp/hosted/actions/runs/1"))
            })
            .collect();
        let said = askers.into_iter().map(|asker| asker.join().expect("asked"));
        said.filter(|(code, _, stderr)| {
            assert_eq!(*code == Some(0), stderr.is_empty(), "{code:?}: {stderr}");
            stderr.contains("HTTP 502")
        })
        .count()
    });

    assert_eq!(failed, 7);
}

#[test]
fn a_host_that_fails_a_number_of_calls_never_miscounts_them_over_many_rounds() {
    // One round can come out right by luck where two calls can both spend one refusal.
    let world = World::new();
    world.install_fake_host(&world.path("origin.git"));
    let path = "repos/acme-corp/hosted/actions/runs/1";
    let answered = asked_of_the_host(&world, path);
    assert_eq!(answered.0, Some(0), "{answered:?}");

    let refused_each_round: Vec<usize> = (0..25)
        .map(|_| {
            world.host_does_not_answer("/actions/runs/1 ", "server-error:7");
            let said: Vec<Said> = std::thread::scope(|scope| {
                let askers: Vec<_> = (0..20)
                    .map(|_| scope.spawn(|| asked_of_the_host(&world, path)))
                    .collect();
                askers
                    .into_iter()
                    .map(|asker| asker.join().expect("asked"))
                    .collect()
            });
            world.host_answers_again();
            let (refused, others): (Vec<_>, Vec<_>) = said
                .into_iter()
                .partition(|(_, _, stderr)| stderr.contains("HTTP 502"));
            for other in others {
                assert_eq!(other, answered, "a call not refused is answered");
            }
            refused.len()
        })
        .collect();

    assert_eq!(refused_each_round, [7; 25]);
}

#[test]
fn a_rate_limit_on_any_call_after_the_push_is_waited_out_until_the_reset_it_named() {
    // One case per host call a publication makes after its push. Each is refused for
    // the rate limit the first time it is made, with a reset two seconds later, and
    // answered normally from then on — so each publication lands, as the host's later
    // answers decide, rather than settling `pushed-unverified` on the first refusal.
    for (call, text) in [
        // Who the credential is.
        ("the user lookup", "api user --include"),
        // The change request for the branch, found by its head and base.
        ("the change-request lookup", "/pulls?head="),
        // The change request by its number: the head of the one just opened.
        ("the change-request view by number", "/pulls/1 --include"),
        // The check runs on its head.
        ("the check-run read", "/check-runs?per_page"),
        // Arming the host's own merge, which only GraphQL offers.
        ("arming auto-merge", "--squash --auto"),
    ] {
        let hosted = hosted();
        hosted
            .world
            .host_does_not_answer(text, "rate-limited-for:2");
        let branch = format!("feature/{}", call.replace(' ', "-"));
        let token = hosted.change(&branch, "feat: land through a spent allowance");

        let assert = hosted
            .world
            .onevcs()
            .args(["publish", &token])
            .assert()
            .success()
            .stdout(predicate::str::contains("merged at"));
        let said = stderr_of(&assert);
        assert!(
            !said.contains("pushed, merge path unverified"),
            "{call}: a rate limit that clears inside the bound is a wait:\n{said}"
        );

        // The wait is on the stream, naming what it waits on and until when.
        let waited = waits(&hosted, &token);
        assert_eq!(waited.len(), 1, "{call}: one wait: {waited:?}");
        let wait = &waited[0];
        assert_eq!(wait["rate_limited"], true, "{call}: {wait}");
        assert_eq!(wait["attempt"], 1, "{call}: {wait}");
        let reason = wait["reason"].as_str().expect("a reason");
        assert!(
            reason.contains("rate limit") && reason.contains("resets at"),
            "{call}: the wait names the limit and its reset: {wait}"
        );
        assert!(
            wait["call"]
                .as_str()
                .is_some_and(|named| !named.contains("acme-corp")),
            "{call}: the call is named without the repository: {wait}"
        );

        // Nothing was asked again before the reset the host named: the refused call is
        // the only one before it, and the next comes after it.
        let reset = std::fs::read_to_string(hosted.world.path("gh-state/unanswered.1.reset"))
            .expect("the host recorded the reset it named")
            .trim()
            .parse::<f64>()
            .expect("an epoch");
        let asked = calls_to(&hosted, text);
        assert!(
            asked.len() >= 2,
            "{call}: asked, refused, and asked again: {asked:?}"
        );
        assert_eq!(
            asked.iter().filter(|&&at| at < reset).count(),
            1,
            "{call}: nothing repeated the refused call before its reset at {reset}: {asked:?}"
        );
        assert!(
            epoch(wait["until"].as_str().expect("until")) >= reset,
            "{call}: the wait ran until the reset: {wait}"
        );

        // And the work was pushed once.
        assert_eq!(hosted.world.events_of(&token, "push").len(), 1, "{call}");
        assert_eq!(hosted.origin_log().len(), 2, "{call}: and it landed");
    }
}

#[test]
fn a_read_the_host_fails_once_or_never_receives_is_asked_again_and_answered() {
    for (how, said) in [
        ("server-error:1", "HTTP 502"),
        ("unreachable:1", "no HTTP response"),
    ] {
        let hosted = hosted();
        hosted
            .world
            .host_does_not_answer("/check-runs?per_page", how);
        let token = hosted.change("feature/transient", "feat: land through a host hiccup");

        hosted
            .world
            .onevcs()
            .args(["publish", &token])
            .assert()
            .success()
            .stdout(predicate::str::contains("merged at"));

        let waited = waits(&hosted, &token);
        assert_eq!(waited.len(), 1, "{how}: one wait: {waited:?}");
        assert_eq!(waited[0]["rate_limited"], false, "{how}");
        assert!(
            waited[0]["reason"]
                .as_str()
                .is_some_and(|reason| reason.contains(said)),
            "{how}: {waited:?}"
        );
        assert_eq!(hosted.origin_log().len(), 2, "{how}: and it landed");
    }
}

#[test]
fn a_trigger_read_the_host_did_not_answer_is_asked_again_and_never_kept_as_a_refusal() {
    // Whether a lift runs a skipped required check's workflow again takes its run's record
    // and that workflow's file. Neither outage is an answer, so the one request is asked
    // again and the skip settles on what the host then says.
    let (run, file) = ("/actions/runs/1 ", "/contents/.github/workflows/ci.yml");
    std::thread::scope(|scope| {
        for (unanswered, how, answered) in
            [(run, "server-error:1", file), (file, "unreachable:1", run)]
        {
            scope.spawn(move || {
                let hosted = Hosted::new(AUTOMATED);
                hosted.world.host_checks(&[Check {
                    conclusion: Some("skipped"),
                    ..green()
                }]);
                hosted
                    .world
                    .host_workflow_file("ci", "name: ci\non: [push, pull_request]\njobs: {}\n");
                hosted.world.host_does_not_answer(unanswered, how);
                let token = hosted.change("feature/outage", "ci: tune through an outage");

                hosted
                    .world
                    .onevcs()
                    .args(["publish", &token])
                    .assert()
                    .success()
                    .stdout(predicate::str::contains("merged at"));

                let settled = hosted.world.events_of(&token, "checks-settled");
                assert_eq!(settled.len(), 1, "{how}: {settled:?}");
                assert_eq!(
                    settled[0]["payload"]["verdict"], "passed-with-skipped",
                    "{how}"
                );
                assert_eq!(waits(&hosted, &token).len(), 1, "{how}");
                let calls = hosted.world.host_calls();
                let asked = |path: &str| {
                    let of = |call: &&String| format!("{call} ").contains(path);
                    calls.iter().filter(of).count()
                };
                assert_eq!(asked(unanswered), 2, "{how}: {calls:?}");
                assert_eq!(asked(answered), 1, "{how}: kept: {calls:?}");
            });
        }
    });
}

#[test]
fn a_check_log_the_host_failed_to_send_is_asked_for_again() {
    // The log of a settled check is read after the push too, and a host that failed
    // to send it is asked again rather than leaving the check recorded without its log.
    let hosted = hosted();
    hosted
        .world
        .host_does_not_answer("/actions/jobs/", "server-error:1");
    let token = hosted.change("feature/logged", "feat: land with its log");
    let assert = hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains("merged at"));
    let said = stderr_of(&assert);
    assert!(!said.contains("recorded without its log"), "{said}");
    let checks = hosted.world.events_of(&token, "change-check");
    let settled = checks
        .iter()
        .find(|check| check["payload"]["conclusion"] == "success")
        .expect("the check settled");
    assert!(
        settled["artifacts"]
            .as_array()
            .is_some_and(|artifacts| !artifacts.is_empty()),
        "with its log: {settled}"
    );
    assert_eq!(waits(&hosted, &token).len(), 1);
    assert_eq!(calls_to(&hosted, "/actions/jobs/").len(), 2);
}

#[test]
fn a_read_the_host_fails_every_time_is_asked_less_and_less_often_and_never_past_the_bound() {
    let hosted = hosted();
    hosted
        .world
        .host_does_not_answer("/pulls?head=", "server-error:always");
    let token = hosted.change("feature/down", "feat: land through an outage");

    let started = std::time::Instant::now();
    let assert = hosted
        .world
        .onevcs()
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "10")
        .args(["publish", &token])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("pushed, merge path unverified"))
        .stderr(predicate::str::contains("HTTP 502"));
    let took = started.elapsed();
    let said = stderr_of(&assert);
    assert!(
        said.contains("through the whole of the watch's bound"),
        "the reason says it waited as long as the bound allowed:\n{said}"
    );

    // 1s, 2s and 4s, and then 8s would end past the 10s bound counted from the push:
    // four attempts, each gap double the last.
    let asked = calls_to(&hosted, "/pulls?head=");
    assert_eq!(asked.len(), 4, "a finite number of attempts: {asked:?}");
    let gaps: Vec<f64> = asked.windows(2).map(|pair| pair[1] - pair[0]).collect();
    assert!(
        gaps.windows(2).all(|pair| pair[1] >= pair[0]),
        "gaps that never shrink: {gaps:?}"
    );
    assert!(
        gaps.iter()
            .zip([1.0, 2.0, 4.0])
            .all(|(gap, wanted)| *gap >= wanted),
        "doubling from a second: {gaps:?}"
    );
    assert!(
        asked[asked.len() - 1] - asked[0] < 10.0,
        "no attempt after the bound: {asked:?}"
    );
    assert!(took < std::time::Duration::from_secs(30), "{took:?}");
    let waited = waits(&hosted, &token);
    assert_eq!(waited.len(), 3, "each wait recorded: {waited:?}");
    // Every wait names the one bound past which nothing is asked: ten seconds from the
    // push, which came before the first attempt and after the publication began.
    let bound = waited[0]["bound"].as_str().expect("a bound").to_owned();
    assert!(
        waited.iter().all(|wait| wait["bound"] == bound),
        "{waited:?}"
    );
    let bound = epoch(&bound);
    assert!(
        bound > asked[asked.len() - 1] && bound - asked[0] <= 10.5,
        "the bound is the watch's, from the push: {bound} against {asked:?}"
    );
    assert!(
        waited
            .iter()
            .all(|wait| epoch(wait["until"].as_str().expect("until")) < bound),
        "and no wait runs past it: {waited:?}"
    );
    assert_eq!(hosted.world.events_of(&token, "push").len(), 1);
    assert_eq!(hosted.origin_log().len(), 1, "and nothing landed");
}

#[test]
fn a_write_whose_answer_never_arrived_is_not_made_twice() {
    // A write the host failed may have landed anyway. Opening the change request asks
    // the host's listing before it opens one again, and lifting the draft and merging
    // ask the host where the change stands — so a write the host performed is never
    // performed twice, and one it did not perform is sent again.
    for (text, how, sent) in [
        // Opened, and the answer lost: the listing finds it, and nothing opens another.
        ("pr create", "lost:1", 1),
        // Failed before the host opened anything: opened again.
        ("pr create", "server-error:1", 2),
        // Lifted, and the answer lost: the host says it is not a draft any more.
        ("pr ready", "lost:1", 1),
        // Failed before the lift: lifted again.
        ("pr ready", "server-error:1", 2),
        // Merged, and the answer lost: the host says it merged.
        ("--squash --auto", "lost:1", 1),
    ] {
        let hosted = hosted();
        hosted.world.host_does_not_answer(text, how);
        let token = hosted.change("feature/lost", "feat: land through a lost answer");

        hosted
            .world
            .onevcs()
            .args(["publish", &token])
            .assert()
            .success()
            .stdout(predicate::str::contains("merged at"));

        let asked = hosted
            .world
            .host_calls()
            .iter()
            .filter(|call| call.contains(text))
            .count();
        assert_eq!(asked, sent, "{text} {how}: {:?}", hosted.world.host_calls());
        assert!(
            !hosted.world.path("gh-state/pr-2.env").exists(),
            "{text} {how}: one change request for one branch"
        );
        let waited = waits(&hosted, &token);
        assert_eq!(waited.len(), 1, "{text} {how}: {waited:?}");
        assert_eq!(waited[0]["rate_limited"], false, "{text} {how}");
        assert_eq!(hosted.origin_log().len(), 2, "{text} {how}: and it landed");
    }
}

#[test]
fn a_refusal_naming_when_to_ask_again_is_waited_on_until_then_and_one_naming_nothing_backs_off() {
    // GitHub names the moment twice over — a reset a second away and a `Retry-After`
    // of four seconds — and the request is taken again only at the later of them.
    let hosted = hosted();
    hosted
        .world
        .host_does_not_answer("/pulls?head=", "retry-after:1");
    let token = hosted.change("feature/retry-after", "feat: land after the retry");
    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success();
    let asked = calls_to(&hosted, "/pulls?head=");
    assert!(
        asked[1] - asked[0] >= 4.0,
        "asked again no sooner than Retry-After: {asked:?}"
    );
    let waited = waits(&hosted, &token);
    assert_eq!(waited.len(), 1, "{waited:?}");
    assert_eq!(waited[0]["rate_limited"], true);
    assert!(
        waited[0]["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("retry after 4s")),
        "{waited:?}"
    );

    // The secondary limiter names no reset, and the allowance GitHub reports is not
    // what refused the call, so a reset read from it would be the wrong one to wait for:
    // the call is asked again after the shortest backoff, as an answer that named
    // nothing is.
    let hosted = self::hosted();
    hosted
        .world
        .host_does_not_answer("--squash --auto", "secondary-limited:1");
    let token = hosted.change("feature/secondary", "feat: land past the secondary limiter");
    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains("merged at"));
    let waited = waits(&hosted, &token);
    assert_eq!(waited.len(), 1, "{waited:?}");
    assert_eq!(waited[0]["rate_limited"], true);
    assert!(
        waited[0]["reason"].as_str().is_some_and(|reason| reason
            .contains("a secondary rate limit")
            && !reason.contains("resets at")),
        "{waited:?}"
    );
    let asked = calls_to(&hosted, "--squash --auto");
    assert!(
        asked[1] - asked[0] < 3.0,
        "the backoff, not an allowance's reset: {asked:?}"
    );
    assert!(
        !hosted
            .world
            .host_calls()
            .iter()
            .any(|call| call.contains("rate_limit")),
        "and no allowance was asked about for it"
    );

    // A GraphQL refusal names no reset of its own, so GitHub's report of the allowance
    // is asked — and where that report does not bear the refusal out, or cannot be
    // read, it names no reset either, and the call backs off as above.
    for unreadable in [false, true] {
        let hosted = self::hosted();
        if unreadable {
            hosted
                .world
                .host_holds("gh-state/rate-limit-unreadable", "");
        }
        hosted
            .world
            .host_does_not_answer("--squash --auto", "unreported-limit:1");
        let token = hosted.change("feature/unreported", "feat: land past an unreported limit");
        hosted
            .world
            .onevcs()
            .args(["publish", &token])
            .assert()
            .success()
            .stdout(predicate::str::contains("merged at"));
        assert!(
            hosted
                .world
                .host_calls()
                .iter()
                .any(|call| call.starts_with("api rate_limit")),
            "unreadable {unreadable}: the allowance was asked about"
        );
        let waited = waits(&hosted, &token);
        assert_eq!(waited.len(), 1, "unreadable {unreadable}: {waited:?}");
        assert!(
            !waited[0]["reason"]
                .as_str()
                .unwrap_or_default()
                .contains("resets at"),
            "unreadable {unreadable}: no reset was named: {waited:?}"
        );
        let asked = calls_to(&hosted, "--squash --auto");
        assert!(
            asked[1] - asked[0] < 3.0,
            "unreadable {unreadable}: the backoff: {asked:?}"
        );
    }
}

#[test]
fn the_host_wait_event_is_the_payload_the_contract_documents() {
    // Each field the contract spells, with the type it spells it in, and no other.
    let contract = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/contract.md"),
    )
    .expect("the contract");
    let blocks: Vec<serde_json::Value> = contract
        .split("```json\n")
        .skip(1)
        .filter_map(|rest| rest.split("\n```").next())
        .filter(|block| block.contains("\"rate_limited\""))
        .map(|block| serde_json::from_str(block).expect("the documented payload is JSON"))
        .collect();
    assert_eq!(blocks.len(), 1, "the contract spells one host-wait payload");
    let shape = |payload: &serde_json::Value| -> Vec<(String, &'static str)> {
        payload
            .as_object()
            .expect("an object")
            .iter()
            .map(|(key, value)| {
                let kind = match value {
                    serde_json::Value::String(_) => "string",
                    serde_json::Value::Bool(_) => "bool",
                    serde_json::Value::Number(_) => "number",
                    _ => "other",
                };
                (key.clone(), kind)
            })
            .collect()
    };

    let hosted = hosted();
    hosted
        .world
        .host_does_not_answer("/pulls?head=", "rate-limited-for:1");
    let token = hosted.change("feature/documented", "feat: land as documented");
    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success();
    let waited = waits(&hosted, &token);
    assert_eq!(waited.len(), 1, "{waited:?}");
    assert_eq!(shape(&waited[0]), shape(&blocks[0]), "{}", waited[0]);
    for moment in ["until", "bound"] {
        epoch(waited[0][moment].as_str().expect("a moment"));
        epoch(blocks[0][moment].as_str().expect("a documented moment"));
    }
}

#[test]
fn a_reset_past_the_bound_after_the_change_opened_says_status_names_no_command_and_why() {
    // The change request is open when the check runs are refused past the bound, so
    // what lands the work is the host's policy rather than a verb — `status` names no
    // command, and the reason says so with `status`'s own words.
    let hosted = hosted();
    hosted
        .world
        .host_does_not_answer("/check-runs?per_page", "rate-limited-for:3600");
    let token = hosted.change("feature/opened", "feat: land past the bound");

    let assert = hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("pushed, merge path unverified"))
        .stderr(predicate::str::contains(
            "`onevcs status feature/opened` names no command that lands it now",
        ));
    let said = stderr_of(&assert);
    assert!(!said.contains("publish-branch"), "{said}");
    hosted.world.host_answers_again();
    let output = hosted
        .world
        .onevcs()
        .args(["status", "feature/opened", "--json"])
        .output()
        .expect("the binary runs");
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("the report is JSON");
    assert!(report["next"]["command"].is_null(), "{report}");
}

#[test]
fn a_resumed_publication_waits_out_its_host_too() {
    // The first publication opens the change request and then meets a reset past its
    // bound; the next resumes at the hosted checks, inside a bound of its own, and
    // waits out a limit that lifts within it.
    let hosted = hosted();
    crate::publish_branch::finished_hosted_branch(&hosted, "feature/resumed", "feat: resume");
    hosted
        .world
        .host_does_not_answer("/check-runs?per_page", "rate-limited-for:3600");
    let publish = || {
        let mut command = hosted.world.onevcs();
        command.args([
            "publish-branch",
            "feature/resumed",
            "--repo",
            &hosted.checkout.to_string_lossy(),
        ]);
        command
    };
    publish()
        .assert()
        .code(1)
        .stderr(predicate::str::contains("pushed, merge path unverified"));

    hosted.world.host_answers_again();
    hosted
        .world
        .host_does_not_answer("/check-runs?per_page", "rate-limited-for:2");
    publish()
        .assert()
        .success()
        .stdout(predicate::str::contains("merged at"));
    let stream = "publish-branch-feature-resumed";
    assert_eq!(
        hosted.world.events_of(stream, "publication-resumed").len(),
        1,
        "the second publication resumed rather than pushing again"
    );
    assert_eq!(hosted.world.events_of(stream, "push").len(), 1);
    let waited = waits(&hosted, stream);
    assert_eq!(waited.len(), 1, "and it waited: {waited:?}");
    assert_eq!(waited[0]["rate_limited"], true);
    assert_eq!(hosted.origin_log().len(), 2, "and it landed");
}

/// The landing command a `pushed-unverified` reason names.
fn named_landing(said: &str) -> String {
    let (_, after) = said
        .split_once("land the branch with `")
        .unwrap_or_else(|| panic!("the reason names a landing command:\n{said}"));
    after
        .split_once('`')
        .expect("the command is quoted")
        .0
        .to_owned()
}

/// The command `onevcs status` names as `branch`'s next step.
fn status_names(hosted: &Hosted, branch: &str) -> String {
    let output = hosted
        .world
        .onevcs()
        .args(["status", branch, "--json"])
        .output()
        .expect("the binary runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("the report is JSON");
    report["next"]["command"]
        .as_str()
        .unwrap_or_else(|| panic!("status names a command: {report}"))
        .to_owned()
}

#[test]
fn a_reset_past_the_bound_ends_unverified_naming_the_verb_status_gives_a_held_branch() {
    let hosted = hosted();
    hosted
        .world
        .host_does_not_answer("api user --include", "rate-limited-for:3600");
    let token = hosted.change("feature/held", "feat: land past a spent allowance");

    let started = std::time::Instant::now();
    let assert = hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("pushed, merge path unverified"))
        .stderr(predicate::str::contains("rate limit"));
    let said = stderr_of(&assert);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(15),
        "a reset past the bound is not waited for"
    );
    assert!(waits(&hosted, &token).is_empty(), "nor recorded as a wait");

    // The session still holds the branch, so publishing the session is what lands it —
    // and the reason names exactly what `status` names.
    let named = named_landing(&said);
    assert_eq!(named, format!("onevcs publish {token}"), "{said}");
    hosted.world.host_answers_again();
    assert_eq!(named, status_names(&hosted, "feature/held"));
    assert!(!said.contains("publish-branch"), "{said}");
    lands(&hosted, &named);
}

#[test]
fn a_reset_past_the_bound_on_a_recovery_names_the_verb_its_handed_back_branch_takes() {
    let hosted = hosted();
    // Interrupted work: uncommitted at adoption, which writes the incomplete marker, and
    // handed back unpublished.
    let opened = hosted
        .world
        .onevcs()
        .args([
            "session",
            "open",
            "hosted",
            "--branch",
            "feature/interrupted",
        ])
        .assert()
        .success();
    let stdout = opened.get_output().stdout.clone();
    let (token, worktree) = (token_of(&stdout), worktree_of(&stdout));
    hosted
        .world
        .commit_file(&worktree, "one.txt", "one\n", "feat: the first half");
    std::fs::write(worktree.join("half.txt"), "half\n").expect("uncommitted work");
    for stage in [["session", "adopt"], ["session", "close"]] {
        hosted
            .world
            .onevcs()
            .args(stage)
            .arg(&token)
            .assert()
            .success();
    }
    // Before the run, `status` gives it the `recover` verb.
    let before = status_names(&hosted, "feature/interrupted");
    assert!(before.starts_with("onevcs recover "), "{before}");

    hosted
        .world
        .host_does_not_answer("api user --include", "rate-limited-for:3600");
    let assert = hosted
        .world
        .onevcs()
        .args([
            "recover",
            "feature/interrupted",
            "--repo",
            &hosted.checkout.to_string_lossy(),
        ])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("pushed, merge path unverified"));
    let said = stderr_of(&assert);

    // The recovery pushed the branch with its attestation written, and handed that copy
    // back: `recover` now refuses it and `publish-branch` takes it, which is what
    // `status` names — and so does the reason, decided after the hand-back.
    let named = named_landing(&said);
    hosted.world.host_answers_again();
    assert_eq!(
        named,
        status_names(&hosted, "feature/interrupted"),
        "{said}"
    );
    assert!(named.starts_with("onevcs publish-branch "), "{said}");
    hosted
        .world
        .onevcs()
        .args([
            "recover",
            "feature/interrupted",
            "--repo",
            &hosted.checkout.to_string_lossy(),
        ])
        .assert()
        .code(2)
        .stderr(predicate::str::contains(
            "carries no unattested incomplete provenance",
        ));
    lands(&hosted, &named);
}

/// Run `command` as it was printed, and hold it to landing the branch.
fn lands(hosted: &Hosted, command: &str) {
    let argv: Vec<&str> = command.split_whitespace().skip(1).collect();
    hosted
        .world
        .onevcs()
        .args(&argv)
        .assert()
        .success()
        .stdout(predicate::str::contains("merged at"));
    assert_eq!(hosted.origin_log().len(), 2, "{command} landed the work");
}
