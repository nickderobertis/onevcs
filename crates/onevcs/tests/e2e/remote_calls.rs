//! An operation reports the remote calls it made as a `remote-calls` event on the
//! stream it already writes, and what it reports is what the host was asked.
//!
//! Every journey here drives the real binary — or, for a prepared invocation, the
//! library entry point a consumer links — over real git, a real bare origin, the real
//! registry and the real streams. The host is the crate's one `gh` double, which keeps a
//! ledger of every call it was started for; the journeys hold the counts on the emitted
//! envelopes to that ledger, call for call and label for label.

// llmlint: ignore-file[expensive_tests_stay_behind_their_own_edge] what these journeys
// exercise is the pass over finished branches and what it asks of the host — `retire.rs`,
// `verdict.rs`, `remembered.rs`, `remote_calls.rs`, `stream.rs`, `gh.rs` and the `gh`
// double — which is exactly what the e2e tier's inputs are keyed on, so an edge of their
// own would rerun on the same changes. Their waits are the two seconds a record must
// stand before it is remembered and the one second a publication watches, which are the
// behaviour the journeys are about rather than a cost an unrelated change pays.
// llmlint: ignore-file[e2e_not_mocked] GitHub is the boundary whose calls these journeys
// count, and the states they need — a read that fails once, a read refused every time, a
// change request past every page size — are ones a real host cannot be put in on demand
// from an offline, credential-free gate. What stands in for it is the crate's one `gh`
// double, reached through the `ONEVCS_GH` seam the contract names for exactly this; the
// binary, git, the origin, the streams and every count in between are real.

use std::collections::BTreeMap;

use onevcs::{Providers, Vcs as _};
use serde_json::Value;

use crate::honesty::inhabit;
use crate::host::{Hosted, AUTOMATED, REVIEWED};
use crate::world::{Check, World};

/// What GitHub's implementation calls one `gh` call, restated here from the contract
/// rather than taken from the crate: a `gh api` naming `graphql` and every `gh pr` verb
/// is `graphql`, any other `gh api` is `rest`, and anything else is `other`.
fn label_of(call: &str) -> &'static str {
    let words: Vec<&str> = call.split_whitespace().collect();
    match words.as_slice() {
        ["api", rest @ ..] if rest.contains(&"graphql") => "graphql",
        ["api", ..] => "rest",
        ["pr", ..] => "graphql",
        _ => "other",
    }
}

/// The calls the host's ledger holds from `mark` on, counted by label.
fn asked(world: &World, mark: usize) -> BTreeMap<String, u64> {
    let mut counts = BTreeMap::new();
    for call in world.host_calls().split_off(mark) {
        *counts.entry(label_of(&call).to_owned()).or_insert(0) += 1;
    }
    counts
}

/// Every stream under the state root, by token.
fn streams(world: &World) -> Vec<String> {
    let mut tokens: Vec<String> = std::fs::read_dir(world.home().join("streams"))
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
                .filter_map(|name| name.strip_suffix(".ndjson").map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    tokens.sort();
    tokens
}

/// The `calls` of some `remote-calls` events, summed label by label — which is the
/// whole of what a consumer does with them.
fn summed<'a>(events: impl IntoIterator<Item = &'a Value>) -> BTreeMap<String, u64> {
    let mut total = BTreeMap::new();
    for event in events {
        let calls = event["payload"]["calls"]
            .as_object()
            .unwrap_or_else(|| panic!("a remote-calls event carries `calls`: {event}"));
        assert!(!calls.is_empty(), "an event that counts nothing: {event}");
        assert_eq!(
            event["payload"].as_object().map(|payload| payload.len()),
            Some(1),
            "`calls` is the whole payload: {event}"
        );
        for (label, count) in calls {
            let count = count
                .as_u64()
                .filter(|count| *count > 0)
                .unwrap_or_else(|| panic!("a count is a positive integer: {event}"));
            *total.entry(label.clone()).or_insert(0) += count;
        }
        assert_eq!(event["phase"], "review", "{event}");
        assert_eq!(event["labels"]["significance"], "progress", "{event}");
    }
    total
}

