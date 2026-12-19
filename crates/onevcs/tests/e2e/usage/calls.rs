//! What each kind of call is recorded as, and that its caller is told the same: the journeys
//! over every shape of debug output, on a POSIX host.

// llmlint: ignore-file[e2e_not_mocked] `desk.rs` says in full what the one substituted program
// is and why: the other end of `gh` is GitHub, which an offline gate cannot ask to exhaust a
// window. `tests/smoke/recording.rs` holds the same reading to the real `gh`.

use std::process::{Output, Stdio};

use serde_json::{json, Value};

use super::desk::{fingerprint, run, text, Answer, Desk, StandIn, HELD};
use super::header_forms;

/// The refusals GitHub sends as HTTP 200, as onetaskgraph's GitHub plugin recorded them.
const SECONDARY: &str = r#"{"errors":[{"type":"RATE_LIMITED","message":"You have exceeded a secondary rate limit. Please wait a few minutes before you try again."}]}"#;
const PRIMARY: &str =
    r#"{"errors":[{"type":"RATE_LIMITED","message":"API rate limit exceeded for user ID 1."}]}"#;

const PULLS: &str = "repos/acme/alpha/pulls?state=closed&per_page=1&head=acme:nope";

fn points(amount: u32, basis: &str) -> Value {
    json!({"unit": "points", "amount": amount, "basis": basis})
}

fn requests(amount: u32, basis: &str) -> Value {
    json!({"unit": "requests", "amount": amount, "basis": basis})
}

/// A record of one GraphQL request, with `fields` over what every one of them says.
fn graphql(desk: &Desk, fields: &Value) -> Value {
    let mut record = desk.record(&json!({
        "kind": "graphql",
        "method": "POST",
        "route": "/graphql",
        "cost": points(1, "lower-bound"),
    }));
    for (key, value) in fields.as_object().expect("fields") {
        record[key] = value.clone();
    }
    record
}

/// Holds `behind`, what a call through the shim came to, to what the same call came to
/// without it.
#[track_caller]
fn same(direct: &Output, behind: &Output) {
    assert_eq!(text(&behind.stderr), text(&direct.stderr), "standard error");
    assert_eq!(
        text(&behind.stdout),
        text(&direct.stdout),
        "standard output"
    );
    assert_eq!(behind.status, direct.status);
}

