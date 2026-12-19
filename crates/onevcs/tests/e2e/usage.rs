//! Recording: each GitHub request a `gh` makes is one record in the usage store, and whoever
//! asked `gh` for something is told exactly what it would have told them unrecorded.
//!
//! Each journey drives the built `onevcs`, as a verb that calls GitHub or behind the installed
//! shim, over a `gh` that prints the debug output real `gh` printed. What GitHub was sent is
//! read off that program's own log, never off the records alone.

// llmlint: ignore-file[e2e_not_mocked] `desk.rs` says in full what the one substituted program
// is and why; everything else these journeys run is real.

use std::process::{Output, Stdio};

use serde_json::{json, Value};
mod desk;

use desk::{fingerprint, run, text, Answer, Desk, StandIn, HELD};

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
fn exchanges(desk: &Desk) -> Vec<(&'static str, Vec<&'static str>, Answer, Vec<Value>)> {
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
fn distinct(arguments: &[&str]) -> String {
    arguments.join(" ")
}

#[cfg(unix)]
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

#[cfg(unix)]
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

#[cfg(unix)]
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

#[cfg(unix)]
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
    let header = "Authorization: token ghp_stand-in-of-the-caller";
    printed.push(run(&mut desk.shim(&["api", "rate_limit", "-H", header])));
    assert_eq!(credentials(&desk), [Value::Null]);
    let given: Vec<&str> = tokens.iter().map(|(token, _)| *token).collect();
    holds_no_token(
        &desk,
        &[&given[..], &[HELD, "ghp_stand-in-of-the-caller"]].concat(),
        &printed,
    );
}

#[cfg(unix)]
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
    holds_no_token(&desk, &[HELD, next], &printed);
}

#[test]
fn the_shim_stands_before_the_real_gh_and_leaves_as_it_came() {
    let desk = Desk::new();
    desk.gh.answers(
        "",
        &desk
            .captured("rate-limit")
            .with("stdout", "from the real gh\n"),
    );
    // Whatever a shell finds under the name `gh`, which on Windows is `gh.cmd`.
    let found = || {
        let mut shell = if cfg!(windows) {
            let mut shell = desk.command("cmd");
            shell.args(["/d", "/c", "gh api rate_limit"]);
            shell
        } else {
            let mut shell = desk.command("sh");
            shell.args(["-c", "gh api rate_limit"]);
            shell
        };
        let output = run(shell.stdin(Stdio::null()));
        assert_eq!(text(&output.stdout), "from the real gh\n", "{output:?}");
        assert!(output.status.success());
        desk.records().len()
    };
    let shim = |verb: &str| {
        run(desk
            .onevcs()
            .args(["usage", "shim", verb, "--dir"])
            .arg(desk.path("shim")))
    };
    let written = || {
        let mut names: Vec<String> = std::fs::read_dir(desk.path("shim"))
            .expect("the shim's directory")
            .map(|entry| {
                entry
                    .expect("an entry")
                    .file_name()
                    .into_string()
                    .expect("a name")
            })
            .collect();
        names.sort();
        names
    };
    let files: &[&str] = if cfg!(windows) {
        &["gh", "gh.cmd"]
    } else {
        &["gh"]
    };
    assert_eq!(found(), 0);

    // Twice, as an upgrade of onevcs is followed by: the second replaces its own.
    for _ in 0..2 {
        let installed = shim("install");
        assert!(installed.status.success(), "{installed:?}");
        let listed: Vec<String> = text(&installed.stdout).lines().map(str::to_owned).collect();
        let expected: Vec<String> = files
            .iter()
            .map(|name| desk.path("shim").join(name).display().to_string())
            .collect();
        assert_eq!(listed, expected);
        assert_eq!(written(), files);
    }
    assert_eq!(found(), 1, "one record for one call");

    let removed = shim("remove");
    assert!(removed.status.success(), "{removed:?}");
    assert_eq!(written(), [""; 0]);
    assert_eq!(found(), 1, "and none once it is gone");
    assert!(
        shim("remove").status.success(),
        "there is nothing left to delete"
    );

    // One somebody else wrote is neither replaced nor deleted, and nothing is left beside it.
    let theirs = desk.path("shim").join("gh");
    std::fs::write(&theirs, "#!/bin/sh\nexit 3\n").expect("somebody's gh");
    for verb in ["install", "remove"] {
        let refused = shim(verb);
        assert_eq!(refused.status.code(), Some(2), "{refused:?}");
        let said = text(&refused.stderr);
        assert!(said.contains(&theirs.display().to_string()), "{said}");
        assert!(said.contains("did not write"), "{said}");
        assert_eq!(written(), ["gh"]);
        let kept = std::fs::read_to_string(&theirs).expect("somebody's gh");
        assert_eq!(kept, "#!/bin/sh\nexit 3\n");
    }
}