/// Every `remote-calls` event on every stream of this world.
fn reported(world: &World) -> Vec<Value> {
    streams(world)
        .iter()
        .flat_map(|token| world.events_of(token, "remote-calls"))
        .collect()
}

fn green() -> Check {
    Check {
        name: "gate",
        status: "completed",
        conclusion: Some("success"),
        required: true,
    }
}

#[test]
fn a_publication_reports_every_call_it_made_a_failed_one_and_its_retry_among_them() {
    let hosted = Hosted::new(AUTOMATED);
    let world = &hosted.world;
    world.host_checks(&[green()]);
    // The lookup of where the settled check ran answers 502 once, and is asked again.
    world.host_does_not_answer("/check-runs?check_name=", "server-error:1");
    let token = hosted.change("feature/counted", "feat: land and be counted");
    // Opening a session asks the host nothing, and says nothing about calls.
    assert_eq!(reported(world), Vec::<Value>::new());

    world.onevcs().args(["publish", &token]).assert().success();

    let lookups = world
        .host_calls()
        .iter()
        .filter(|call| call.contains("/check-runs?check_name="))
        .count();
    assert_eq!(lookups, 2, "the failed lookup and its retry are both calls");
    // One event, the last the publication wrote on its session's stream…
    let events = world.events(&token);
    let last = events.last().expect("the publication recorded events");
    assert_eq!(last["kind"], "remote-calls", "{last}");
    assert_eq!(world.events_of(&token, "remote-calls").len(), 1);
    // …and everything any stream reports is exactly what the host was asked: both of
    // GitHub's APIs were used, and each call is under the label of the API it used.
    let total = summed(&reported(world));
    assert_eq!(total, asked(world, 0));
    assert!(total["rest"] > 0 && total["graphql"] > 0, "{total:?}");
    assert_eq!(
        total.values().sum::<u64>(),
        world.host_calls().len() as u64,
        "every call the host was started for, once"
    );

    // Closing the session runs the pass over finished branches, which reports what it
    // asked on the host's own stream for those passes — and nothing is counted twice.
    world
        .onevcs()
        .args(["session", "close", &token])
        .assert()
        .success();
    assert_eq!(summed(&reported(world)), asked(world, 0));
}

#[test]
fn a_read_the_host_refuses_every_time_is_counted_call_by_call_and_the_refusals_are_calls() {
    let hosted = Hosted::new(AUTOMATED);
    let world = &hosted.world;
    world.host_checks(&[green()]);
    world.host_does_not_answer("/pulls?head=", "server-error:always");
    let token = hosted.change("feature/down", "feat: land through an outage");

    // The publication pushes, cannot find its change request for as long as it is
    // willing to wait, and ends without one: it failed, and it still says what it spent.
    world
        .onevcs()
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "3")
        .args(["publish", &token])
        .assert()
        .failure();

    let refused = world
        .host_calls()
        .iter()
        .filter(|call| call.contains("/pulls?head="))
        .count() as u64;
    assert!(refused >= 2, "the read was retried: {refused}");
    let events = world.events_of(&token, "remote-calls");
    assert_eq!(events.len(), 1, "{events:?}");
    let total = summed(&reported(world));
    assert_eq!(total, asked(world, 0));
    assert!(total["rest"] >= refused, "{total:?}");
}

#[test]
fn a_read_past_every_page_size_reports_a_call_for_each_page() {
    let world = World::new();
    let origin = world.bare_origin("widgets");
    world.install_fake_host(&origin);
    let host = world.serve_reviews("acme-corp/widgets");
    host.pull(1);
    // One thread of 120 comments: three pages, each a request of its own.
    let long = host.thread(
        1,
        "src/long.rs",
        Some(1),
        crate::review_host::VIEWER,
        "The first word.",
    );
    for n in 1..120 {
        host.thread_reply(
            1,
            &long.thread,
            crate::review_host::VIEWER,
            &format!("Word {n}."),
        );
    }

    let read = world
        .onevcs()
        .args([
            "change",
            "comments",
            "https://github.com/acme-corp/widgets/pull/1",
            "--json",
        ])
        .output()
        .expect("the binary runs");
    assert!(
        read.status.success(),
        "{}",
        String::from_utf8_lossy(&read.stderr)
    );

    assert_eq!(world.host_calls().len(), 3, "{:?}", world.host_calls());
    let events = reported(&world);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(summed(&events), BTreeMap::from([("graphql".to_owned(), 3)]));
    assert_eq!(summed(&events), asked(&world, 0));
}