/// Every call these journeys make of the stand-in, with what each of its requests is
/// recorded as.
pub fn exchanges(desk: &Desk) -> Vec<(&'static str, Vec<&'static str>, Answer, Vec<Value>)> {
    let core = |used| desk.reading("core", 5000, used);
    let of_graphql = |used| desk.reading("graphql", 5000, used);
    let login = |fields: Value| {
        let mut all = json!({"operation": "ViewerLogin"});
        all.as_object_mut()
            .expect("fields")
            .extend(fields.as_object().expect("fields").clone());
        graphql(desk, &all)
    };
    let mut endpoint = core(172);
    endpoint["source"] = "rate-limit-endpoint".into();
    // Each answer of `gh`'s own cache carries the reading GitHub gave with it long before.
    let kept = |used: u32| {
        let mut reading = of_graphql(used);
        let before = reading["reset"].as_i64().expect("a reset") - 20 * 3600;
        reading["reset"] = before.into();
        graphql(
            desk,
            &json!({
                "ambiguous": true, "outcome": "cached", "cost": points(0, "not-run"),
                "rate_limit": reading, "duration_ms": 0,
            }),
        )
    };
    let mut burst = vec![
        graphql(
            desk,
            &json!({"operation": "PullRequestByNumber", "rate_limit": of_graphql(192), "duration_ms": 231}),
        ),
        kept(4),
        kept(113),
        graphql(
            desk,
            &json!({"operation": "PullRequestStatusChecks", "rate_limit": of_graphql(47), "duration_ms": 359}),
        ),
    ];
    burst[1]["operation"] = "PullRequest_fields2".into();
    burst[2]["operation"] = "PullRequest_fields".into();
    let refused_as_a_200 = |named: &str, kind: &str, body: &str| {
        (
            desk.captured("graphql")
                .saying("ViewerLogin", named)
                .answering(body)
                .with("stdout", body)
                .with("said", "gh: API rate limit exceeded\n")
                .with("status", "1"),
            vec![graphql(
                desk,
                &json!({
                    "operation": named, "outcome": "rate-limited", "rate_limit_kind": kind,
                    "cost": points(0, "not-run"), "rate_limit": of_graphql(45), "duration_ms": 151,
                }),
            )],
        )
    };
    let (secondary, recorded_secondary) = refused_as_a_200("Throttled", "secondary", SECONDARY);
    let (primary, recorded_primary) = refused_as_a_200("Exhausted", "primary", PRIMARY);
    vec![
        (
            "a REST request with a query",
            vec!["api", PULLS],
            desk.captured("rest-query").with("stdout", "[]"),
            vec![desk.record(&json!({
                "route": "/repos/{owner}/{repo}/pulls?head&per_page&state",
                "repository": "acme/alpha", "rate_limit": core(172), "duration_ms": 136,
            }))],
        ),
        (
            "GitHub's own answer about the limits",
            vec!["api", "rate_limit"],
            desk.captured("rate-limit")
                .with("stdout", "{\"rate\":{}}\n"),
            vec![desk.record(&json!({
                "route": "/rate_limit", "cost": requests(0, "uncharged"),
                "rate_limit": endpoint, "duration_ms": 155,
            }))],
        ),
        (
            "a 404",
            vec!["api", "repos/acme/alpha/nope"],
            desk.captured("not-found")
                .with("stdout", "{\"message\": \"Not Found\"}")
                .with("said", "gh: Not Found (HTTP 404)\n")
                .with("status", "1"),
            vec![desk.record(&json!({
                "route": "/repos/{owner}/{repo}/nope", "repository": "acme/alpha",
                "status": 404, "outcome": "refused", "duration_ms": 18,
            }))],
        ),
        (
            "a refusal at an exhausted window",
            vec!["api", "search/code?q=onevcs"],
            desk.captured("refused-at-an-exhausted-window")
                .with(
                    "said",
                    "gh: API rate limit exceeded for user ID 1. (HTTP 403)\n",
                )
                .with("status", "1"),
            vec![desk.record(&json!({
                "route": "/search/code?per_page&q", "status": 403, "outcome": "rate-limited",
                "rate_limit_kind": "primary", "cost": requests(0, "not-run"),
                "rate_limit": desk.reading("code_search", 10, 10), "duration_ms": 75,
            }))],
        ),
        (
            "a refusal for a secondary limit",
            vec!["api", "repos/acme/alpha/issues/7"],
            desk.captured("refused-at-an-exhausted-window")
                .saying(
                    "/search/code?q=onevcs+repo:acme/alpha&per_page=1",
                    "/repos/acme/alpha/issues/7",
                )
                .saying(
                    "X-Ratelimit-Resource: code_search",
                    "X-Ratelimit-Resource: core",
                )
                .saying(
                    "X-Ratelimit-Limit: 10\n",
                    "Retry-After: 60\n< X-Ratelimit-Limit: 5000\n",
                )
                .saying("X-Ratelimit-Remaining: 0", "X-Ratelimit-Remaining: 4990")
                .saying(
                    "API rate limit exceeded for user ID 1.",
                    "You have exceeded a secondary rate limit.",
                )
                .with("status", "1"),
            vec![desk.record(&json!({
                "route": "/repos/{owner}/{repo}/issues/{n}", "repository": "acme/alpha",
                "status": 403, "outcome": "rate-limited", "rate_limit_kind": "secondary",
                "cost": requests(0, "not-run"), "rate_limit": core(10), "duration_ms": 75,
            }))],
        ),
        (
            "a request nothing answered",
            vec!["api", "user"],
            desk.captured("unanswered")
                .with(
                    "said",
                    "Get \"https://api.github.com/user\": connection refused\n",
                )
                .with("status", "1"),
            vec![desk.record(&json!({
                "route": "/user", "status": null, "outcome": "unanswered", "duration_ms": 0,
            }))],
        ),
        (
            "a GraphQL request",
            vec![
                "api",
                "graphql",
                "-f",
                "query=query ViewerLogin { viewer { login } }",
            ],
            desk.captured("graphql").with("stdout", "{\"data\":{}}"),
            vec![login(
                json!({"rate_limit": of_graphql(45), "duration_ms": 151}),
            )],
        ),
        (
            "a GraphQL request that asked what it cost",
            vec![
                "api",
                "graphql",
                "-f",
                "query=query ViewerLogin { rateLimit { cost } }",
            ],
            desk.captured("graphql-cost")
                .saying("\"cost\": 1", "\"cost\": 7"),
            vec![login(json!({
                "cost": points(7, "reported"), "rate_limit": of_graphql(46), "duration_ms": 136,
            }))],
        ),
        (
            "a secondary refusal sent as HTTP 200",
            vec![
                "api",
                "graphql",
                "-f",
                "query=query Throttled { viewer { login } }",
            ],
            secondary,
            recorded_secondary,
        ),
        (
            "a primary refusal sent as HTTP 200",
            vec![
                "api",
                "graphql",
                "-f",
                "query=query Exhausted { viewer { login } }",
            ],
            primary,
            recorded_primary,
        ),
        (
            "a burst, part of it out of gh's own cache",
            vec!["pr", "checks", "807", "-R", "acme/alpha"],
            desk.captured("pr-checks")
                .with("stdout", "gate\tpass\n")
                .with("status", "8"),
            burst,
        ),
        (
            "a call that runs git first",
            vec!["pr", "view", "807"],
            desk.captured("command-traces")
                .with("stdout", "{\"number\":807}\n"),
            vec![graphql(
                desk,
                &json!({
                    "operation": "PullRequestByNumber", "rate_limit": of_graphql(50), "duration_ms": 181,
                }),
            )],
        ),
        (
            "a download from the storage GitHub redirects it to",
            vec!["api", "repos/acme/alpha/actions/artifacts/17287432466/zip"],
            desk.captured("download")
                .with("stdout", [0x50, 0x4b, 0, 0xff, 0x0a]),
            vec![desk.record(&json!({
                "route": "/repos/{owner}/{repo}/actions/artifacts/{n}/zip",
                "repository": "acme/alpha", "status": 302, "rate_limit": core(175),
                "duration_ms": 301,
            }))],
        ),
        (
            "a call that asks GitHub nothing",
            vec!["--version"],
            Answer::default().with("stdout", "gh version 2.96.0\n"),
            vec![],
        ),
    ]
}

