//! The headers a request is sent with, and what they decide about how it is recorded.
//!
//! `lists.rs` holds the ways a caller of `gh api` writes a header, one copy shared with
//! `tests/smoke/recording.rs`. The journeys here are about the other end: a conditional request
//! (`If-None-Match`) that GitHub answers `304 Not Modified` is not counted against the primary
//! rate limit when it was sent authorized, as GitHub's documentation of conditional requests
//! says, so its record charges nothing; sent without a credential it is counted as any other.

// llmlint: ignore-file[e2e_not_mocked] `desk.rs` says in full what the one substituted program
// is and why — GitHub itself is the other end of `gh`, and the gate is offline with no
// credential; the shim, the binary and the store these journeys read are real.

mod lists;

pub use lists::*;

use serde_json::{json, Value};

use super::desk::{run, text, Desk};

/// The pull request listing `gh` printed, sent conditionally and answered as `status` — with no
/// body where that is a `304` — and with `Authorization` left off where `authorized` is not.
fn listing(desk: &Desk, status: &str, authorized: bool) -> Vec<Value> {
    let mut answer = desk
        .captured("rest-query")
        .saying(
            "> Accept: */*\n",
            "> Accept: */*\n> If-None-Match: \"W/stand-in-etag\"\n",
        )
        .saying("< HTTP/2.0 200 OK\n", &format!("< HTTP/2.0 {status}\n"));
    if status.starts_with("304") {
        answer = answer
            .saying("< Content-Length: 2\n", "")
            .saying("\n\n[]\n\n* Request took", "\n\n* Request took");
    }
    if !authorized {
        let debug = answer.debug();
        let header = debug
            .split_inclusive('\n')
            .find(|line| line.starts_with("> Authorization: "))
            .expect("the header gh sends its token in")
            .to_owned();
        answer = answer.saying(&header, "");
    }
    desk.gh.answers_only(&answer.with("stdout", "listed\n"));
    let called = run(&mut desk.shim(&["api", "repos/acme/alpha/pulls"]));
    assert!(called.status.success(), "{called:?}");
    assert_eq!(
        text(&called.stdout),
        "listed\n",
        "the caller is told what gh said"
    );
    let records = desk.records();
    desk.forgets();
    records
}

fn cost(amount: u32, basis: &str) -> Value {
    json!({"unit": "requests", "amount": amount, "basis": basis})
}

#[test]
fn an_authorized_request_answered_not_modified_is_recorded_as_charging_nothing() {
    let desk = Desk::new();
    desk.installs_the_shim();

    let records = listing(&desk, "304 Not Modified", true);
    assert_eq!(
        records.len(),
        1,
        "the request is still recorded: {records:?}"
    );
    let record = &records[0];
    assert_eq!(record["status"], 304, "{record}");
    assert_eq!(record["outcome"], "answered", "{record}");
    assert_eq!(record["kind"], "rest", "{record}");
    assert_eq!(record["cost"], cost(0, "uncharged"), "{record}");
    assert!(
        record["credential"].is_object(),
        "it was sent authorized: {record}"
    );
}

#[test]
fn a_not_modified_answer_without_a_credential_and_an_authorized_full_answer_are_each_counted() {
    let desk = Desk::new();
    desk.installs_the_shim();

    // GitHub counts an unauthenticated request whatever it answers.
    let records = listing(&desk, "304 Not Modified", false);
    assert_eq!(records.len(), 1, "{records:?}");
    let record = &records[0];
    assert_eq!(record["status"], 304, "{record}");
    assert_eq!(record["outcome"], "answered", "{record}");
    assert_eq!(record["credential"], Value::Null, "{record}");
    assert_eq!(record["cost"], cost(1, "counted"), "{record}");

    // A conditional request the resource changed under is answered whole, and counted.
    let records = listing(&desk, "200 OK", true);
    assert_eq!(records.len(), 1, "{records:?}");
    let record = &records[0];
    assert_eq!(record["status"], 200, "{record}");
    assert_eq!(record["outcome"], "answered", "{record}");
    assert!(record["credential"].is_object(), "{record}");
    assert_eq!(record["cost"], cost(1, "counted"), "{record}");
}
