//! What this crate's own verbs and library operations are recorded as, each over a real
//! session: apart from the shim's journeys, as what they run is the crate's publication path.

// llmlint: ignore-file[e2e_not_mocked] `desk.rs` says in full what the substituted `gh` is and
// why: the other end of `gh` is GitHub, which an offline gate cannot ask.

use std::process::Command;

use serde_json::{json, Value};

use super::desk::{included, run, text, this_program, Desk};
use crate::world::Fixture;

/// A session of a repository GitHub hosts as `acme/alpha`, on a desk's machine.
struct Working {
    fixture: Fixture,
    worktree: std::path::PathBuf,
    token: String,
    branch: String,
}

impl Working {
    fn at(desk: &Desk) -> Self {
        let fixture = Fixture::on_github(
            "{publication: change-direct, approvals: none}",
            "acme/alpha",
        );
        let (token, worktree) = fixture.open(&["--branch", "feature/recorded"]);
        // What `change show` asks: the open change requests from that branch.
        let listing = desk
            .captured("rest-query")
            .saying(
                "closed&per_page=1&head=acme:nope",
                "open&head=acme:feature/recorded",
            )
            .with("stdout", included("[]"));
        desk.gh.answers("repos/acme/alpha/pulls", &listing);
        Self {
            fixture,
            worktree,
            token,
            branch: "feature/recorded".to_owned(),
        }
    }

    fn commits(&self, subject: &str) {
        let world = &self.fixture.world;
        world.commit_file(&self.worktree, "recorded.txt", "recorded\n", subject);
    }

    /// `onevcs change show` of it.
    fn shown(&self, desk: &Desk) -> Command {
        let mut command = self.command(desk);
        command.args(["change", "show", &self.token]);
        command
    }

    /// `onevcs` over its state, its `gh` whatever `PATH` finds on `desk`.
    fn command(&self, desk: &Desk) -> Command {
        let mut command = desk.onevcs();
        command
            .env("ONEVCS_HOME", self.fixture.world.home())
            .env(onevcs_usage::DIR_ENV, desk.store());
        command
    }
}

#[test]
fn a_verb_s_requests_are_recorded_as_its_own_once_whichever_gh_it_finds() {
    let desk = Desk::new();
    let working = Working::at(&desk);
    let labels = json!({"onepipeline.run_id": "run-1", "onevcs.verb": "overlaid"});
    let show = || {
        run(working
            .shown(&desk)
            .env(onevcs_usage::LABELS_ENV, labels.to_string())
            .env("CLAUDE_CODE_SESSION_ID", "session-of-the-harness"))
    };
    let expected = desk.record(&json!({
        "tool": "onevcs",
        "caller": "onevcs",
        "route": "/repos/{owner}/{repo}/pulls?head&state",
        "repository": "acme/alpha",
        "rate_limit": desk.reading("core", 5000, 172),
        "duration_ms": 136,
        "manager_session": "session-of-the-harness",
        "labels": {
            "onepipeline.run_id": "run-1",
            "onevcs.verb": "change show",
            "onevcs.identity": "github.com/acme/alpha",
            "onevcs.branch": working.branch,
        },
    }));
    // Unrecorded, for what the verb asks GitHub of its own.
    let unrecorded = run(working.shown(&desk).env(onevcs_usage::DISABLE_ENV, "1"));
    assert!(unrecorded.status.success(), "{unrecorded:?}");
    assert!(desk.records().is_empty());
    let asked = desk.gh.requests();
    std::fs::remove_file(desk.gh.file("requests")).expect("the log starts again");
    // The real `gh`, and then the shim in front of it, which leaves the record to onevcs.
    for shimmed in [false, true] {
        if shimmed {
            desk.installs_the_shim();
        }
        let shown = show();
        assert!(shown.status.success(), "{}", text(&shown.stderr));
        assert!(
            text(&shown.stdout).contains("no open change request"),
            "{shown:?}"
        );
        assert_eq!(text(&shown.stderr), "");
        let records = desk.records();
        assert!(!records.is_empty());
        assert_eq!(desk.gh.requests(), asked, "shimmed: {shimmed}");
        assert_eq!(records.len(), asked.len(), "shimmed: {shimmed}");
        assert!(
            records.iter().all(|record| *record == expected),
            "{records:#?}"
        );
        desk.forgets();
        std::fs::remove_file(desk.gh.file("requests")).expect("the log starts again");
    }
}

#[test]
fn what_a_publication_asks_before_its_change_request_opens_is_labelled_with_its_repository_and_branch(
) {
    let desk = Desk::new();
    let working = Working::at(&desk);
    let visibility = desk
        .captured("rest-query")
        .saying("/pulls?state=closed&per_page=1&head=acme:nope", "")
        .with(
            "stdout",
            included(r#"{"visibility": "private", "private": true}"#),
        );
    desk.gh.answers("repos/acme/alpha --include", &visibility);
    // GitHub refuses to say who asks, so the publication stops at opening its change request.
    let refused = desk
        .captured("not-found")
        .saying("/repos/acme/alpha/nope", "/user")
        .with("stdout", "HTTP/2.0 404 Not Found\r\n\r\n{}")
        .with("said", "gh: Not Found (HTTP 404)\n")
        .with("status", "1");
    desk.gh.answers("", &refused);
    working.commits("feat: add the recorded thing");
    let published = run(working
        .command(&desk)
        .args(["publish", &working.token])
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "20"));
    assert!(!published.status.success(), "{published:?}");
    let records = desk.records();
    let routes: std::collections::BTreeSet<&str> = records
        .iter()
        .map(|record| record["route"].as_str().expect("a route"))
        .collect();
    // What asks whether the repository may be published to names no branch of its own.
    assert_eq!(routes, ["/repos/{owner}/{repo}", "/user"].into());
    for record in &records {
        let expected = json!({
            "onevcs.verb": "publish",
            "onevcs.identity": "github.com/acme/alpha",
            "onevcs.branch": working.branch,
        });
        assert_eq!(record["labels"], expected, "{record:#}");
    }
}