/// What tells one call apart from every other.
pub fn distinct(arguments: &[&str]) -> String {
    arguments.join(" ")
}

#[test]
fn every_request_behind_the_shim_is_one_record_and_its_caller_is_told_the_same() {
    let desk = Desk::new();
    desk.installs_the_shim();
    let exchanges = exchanges(&desk);
    for (_, arguments, answer, _) in &exchanges {
        desk.gh.answers(&distinct(arguments), answer);
    }
    for (what, arguments, _, expected) in &exchanges {
        let direct = desk.past_the_shim(arguments).output().expect("gh runs");
        let behind = run(&mut desk.shim(arguments));
        assert_eq!(behind.stdout, direct.stdout, "{what}");
        assert_eq!(text(&behind.stderr), text(&direct.stderr), "{what}");
        assert_eq!(behind.status, direct.status, "{what}");
        assert_eq!(desk.records(), *expected, "{what}");
        desk.forgets();
    }
}

#[test]
fn a_caller_debugging_gh_is_shown_what_gh_shows_under_the_caller_s_own_setting() {
    let desk = Desk::new();
    desk.installs_the_shim();
    let exchanges = exchanges(&desk);
    for (_, arguments, answer, _) in &exchanges {
        desk.gh.answers(&distinct(arguments), answer);
    }
    let settings: [&[(&str, &str)]; 8] = [
        &[("GH_DEBUG", "1")],
        &[("GH_DEBUG", "api")],
        &[("GH_DEBUG", "")],
        &[("DEBUG", "true")],
        &[("DEBUG", "api")],
        &[("DEBUG", "verbose")],
        &[("GH_DEBUG", "0"), ("DEBUG", "1")],
        &[("GH_DEBUG", "yes"), ("DEBUG", "api")],
    ];
    let mut shown = std::collections::BTreeSet::new();
    for setting in settings {
        for (what, arguments, _, expected) in &exchanges {
            let direct = run(desk.past_the_shim(arguments).envs(setting.iter().copied()));
            let behind = run(desk.shim(arguments).envs(setting.iter().copied()));
            assert_eq!(
                text(&behind.stderr),
                text(&direct.stderr),
                "{what} under {setting:?}"
            );
            assert_eq!(behind.stdout, direct.stdout, "{what} under {setting:?}");
            assert_eq!(behind.status, direct.status, "{what} under {setting:?}");
            assert_eq!(desk.records(), *expected, "{what} under {setting:?}");
            desk.forgets();
            if *what == "a call that runs git first" {
                shown.insert(text(&direct.stderr).lines().count());
            }
        }
    }
    // None of it, the request times with the two commands traced, and all of it.
    assert_eq!(shown.len(), 3, "{shown:?}");
    assert!(shown.contains(&0) && shown.contains(&5), "{shown:?}");
}

#[test]
fn a_call_is_read_the_same_in_the_colours_gh_gives_a_terminal() {
    let desk = Desk::new();
    desk.installs_the_shim();
    let said = "gh: Not Found (HTTP 404)\n";
    let answer = desk
        .captured("not-found-at-a-terminal")
        .with("said", said)
        .with("status", "1");
    desk.gh.answers("", &answer);
    let behind = run(&mut desk.shim(&["api", "repos/acme/alpha/nope"]));
    // What `gh` asks the terminal about its background is for the terminal to answer.
    assert_eq!(
        text(&behind.stderr),
        format!("\u{1b}]11;?\u{1b}\\\u{1b}[6n{said}")
    );
    let expected = desk.record(&json!({
        "route": "/repos/{owner}/{repo}/nope", "repository": "acme/alpha",
        "status": 404, "outcome": "refused", "duration_ms": 19,
    }));
    assert_eq!(desk.records(), [expected]);
}