#[test]
fn what_is_piped_to_the_shim_reaches_gh_whole_and_gh_s_answer_comes_back() {
    use std::io::Write as _;

    let desk = Desk::new();
    desk.installs_the_shim();
    // More than a pipe holds, with bytes that are no text.
    let piped: Vec<u8> = (0..300_000_u32).map(|at| (at % 251) as u8).collect();
    let answer = desk
        .captured("rest-query")
        .with("reads", piped.clone())
        .with("stdout", [b"merged\r\n".as_slice(), &[0xff, 0x00]].concat())
        .with("said", "gh: it is not mergeable\n")
        .with("status", "4");
    desk.gh.answers("--input -", &answer);
    let mut running = desk
        .shim(&["api", "repos/acme/alpha/merges", "--input", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the shim");
    let mut stdin = running.stdin.take().expect("its standard input");
    assert_eq!(
        desk.gh.requests(),
        [""; 0],
        "nothing is sent before its input ends"
    );
    stdin.write_all(&piped).expect("it is read");
    drop(stdin);
    let output = running.wait_with_output().expect("it ends");
    assert_eq!(text(&output.stderr), "gh: it is not mergeable\n");
    assert_eq!(
        output.stdout,
        [b"merged\r\n".as_slice(), &[0xff, 0x00]].concat()
    );
    assert_eq!(output.status.code(), Some(4));
    assert_eq!(desk.gh.requests().len(), 1);
    assert_eq!(desk.records().len(), 1);
}

#[cfg(unix)]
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
fn a_ci_job_s_requests_name_the_job_and_nobody_else_s_name_one() {
    let desk = Desk::new();
    desk.installs_the_shim();
    desk.gh.answers("", &desk.captured("rate-limit"));
    let job = [
        ("repository", "GITHUB_REPOSITORY", "acme/alpha"),
        ("workflow", "GITHUB_WORKFLOW", "CI"),
        ("job", "GITHUB_JOB", "gate"),
        ("run_id", "GITHUB_RUN_ID", "77"),
        ("run_attempt", "GITHUB_RUN_ATTEMPT", "2"),
        ("runner_os", "RUNNER_OS", "Linux"),
        ("instance", onevcs_usage::CI_INSTANCE_ENV, "c4242"),
    ];
    run(desk
        .shim(&["api", "rate_limit"])
        .env("GITHUB_ACTIONS", "true")
        .envs(job.iter().map(|(_, name, value)| (name, value))));
    run(&mut desk.shim(&["api", "rate_limit"]));
    let expected: serde_json::Map<String, Value> = job
        .iter()
        .map(|(key, _, value)| ((*key).to_owned(), (*value).into()))
        .collect();
    let records = desk.records();
    assert_eq!(records[0]["ci"], Value::Object(expected));
    assert_eq!(records[1]["ci"], Value::Null);
}

#[test]
fn a_request_names_the_session_it_was_made_from_and_the_labels_it_inherited() {
    let desk = Desk::new();
    desk.installs_the_shim();
    desk.gh.answers("", &desk.captured("rate-limit"));
    for name in [
        "CLAUDE_CODE_SESSION_ID",
        "CLAUDE_SESSION_ID",
        "CODEX_SESSION_ID",
    ] {
        let call = || {
            let mut call = desk.shim(&["api", "rate_limit"]);
            call.env(name, "session-of-the-harness");
            call
        };
        run(&mut call());
        run(call().env(onevcs_usage::MANAGER_SESSION_ENV, "the-manager-s"));
        let sessions: Vec<Value> = desk
            .records()
            .iter()
            .map(|r| r["manager_session"].clone())
            .collect();
        assert_eq!(
            sessions,
            ["session-of-the-harness", "the-manager-s"],
            "{name}"
        );
        desk.forgets();
    }
    let labels = json!({"onepipeline.run_id": "run-1", "onevcs.verb": "publish"});
    run(desk
        .shim(&["api", "rate_limit"])
        .env(onevcs_usage::LABELS_ENV, labels.to_string()));
    assert_eq!(desk.records()[0]["labels"], labels);
}

#[cfg(unix)]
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
    let itself = desk.path("shim").join("gh");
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
        .env("PATH", desk.path("shim")));
    assert_eq!(nowhere.status.code(), Some(127));
    let said = text(&nowhere.stderr);
    assert!(said.contains("no gh on PATH but the usage shim"), "{said}");
}

#[test]
fn what_follows_gh_is_gh_s_own_whatever_onevcs_would_make_of_it() {
    let desk = Desk::new();
    desk.gh.answers("", &Answer::default());
    for arguments in [
        &["--help"][..],
        &["--", "--version"],
        &["api", "--", "-x", "--json"],
        &[],
    ] {
        let ran = run(desk.onevcs().arg("gh").args(arguments).stdin(Stdio::null()));
        assert!(ran.status.success(), "{ran:?}");
        assert_eq!(text(&ran.stdout), "", "nothing of onevcs's own is printed");
    }
    let calls = desk.gh.calls();
    assert_eq!(calls, ["--help", "-- --version", "api -- -x --json", ""]);
    // What it reads of its own environment never stops a `gh`.
    let ran = run(desk
        .onevcs()
        .args(["gh", "--version"])
        .env("ONEVCS_GIT_TIMEOUT", "soon"));
    assert!(ran.status.success(), "{ran:?}");
}

#[cfg(unix)]
mod unix;