#[test]
fn a_prepared_invocation_reports_its_calls_last_on_the_stream_its_reader_reads() {
    let hosted = Hosted::new(REVIEWED);
    let world = &hosted.world;
    inhabit(world);
    world.host_checks(&[green()]);
    let repository = onevcs::resolve_repository(&Providers::real(), "hosted")
        .expect("the registered identity")
        .identity;
    let finished = crate::library::worked(world, "feature/operation");
    onevcs::Git
        .close_session(&finished.token)
        .expect("the session closes");
    let before = world.host_calls().len();
    let already = summed(&reported(world));

    let operation = onevcs::OperationHandle::prepare(&onevcs::DirectOperation::PublishBranch {
        repository: repository.clone(),
        branch: "feature/operation".to_owned(),
    })
    .expect("a prepared invocation");
    let outcome = onevcs::publish_branch_in_operation(
        &Providers::real(),
        &onevcs::BranchPublishRequest {
            repo: world.path("hosted"),
            branch: "feature/operation".to_owned(),
            title: None,
            body: None,
            policy: None,
            term_scope: Default::default(),
        },
        &operation,
    );
    assert!(outcome.is_ok(), "{outcome:?}");

    // Read the way the engine relays it: through the invocation's own reader.
    let batch = onevcs::OperationEvents::open(&operation)
        .expect("the invocation's reader")
        .read()
        .expect("the invocation's events");
    let counted: Vec<&onevcs::Envelope> = batch
        .iter()
        .filter(|event| event.kind.as_str() == "remote-calls")
        .collect();
    assert_eq!(counted.len(), 1, "{batch:?}");
    let last = batch.last().expect("events");
    assert_eq!(last.kind.as_str(), "remote-calls");
    assert_eq!(last.labels.extra["identity"], repository.as_str());
    assert_eq!(last.labels.extra["operation_id"], operation.id());
    let on_the_invocation = summed([&serde_json::json!({
        "payload": last.payload,
        "phase": "review",
        "labels": {"significance": last.labels.extra["significance"]},
    })]);
    // What the invocation's reader hands over is exactly what the invocation asked…
    let spent = asked(world, before);
    assert!(!spent.is_empty(), "the publication asked the host");
    assert_eq!(on_the_invocation, spent);
    // …and the streams of the whole state root, summed, still say what the host was
    // asked from the start: mirroring the event into the invocation doubles nothing.
    let mut whole = already;
    for (label, count) in spent {
        *whole.entry(label).or_insert(0) += count;
    }
    assert_eq!(summed(&reported(world)), whole);
}

#[test]
fn a_client_that_could_not_be_started_made_no_call_and_none_is_reported() {
    let world = World::new();
    let origin = world.bare_origin("widgets");
    world.install_fake_host(&origin);
    let host = world.serve_reviews("acme-corp/widgets");
    host.pull(1);

    // The program named as `gh` is not there, so no request was ever made.
    let read = world
        .onevcs()
        .env("ONEVCS_GH", world.path("bin/not-installed"))
        .args([
            "change",
            "comments",
            "https://github.com/acme-corp/widgets/pull/1",
            "--json",
        ])
        .output()
        .expect("the binary runs");
    assert!(!read.status.success(), "a read with no client fails");
    assert_eq!(world.host_calls(), Vec::<String>::new());
    assert_eq!(reported(&world), Vec::<Value>::new());

    // The same read through the client that is there is the one call it makes.
    world
        .onevcs()
        .args([
            "change",
            "comments",
            "https://github.com/acme-corp/widgets/pull/1",
            "--json",
        ])
        .assert()
        .success();
    assert_eq!(summed(&reported(&world)), asked(&world, 0));
    assert_eq!(summed(&reported(&world)).values().sum::<u64>(), 1);
}