#[test]
fn a_call_at_a_terminal_is_read_the_same_wherever_one_write_of_it_ends() {
    let desk = Desk::new();
    desk.installs_the_shim();
    let whole = desk
        .captured("not-found-at-a-terminal")
        .with("said", "gh: Not Found (HTTP 404)\n");
    // Each `¦` is where one write ends and the next begins.
    for (piece, broken) in [
        ("\u{1b}]11;?", "\u{1b}¦]11;?"),
        ("]11;?", "]1¦1;?"),
        ("?\u{1b}\\", "?\u{1b}¦\\"),
        ("[6n", "[¦6n"),
        ("[6n*", "[6n¦*"),
        ("* Request at", "* Requ¦est at"),
        ("[6n* Request at", "¦[6n¦* ¦Request at"),
        ("* Request to", "* Requ¦est to"),
        ("\u{1b}[34mhttps", "\u{1b}[3¦4mhttps"),
    ] {
        desk.gh
            .answers_only(&whole.clone().saying(piece, &broken.replace('¦', "\0")));
        let behind = run(&mut desk.shim(&["api", "repos/acme/alpha/nope"]));
        assert_eq!(
            text(&behind.stderr),
            "\u{1b}]11;?\u{1b}\\\u{1b}[6ngh: Not Found (HTTP 404)\n",
            "{broken:?}"
        );
        let expected = desk.record(&json!({
            "route": "/repos/{owner}/{repo}/nope", "repository": "acme/alpha",
            "status": 404, "outcome": "refused", "duration_ms": 19,
        }));
        assert_eq!(desk.records(), [expected], "{broken:?}");
        desk.forgets();
    }
}

#[test]
fn a_call_is_recorded_whatever_its_clock_says() {
    let desk = Desk::new();
    desk.installs_the_shim();
    let answer = desk.captured("not-found");
    // A moment nobody can read is taken for now, which it is within a call of.
    let debug = answer.debug();
    let sent = debug.lines().next().expect("the request's time").to_owned();
    desk.gh
        .answers_only(&answer.saying(&sent, "* Request at noon"));
    let began = time::OffsetDateTime::now_utc() - time::Duration::milliseconds(1);
    run(&mut desk.shim(&["api", "it"]));
    let at = desk.records()[0]["at"].as_str().expect("a time").to_owned();
    let at = time::OffsetDateTime::parse(&at, &time::format_description::well_known::Rfc3339);
    let at = at.expect("a time");
    assert!(began <= at && at <= time::OffsetDateTime::now_utc(), "{at}");

    // One on a second exactly is written without a fraction.
    desk.forgets();
    let on_the_second = desk.captured("not-found").saying(".49472089 ", " ");
    desk.gh.answers_only(&on_the_second);
    run(&mut desk.shim(&["api", "it"]));
    let at = desk.records()[0]["at"].clone();
    assert!(at.as_str().is_some_and(|at| at.ends_with(".000Z")), "{at}");
}

#[test]
fn an_answer_gh_kept_is_cached_only_where_its_caller_asked_for_the_cache() {
    let desk = Desk::new();
    desk.installs_the_shim();
    let fresh = desk.captured("rest-query");
    let debug = fresh.debug();
    let dated = debug
        .lines()
        .find(|line| line.starts_with("< Date: "))
        .expect("when GitHub answered");
    let kept = fresh
        .clone()
        .saying(dated, "< Date: Fri, 11 Dec 2026 12:07:13 GMT");
    let counted = requests(1, "counted");
    let not_run = requests(0, "not-run");
    for (answer, option, outcome, cost) in [
        (&kept, &["--cache", "1h"][..], "cached", &not_run),
        (&kept, &["--cache=1h"], "cached", &not_run),
        // Not yet kept, so this is the call that GitHub answers and charges.
        (&fresh, &["--cache", "1h"], "answered", &counted),
        // No cache was asked, so an older `Date` says only that the clocks disagree.
        (&kept, &["--cached=1h"], "answered", &counted),
        (&kept, &[], "answered", &counted),
    ] {
        desk.gh.answers_only(answer);
        run(&mut desk.shim(&[&["api", PULLS], option].concat()));
        let [record] = desk.records().try_into().expect("one record");
        assert_eq!(record["outcome"], outcome, "{option:?}");
        assert_eq!(record["cost"], *cost, "{option:?}");
        desk.forgets();
    }
}

#[test]
fn how_long_a_request_took_is_read_however_gh_writes_it() {
    let desk = Desk::new();
    desk.installs_the_shim();
    for (took, recorded) in [
        ("120ns", json!(0)),
        ("850µs", json!(0)),
        ("1.2s", json!(1200)),
        ("1m2.5s", json!(62_500)),
        ("1h1m0.25s", json!(3_660_250)),
        ("0s", json!(0)),
        ("a while", Value::Null),
        ("12", Value::Null),
    ] {
        let answer = desk.captured("not-found").saying("18.829382ms", took);
        desk.gh.answers_only(&answer);
        run(&mut desk.shim(&["api", "it"]));
        let records = desk.records();
        assert_eq!(records.len(), 1, "{took}");
        assert_eq!(records[0]["duration_ms"], recorded, "{took}");
        desk.forgets();
    }
}