#[test]
fn finding_a_change_request_and_reading_its_comments_are_labelled_the_same() {
    let desk = Desk::new();
    let working = Working::at(&desk);
    let url = "https://github.com/acme/alpha/pull/7";
    let change = json!([{
        "number": 7, "html_url": url, "title": "feat: a thing", "body": null, "draft": true,
        "head": {"sha": "1".repeat(40), "ref": working.branch}, "base": {"ref": "main"},
    }]);
    let listing = desk
        .captured("rest-query")
        .with("stdout", included(&change.to_string()));
    // What was found is said of the change request before the search for it has ended.
    let none = json!({"pageInfo": {"hasNextPage": false, "endCursor": null}, "nodes": []});
    let comments = json!({"data": {"rateLimit": {"cost": 1}, "repository": {"pullRequest": {
        "url": url, "reviewThreads": none, "comments": none, "reviews": none,
    }}}});
    let comments = desk
        .captured("graphql-cost")
        .with("stdout", comments.to_string());
    std::fs::remove_dir_all(desk.gh.file("answers")).expect("what it answered");
    std::fs::create_dir(desk.gh.file("answers")).expect("a directory");
    desk.gh.answers("api graphql", &comments);
    desk.gh.answers("", &listing);
    let read = run(working
        .command(&desk)
        .args(["change", "comments", &working.token]));
    assert!(read.status.success(), "{}", text(&read.stderr));
    let records = desk.records();
    let kinds: Vec<&Value> = records.iter().map(|record| &record["kind"]).collect();
    assert_eq!(kinds, ["rest", "graphql"]);
    for record in &records {
        let expected = json!({
            "onevcs.verb": "change comments",
            "onevcs.identity": "github.com/acme/alpha",
            "onevcs.branch": working.branch,
        });
        assert_eq!(record["labels"], expected, "{record:#}");
    }
}

#[test]
fn a_library_operation_labels_what_it_asks_and_nothing_after_it() {
    use onevcs::RemoteHost as _;

    let desk = Desk::new();
    let working = Working::at(&desk);
    // As a program linking this crate runs: only safe because `cargo nextest` gives each test
    // its own process.
    let shown = working.shown(&desk);
    for (name, _) in std::env::vars_os() {
        std::env::remove_var(name);
    }
    for (name, value) in shown.get_envs() {
        if let Some(value) = value {
            std::env::set_var(name, value);
        }
    }
    let token = onevcs::SessionToken(working.token.clone());
    let shown = onevcs::session_change(&onevcs::Providers::real(), &token).expect("an answer");
    assert!(shown.is_none());
    let host = onevcs::GitHub::new("acme/alpha").expect("a host");
    let open = host
        .find_changes("feature/recorded", "main")
        .expect("an answer");
    assert!(open.is_empty());

    let records = desk.records();
    assert_eq!(records.len(), 2, "{records:#?}");
    let of_the_operation = json!({
        "onevcs.verb": "change show",
        "onevcs.identity": "github.com/acme/alpha",
        "onevcs.branch": working.branch,
    });
    assert_eq!(records[0]["labels"], of_the_operation);
    assert_eq!(
        records[1]["labels"],
        json!({}),
        "a call no operation makes has no verb"
    );
    for record in &records {
        assert_eq!(record["tool"], "onevcs");
        assert_eq!(
            record["caller"],
            this_program(),
            "the program the library runs in"
        );
    }
}

#[test]
fn a_refusal_is_read_by_a_verb_as_it_was_before_its_requests_were_recorded() {
    let desk = Desk::new();
    let working = Working::at(&desk);
    let limited = desk
        .captured("refused-at-an-exhausted-window")
        .with(
            "stdout",
            "HTTP/2.0 403 Forbidden\r\nX-Ratelimit-Remaining: 0\r\n\r\n{}",
        )
        .with(
            "said",
            "gh: API rate limit exceeded for user ID 1. (HTTP 403)\n",
        )
        .with("status", "1");
    desk.gh.answers_only(&limited);
    let told = |disabled: &str| {
        let shown = run(working
            .shown(&desk)
            .env(onevcs_usage::DISABLE_ENV, disabled));
        assert!(!shown.status.success());
        (
            shown.status.code(),
            text(&shown.stdout),
            text(&shown.stderr),
        )
    };
    let unrecorded = told("1");
    assert!(unrecorded.2.contains("rate limit"), "{unrecorded:?}");
    assert!(!desk.store().exists(), "nothing was written");
    assert_eq!(told(""), unrecorded);
    let records = desk.records();
    assert!(!records.is_empty());
    for record in records {
        assert_eq!(record["outcome"], "rate-limited");
        assert_eq!(record["rate_limit_kind"], "primary");
    }
}