#[test]
fn a_graphql_request_is_named_by_the_operation_its_document_names() {
    let desk = Desk::new();
    desk.installs_the_shim();
    for (document, operation) in [
        ("mutation AddComment($id: ID!) { it }", json!("AddComment")),
        (
            "fragment F on User { login } query Viewer { viewer { ...F } }",
            json!("Viewer"),
        ),
        ("query($owner: String!) { it }", Value::Null),
        ("{ viewer { login } }", Value::Null),
    ] {
        let answer = desk
            .captured("graphql")
            .saying("query ViewerLogin { viewer { login } }", document);
        desk.gh.answers_only(&answer);
        run(&mut desk.shim(&["api", "graphql"]));
        assert_eq!(desk.records()[0]["operation"], operation, "{document}");
        desk.forgets();
    }
}

#[test]
fn a_request_is_recorded_wherever_github_serves_its_api_and_nowhere_else() {
    let desk = Desk::new();
    desk.installs_the_shim();
    let api = "https://api.github.com/";
    let at = |host: &str, path: &str| {
        desk.captured("not-found")
            .saying(api, &format!("https://{host}/"))
            .saying("/repos/acme/alpha/nope", path)
    };
    let nope = "/repos/{owner}/{repo}/nope";
    let released = "/repos/{owner}/{repo}/releases/{n}/assets?name";
    // Where nothing that answers for GitHub is named, nothing is GitHub's.
    for address in [
        "garbage://api.github.com/",
        "https://api.github.com:port/",
        "/",
    ] {
        let answer = desk.captured("not-found").saying(api, address);
        desk.gh.answers_only(&answer);
        run(&mut desk.shim(&["api", "it"]));
        assert_eq!(desk.records(), [Value::Null; 0], "{address}");
    }
    for (host, path, recorded) in [
        (
            "api.github.com",
            "/repos/acme/alpha/nope",
            Some((nope, true)),
        ),
        (
            "uploads.github.com",
            "/repos/acme/alpha/releases/12/assets?name=a.zip",
            Some((released, true)),
        ),
        (
            "api.acme.ghe.com",
            "/repos/acme/alpha/nope",
            Some((nope, false)),
        ),
        (
            "github.acme.test",
            "/api/v3/repos/acme/alpha/nope",
            Some((nope, false)),
        ),
        (
            "github.acme.test",
            "/api/uploads/repos/acme/alpha/releases/12/assets?name=a.zip",
            Some((released, false)),
        ),
        (
            "github.acme.test",
            "/api/graphql",
            Some(("/graphql", false)),
        ),
        ("storage.acme.test", "/repos/acme/alpha/nope", None),
        ("github.com", "/login/device/code", None),
    ] {
        desk.gh.answers_only(&at(host, path));
        run(&mut desk.shim(&["api", "it"]));
        // Only github.com's own API spends the quota of the token `gh` holds for it.
        let held = json!({"fingerprint": fingerprint(HELD), "type": "oauth"});
        let seen: Vec<(Value, Value)> = desk
            .records()
            .iter()
            .map(|record| (record["route"].clone(), record["credential"].clone()))
            .collect();
        let expected: Vec<(Value, Value)> = recorded
            .iter()
            .map(|(route, ours)| {
                (
                    (*route).into(),
                    if *ours { held.clone() } else { Value::Null },
                )
            })
            .collect();
        assert_eq!(seen, expected, "{host}{path}");
        desk.forgets();
    }
}

#[test]
fn a_refusal_is_told_from_a_rate_limit_by_what_github_said_with_it() {
    let desk = Desk::new();
    desk.installs_the_shim();
    let refused = || desk.captured("refused-at-an-exhausted-window");
    let body = |message: &str| json!({ "message": message }).to_string();
    let left = ("X-Ratelimit-Remaining: 0", "X-Ratelimit-Remaining: 3");
    let status = |code: &str| refused().saying("HTTP/2.0 403 Forbidden", code);
    // A burst prints another request's lines among this one's body.
    let interleaved = desk
        .captured("graphql")
        .answering(SECONDARY)
        .saying("\"errors\": [", "\"errors\": [\n{\n  \"data\": {");
    let cases = [
        (
            "no reason at all for a 429",
            status("HTTP/2.0 429 Too Many Requests")
                .saying(left.0, left.1)
                .answering("{}"),
            "rate-limited",
            Value::Null,
        ),
        (
            "something else, on a window's last request",
            refused().answering(&body("Resource not accessible by integration")),
            "refused",
            Value::Null,
        ),
        (
            "a wait, and no reason",
            refused()
                .saying(left.0, left.1)
                .saying("< X-Xss", "< Retry-After: 30\n< X-Xss")
                .answering("{}"),
            "rate-limited",
            "secondary".into(),
        ),
        (
            "abuse, as it was once called",
            refused()
                .saying(left.0, left.1)
                .answering(&body("You have triggered an abuse detection mechanism.")),
            "rate-limited",
            "secondary".into(),
        ),
        (
            "the limit by name alone",
            refused()
                .saying(left.0, left.1)
                .answering(&body("API rate limit exceeded")),
            "rate-limited",
            "primary".into(),
        ),
        (
            "an error within a burst",
            interleaved,
            "rate-limited",
            "secondary".into(),
        ),
    ];
    for (what, answer, outcome, kind) in cases {
        desk.gh.answers_only(&answer);
        run(&mut desk.shim(&["api", "it"]));
        let records = desk.records();
        assert_eq!(records.len(), 1, "{what}");
        assert_eq!(records[0]["outcome"], outcome, "{what}");
        assert_eq!(records[0]["rate_limit_kind"], kind, "{what}");
        desk.forgets();
    }
}

#[test]
fn a_refusal_github_sends_as_a_200_is_reported_among_the_refusals_by_its_kind() {
    let desk = Desk::new();
    desk.installs_the_shim();
    let named = |exchange: &&(&str, Vec<&str>, Answer, Vec<Value>)| {
        exchange.0.ends_with("sent as HTTP 200") || exchange.0 == "a GraphQL request"
    };
    let exchanges = exchanges(&desk);
    let asked: Vec<_> = exchanges.iter().filter(named).collect();
    assert_eq!(asked.len(), 3);
    for (_, arguments, answer, _) in &asked {
        desk.gh.answers(&distinct(arguments), answer);
        run(&mut desk.shim(arguments));
    }
    // The stand-in's token is one an account lookup would be due for, which nothing here
    // answers: the report is asked for without one to look up.
    let report = run(desk
        .onevcs()
        .args(["usage", "report", "--json"])
        .env("GITHUB_ACTIONS", "true"));
    assert!(report.status.success(), "{}", text(&report.stderr));
    let report: Value = serde_json::from_slice(&report.stdout).expect("JSON");
    let section = &report["windows"][0]["sections"][0];
    assert_eq!(section["resource"], "graphql", "{report:#}");
    assert_eq!(section["answered"]["calls"], 1);
    assert_eq!(section["recorded_spend"]["amount"], 1);
    let limited = &section["rate_limited"];
    for kind in ["primary", "secondary"] {
        assert_eq!(limited[kind]["calls"], 1, "{kind}: {limited:#}");
        assert_eq!(limited[kind]["spend"], 0, "{kind}: {limited:#}");
    }
    assert_eq!(limited["unspecified"]["calls"], 0, "{limited:#}");
    assert!(section["exhausted_at"].is_string(), "{section:#}");
}

fn credentials(desk: &Desk) -> Vec<Value> {
    desk.records()
        .iter()
        .map(|record| record["credential"].clone())
        .collect()
}

/// Holds every file of the store, and everything printed, to no token's value.
fn holds_no_token(desk: &Desk, tokens: &[&str], printed: &[Output]) {
    let mut directories = vec![desk.path("home")];
    let mut files = 0;
    while let Some(directory) = directories.pop() {
        for entry in std::fs::read_dir(directory).expect("a directory of the store") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                directories.push(path);
                continue;
            }
            files += 1;
            let kept = std::fs::read(&path).expect("a file of the store");
            let kept = String::from_utf8_lossy(&kept);
            assert!(
                tokens.iter().all(|token| !kept.contains(token)),
                "{}",
                path.display()
            );
        }
    }
    assert!(files > 0, "there is a store to search");
    for output in printed {
        let said = [output.stdout.clone(), output.stderr.clone()].concat();
        let said = String::from_utf8_lossy(&said);
        assert!(tokens.iter().all(|token| !said.contains(token)), "{said}");
    }
}

#[test]
fn a_request_s_token_is_recorded_by_its_fingerprint_and_kind_and_never_itself() {
    let desk = Desk::new();
    desk.installs_the_shim();
    desk.gh
        .answers("", &desk.captured("rate-limit").with("stdout", "{}\n"));
    let mut printed = Vec::new();
    let tokens = [
        ("ghp_stand-in", "classic-pat"),
        ("github_pat_stand-in", "fine-grained-pat"),
        ("gho_stand-in", "oauth"),
        ("ghu_stand-in", "user-to-server"),
        ("ghs_stand-in", "installation"),
        ("0123456789abcdef", "unknown"),
    ];
    for (token, kind) in tokens {
        for name in ["GH_TOKEN", "GITHUB_TOKEN"] {
            printed.push(run(desk.shim(&["api", "rate_limit"]).env(name, token)));
            let expected = json!({"fingerprint": fingerprint(token), "type": kind});
            assert_eq!(credentials(&desk), [expected], "{name}={token}");
            desk.forgets();
        }
    }
    // As `gh` reads them: the first over the second, and one that is empty not at all.
    for (first, sent) in [("ghp_stand-in", "ghp_stand-in"), ("", "gho_stand-in")] {
        run(desk
            .shim(&["api", "rate_limit"])
            .env("GH_TOKEN", first)
            .env("GITHUB_TOKEN", "gho_stand-in"));
        assert_eq!(credentials(&desk)[0]["fingerprint"], fingerprint(sent));
        desk.forgets();
    }
    assert!(!desk
        .gh
        .calls()
        .contains(&"auth token --hostname github.com".to_owned()));

    // A header of the caller's own is sent instead, and what it holds is not looked at.
    let forms = header_forms::GIVES_THE_HEADER.into_iter();
    for given in forms.chain(header_forms::ONLY_READS_LIKE_ONE) {
        let arguments = [&["api", "rate_limit"], given].concat();
        printed.push(run(&mut desk.shim(&arguments)));
        assert_eq!(credentials(&desk), [Value::Null], "{given:?}");
        desk.forgets();
    }
    // What only reads like one is no header, and the token `gh` holds was sent.
    let held = json!({"fingerprint": fingerprint(HELD), "type": "oauth"});
    for given in header_forms::NAMES_NO_HEADER {
        let arguments = [&["api", "rate_limit"], given].concat();
        printed.push(run(&mut desk.shim(&arguments)));
        assert_eq!(credentials(&desk), std::slice::from_ref(&held), "{given:?}");
        desk.forgets();
    }
    let given: Vec<&str> = tokens.iter().map(|(token, _)| *token).collect();
    holds_no_token(
        &desk,
        &[&given[..], &[HELD, header_forms::GIVEN]].concat(),
        &printed,
    );
}

#[test]
fn a_request_sent_without_a_token_names_none_and_has_gh_asked_for_none() {
    let desk = Desk::new();
    desk.installs_the_shim();
    let authorized = desk.captured("rate-limit");
    let debug = authorized.debug();
    let header = debug
        .split_inclusive('\n')
        .find(|line| line.starts_with("> Authorization: "))
        .expect("the header gh sends its token in");
    desk.gh.answers_only(&authorized.saying(header, ""));
    for token in [None, Some("ghp_stand-in")] {
        run(desk
            .shim(&["api", "rate_limit"])
            .envs(token.map(|token| ("GH_TOKEN", token))));
        assert_eq!(credentials(&desk), [Value::Null], "{token:?}");
        desk.forgets();
    }
    assert_eq!(desk.gh.calls(), ["api rate_limit"; 2]);
}

#[test]
fn the_token_gh_holds_is_asked_for_once_until_its_configuration_changes() {
    let desk = Desk::new();
    desk.installs_the_shim();
    desk.gh
        .answers("", &desk.captured("rate-limit").with("stdout", "{}\n"));
    let configuration = desk.path("gh-config");
    std::fs::create_dir(&configuration).expect("gh's configuration");
    let hosts = configuration.join("hosts.yml");
    std::fs::write(&hosts, "github.com:\n    user: dana\n").expect("hosts.yml");
    let asked = || {
        let calls = desk.gh.calls();
        calls
            .iter()
            .filter(|call| call.starts_with("auth token"))
            .count()
    };
    let call = |expected: Value| {
        let output = run(desk
            .shim(&["api", "rate_limit"])
            .env("GH_CONFIG_DIR", &configuration));
        assert_eq!(credentials(&desk), [expected]);
        desk.forgets();
        output
    };
    let of = |token: &str, kind: &str| json!({"fingerprint": fingerprint(token), "type": kind});
    let mut printed = Vec::new();
    for _ in 0..3 {
        printed.push(call(of(HELD, "oauth")));
    }
    assert_eq!(asked(), 1);

    let next = "ghp_stand-in-signed-in-since";
    std::fs::write(desk.gh.file("token"), next).expect("the token it holds now");
    std::fs::write(&hosts, "github.com:\n    user: dana-again\n").expect("hosts.yml");
    for _ in 0..2 {
        printed.push(call(of(next, "classic-pat")));
    }
    assert_eq!(asked(), 2);

    // Signed out, it has none to answer with, which is remembered as any answer is.
    std::fs::remove_file(desk.gh.file("token")).expect("no token");
    std::fs::write(&hosts, "{}\n").expect("hosts.yml");
    for _ in 0..2 {
        printed.push(call(Value::Null));
    }
    assert_eq!(asked(), 3);

    // What was kept and cannot be read is asked for again.
    for kept in std::fs::read_dir(desk.store().join("credential")).expect("what is kept") {
        std::fs::write(kept.expect("a file").path(), "{").expect("a damaged file");
    }
    printed.push(call(Value::Null));
    assert_eq!(asked(), 4);

    // So is what another version wrote, whatever it says.
    for kept in std::fs::read_dir(desk.store().join("credential")).expect("what is kept") {
        let kept = kept.expect("a file").path();
        let text = std::fs::read_to_string(&kept).expect("what is kept");
        let mut answer: Value = serde_json::from_str(&text).expect("JSON");
        let version = answer["schema_version"].as_u64().expect("a version");
        answer["schema_version"] = (version + 1).into();
        answer["credential"] = of(HELD, "oauth");
        std::fs::write(&kept, answer.to_string()).expect("another version's");
    }
    printed.push(call(Value::Null));
    assert_eq!(asked(), 5);
    holds_no_token(&desk, &[HELD, next], &printed);
}

#[test]
fn a_store_that_takes_no_record_is_never_heard_of_by_a_caller() {
    use std::os::unix::fs::PermissionsExt as _;

    let desk = Desk::new();
    desk.installs_the_shim();
    desk.gh.answers(
        "rate_limit",
        &desk.captured("rate-limit").with("stdout", "{}\n"),
    );
    let refused = desk
        .captured("not-found")
        .with("said", "gh: Not Found (HTTP 404)\n")
        .with("status", "1");
    desk.gh.answers("nope", &refused);
    let calls: [&[&str]; 2] = [&["api", "rate_limit"], &["api", "repos/acme/alpha/nope"]];
    let recorded: Vec<Output> = calls.iter().map(|call| run(&mut desk.shim(call))).collect();
    assert_eq!(desk.records().len(), 2);
    assert!(recorded[0].status.success() && recorded[1].status.code() == Some(1));

    let read_only = desk.path("read-only");
    std::fs::create_dir(&read_only).expect("a store's root");
    std::fs::set_permissions(&read_only, std::fs::Permissions::from_mode(0o555)).expect("its mode");
    let occupied = desk.path("occupied");
    std::fs::create_dir(&occupied).expect("a store's root");
    std::fs::write(occupied.join("records"), "not a directory").expect("a file");
    for root in [&read_only, &occupied] {
        for (call, recorded) in calls.iter().zip(&recorded) {
            let unrecorded = run(desk.shim(call).env(onevcs_usage::DIR_ENV, root));
            same(recorded, &unrecorded);
        }
    }
    assert_eq!(std::fs::read_dir(&read_only).expect("the root").count(), 0);
    let kept = std::fs::read_to_string(occupied.join("records")).expect("the file");
    assert_eq!(kept, "not a directory");
    assert_eq!(desk.records().len(), 2);
}

#[test]
fn the_shim_is_passed_by_a_path_to_the_real_gh_or_a_word_and_the_pass_through_takes_another() {
    let desk = Desk::new();
    desk.installs_the_shim();
    desk.gh.answers(
        "",
        &desk
            .captured("rate-limit")
            .with("stdout", "the first on PATH\n"),
    );
    run(&mut desk.past_the_shim(&["api", "rate_limit"]));
    let disabled = run(desk
        .shim(&["api", "rate_limit"])
        .env(onevcs_usage::DISABLE_ENV, "1"));
    assert_eq!(text(&disabled.stdout), "the first on PATH\n");
    assert_eq!(text(&disabled.stderr), "");
    assert_eq!(desk.gh.calls().len(), 2);
    assert!(!desk.store().exists(), "nothing was written");

    let other = StandIn::at(desk.path("other"));
    other.answers("", &desk.captured("rate-limit").with("stdout", "another\n"));
    let through = |real: &std::ffi::OsStr| {
        run(desk
            .onevcs()
            .args(["gh", "api", "rate_limit"])
            .stdin(Stdio::null())
            .env("ONEVCS_USAGE_REAL_GH", real))
    };
    assert_eq!(
        text(&through(other.program().as_os_str()).stdout),
        "another\n"
    );
    assert_eq!(desk.records().len(), 1);
    assert_eq!(text(&through("".as_ref()).stdout), "the first on PATH\n");

    // A name `PATH` would resolve to the shim, and the shim itself, would go round for ever.
    let itself = desk.shims().join("gh");
    for real in ["gh".as_ref(), itself.as_os_str()] {
        let refused = through(real);
        assert_eq!(refused.status.code(), Some(127), "{refused:?}");
        let said = text(&refused.stderr);
        assert!(
            said.contains("ONEVCS_USAGE_REAL_GH must be the absolute path"),
            "{said}"
        );
    }
    // As a shell answers a command it cannot find, naming what to do about it.
    let nowhere = run(desk
        .onevcs()
        .args(["gh", "--version"])
        .env("PATH", desk.shims()));
    assert_eq!(nowhere.status.code(), Some(127));
    let said = text(&nowhere.stderr);
    assert!(said.contains("no gh on PATH but the usage shim"), "{said}");
}
