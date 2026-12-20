//! `onevcs usage report`: where a window of GitHub quota went, answered by the built
//! binary over a store the real `record()` wrote and CI artifacts built from one.
//!
//! Every figure asserted here is asserted of `--json`, and `Desk::report` holds the human
//! rendering of the same question to the same figures. What a report *sent* is read off
//! the stand-in's own log of requests, never off the report alone.

// llmlint: ignore-file[e2e_not_mocked] GitHub is the boundary a report's few requests
// cross, and an offline, credential-free gate cannot reach it. What stands in for it is a
// program behind `ONEVCS_GH`, the seam the contract names for that, serving the artifact
// shape and headers GitHub itself answered (`tests/fixtures/usage-windows/`); the binary,
// the store, the archives, the registry and every lock are real.

use onevcs_usage::{CostBasis, RateLimitKind, RateLimitSource, Record, RUN_ID_LABEL};
use serde_json::{json, Value};

use crate::support::documented_usage;

mod compaction;
mod host;
mod reading;

use compaction::{clear_of_the_hour_s_end, files, gunzip, hour_of, until, Files};
#[cfg(target_os = "linux")]
use compaction::{contents, waits_for_a_lock, working_in, Held};
use host::{
    archive, archive_of, by, call, calls, climbing, core, graphql, gzip, job, keep, now, pat,
    permit, rate_limited, read_json, reading as limit, records_in, refused, stamp, token, tree,
    Artifact, Desk, HOUR, MACHINE,
};
use reading::{
    account, account_of, agree, credential, figures, fingerprints, groups, is_credential, list,
    row, rows, shape, sorted, strings, window,
};

const NOT_READ: &str = "spend not read here";

fn at(seconds: i64) -> time::OffsetDateTime {
    time::OffsetDateTime::from_unix_timestamp(seconds).expect("a time")
}

/// The keys of a stored object, sorted: JSON gives their order no meaning.
fn keys(stored: &Value) -> Vec<&String> {
    let mut keys: Vec<&String> = stored.as_object().expect("an object").keys().collect();
    keys.sort();
    keys
}

/// Holds `printed` to the `schema_version` the contract states for usage-`name`: a shape is
/// key paths alone, which a build writing another version would still match.
fn of_the_documented_version(printed: &Value, name: &str) {
    let version = &documented_usage(name)["schema_version"];
    assert!(version.is_u64(), "the contract versions usage-{name}");
    assert_eq!(&printed["schema_version"], version, "usage-{name}");
}

/// Total, spend and remainder, where the remainder is one figure.
fn exact(total: u64, spend: u64, remainder: u64) -> (u64, u64, u64, u64) {
    (total, spend, remainder, remainder)
}

/// What `desk` reports, held to what it says once every hour it read has been compressed.
fn reported(desk: &Desk, args: &[&str]) -> Value {
    let report = desk.report(args);
    desk.says_the_same_once_compacted(args, &report);
    report
}

#[test]
fn an_exhausted_window_is_divided_into_recorded_spend_by_caller_and_one_remainder() {
    let desk = Desk::new();
    let mine = pat("mine");
    let reset = now() - 2 * HOUR;
    let (begin, ran_out) = (reset - HOUR, reset - 1500);

    let mut spent = climbing(
        mine,
        3000,
        (begin + 60, ran_out),
        &core(5000, reset),
        |n, record| {
            match n {
                1000..=1999 => by(record, "onevcs-gh", "claude"),
                2000..=2199 => by(record, "onetaskgraph", "onepipeline"),
                _ => {}
            }
            match n {
                5 => {
                    record.ambiguous = true;
                    record.rate_limit = Some(limit("core", 5200, 5100, reset));
                }
                1500 => refused(record),
                // Longer than the bound `record()` cuts it to.
                20..=21 => record.tool_version = "0".repeat(40),
                _ => {}
            }
        },
    );
    let last_read = spent.last().expect("a call").at;
    spent.extend(calls(mine, 60, (begin + 90, ran_out), |_, record| {
        by(record, "onetaskgraph", "onepipeline");
        record.route = "/rate_limit".to_owned();
        record.repository = None;
        record.cost.amount = 0;
        record.cost.basis = CostBasis::Uncharged;
        let mut said = core(1432, reset);
        said.source = RateLimitSource::RateLimitEndpoint;
        record.rate_limit = Some(said);
    }));
    let mut cached = call(mine, at(begin + 100));
    by(&mut cached, "onevcs-gh", "claude");
    cached.outcome = onevcs_usage::Outcome::Cached;
    cached.cost.amount = 0;
    cached.cost.basis = CostBasis::NotRun;
    spent.push(cached);
    spent.extend(calls(mine, 600, (ran_out + 10, reset - 60), |n, record| {
        if n >= 300 {
            by(record, "onevcs-gh", "claude");
        }
        let kind = if n < 450 {
            RateLimitKind::Primary
        } else {
            RateLimitKind::Secondary
        };
        rate_limited(record, kind);
    }));
    let labelled: Vec<Record> = spent.drain(10..13).collect();
    desk.keep(&spent);
    // More labels than one record's line has room for.
    let many: std::collections::BTreeMap<String, String> = (0..30)
        .map(|n| (format!("label-{n}"), "v".repeat(250)))
        .collect();
    let many = serde_json::to_string(&many).expect("labels");
    let env = [(onevcs_usage::LABELS_ENV, many.as_str())];
    keep(&desk.store(), &env, &labelled);

    let args = ["--window", "last-exhausted", "--by", "tool,caller"];
    let report = reported(&desk, &args);
    let window = window(&report);
    assert_eq!(window["reset"], reset);
    assert!(window["exhausted_at"].is_string());
    let section = credential(window, mine);
    assert_eq!(figures(section), exact(5000, 3000, 2000));
    assert_eq!(section["total"]["uncertain"], false);
    let read_at = section["total"]["read_at"].as_str().expect("a time");
    let read_at =
        time::OffsetDateTime::parse(read_at, &time::format_description::well_known::Rfc3339)
            .expect("the time of the call that carried it");
    assert!((read_at - last_read).abs() < time::Duration::seconds(1));
    let label = section["remainder"]["is"].as_str().expect("a label");
    assert!(label.starts_with(NOT_READ), "{label}");
    let pair = |tool: &str, caller: &str| vec![tool.to_owned(), caller.to_owned()];
    let dimensions = ["tool", "caller"];
    assert_eq!(
        groups(&section["answered"], &dimensions),
        [
            (pair("onevcs", "onepipeline"), 1800, 1800),
            (pair("onevcs-gh", "claude"), 1000, 1000),
            (pair("onetaskgraph", "onepipeline"), 260, 200),
        ]
    );
    let after = &section["rate_limited"];
    assert_eq!(after["calls"], 600);
    assert_eq!(
        groups(&after["primary"], &dimensions),
        [
            (pair("onevcs", "onepipeline"), 300, 0),
            (pair("onevcs-gh", "claude"), 150, 0),
        ]
    );
    assert_eq!(
        groups(&after["secondary"], &dimensions),
        [(pair("onevcs-gh", "claude"), 150, 0)]
    );
    assert_eq!(section["rate_limit_endpoint"]["label"], "GET /rate_limit");
    assert_eq!(section["rate_limit_endpoint"]["used"], 1432);
    assert_eq!(section["labels_truncated"], 3);
    assert_eq!(section["fields_truncated"], 2);
    let human = desk.human(&args);
    let shown = human.split_whitespace().collect::<Vec<_>>().join(" ");
    for line in [
        "onevcs onepipeline 1,800 58.8% 1,800",
        "onevcs-gh claude 1,000 32.7% 1,000",
        "onetaskgraph onepipeline 260 8.5% 200",
        "Refused for a rate limit, primary limit: 450",
        "onevcs onepipeline 300 66.7%",
        "Refused for a rate limit, secondary limit: 150",
        "truncated 3 records with labels cut, 2 with fields cut",
    ] {
        assert!(shown.contains(line), "{line} in {human}");
    }
    assert_eq!(
        desk.served(),
        [""; 0],
        "no token is readable, so nothing is asked"
    );
}

/// A `core` window 1,200 spent, 1,000 of it by this machine's calls.
fn a_live_window(desk: &Desk) -> host::Token {
    let mine = pat("mine");
    let now = now();
    let reset = now + 1800;
    let top = core(1200, reset);
    let written = |n: usize, label: Option<&str>, session: Option<&str>, records: &[Record]| {
        assert_eq!(records.len(), n);
        let mut env = Vec::new();
        env.extend(label.map(|label| (onevcs_usage::LABELS_ENV, label)));
        env.extend(session.map(|session| (onevcs_usage::MANAGER_SESSION_ENV, session)));
        keep(&desk.store(), &env, records);
    };
    let mut first = climbing(mine, 700, (now - 900, now - 60), &top, |n, record| {
        record.route = "/repos/{owner}/{repo}/pulls?head&state".to_owned();
        if n % 7 >= 4 {
            record.repository = Some("acme/beta".to_owned());
        }
        if n % 14 == 3 {
            refused(record);
        }
    });
    let own = first.split_off(450);
    let of_a_run = json!({"onevcs.branch": "feat/a", RUN_ID_LABEL: "run-a"}).to_string();
    written(450, Some(&of_a_run), Some("mgr-a"), &first);
    let of_itself = r#"{"onevcs.branch":"feat/a"}"#;
    written(250, Some(of_itself), Some("mgr-a"), &own);
    let mut second = climbing(
        mine,
        300,
        (now - 900, now - 70),
        &core(1100, reset),
        |n, record| {
            by(record, "onevcs-gh", "bash");
            record.route = "/repos/{owner}/{repo}/issues/{n}".to_owned();
            record.repository = Some("acme/beta".to_owned());
            if n % 15 == 0 {
                refused(record);
            }
        },
    );
    let of_nobody = second.split_off(200);
    written(200, None, Some("mgr-b"), &second);
    written(100, None, None, &of_nobody);
    mine
}

#[test]
fn a_live_window_keeps_its_figures_however_its_calls_are_grouped() {
    let desk = Desk::new();
    let mine = a_live_window(&desk);
    let grouped = |by: &str| {
        let report = desk.report(&["--window", "current", "--by", by]);
        let section = credential(window(&report), mine).clone();
        assert_eq!(figures(&section), exact(1200, 1000, 200), "--by {by}");
        assert_eq!(section["answered"]["calls"], 1000);
        assert_eq!(section["rate_limited"]["calls"], 0);
        // Its hours are compressed only once it is no longer the live one.
        let named = section["reset"].to_string();
        let asked = ["--window", &named, "--by", by];
        reported(&desk, &asked);
        section["answered"].clone()
    };
    let pair = |tool: &str, caller: &str| vec![tool.to_owned(), caller.to_owned()];
    assert_eq!(
        groups(&grouped("tool,caller"), &["tool", "caller"]),
        [
            (pair("onevcs", "onepipeline"), 700, 700),
            (pair("onevcs-gh", "bash"), 300, 300),
        ]
    );
    assert_eq!(
        rows(&grouped("route"), "route"),
        [
            row("/repos/{owner}/{repo}/pulls?head&state", 700),
            row("/repos/{owner}/{repo}/issues/{n}", 300),
        ]
    );
    let label = "label:onevcs.branch";
    assert_eq!(
        rows(&grouped(label), label),
        [row("feat/a", 700), (Value::Null, 300)]
    );
    assert_eq!(
        rows(&grouped("repository"), "repository"),
        [row("acme/beta", 600), row("acme/alpha", 400)]
    );
    assert_eq!(
        rows(&grouped("outcome"), "outcome"),
        [row("answered", 930), row("refused", 70)]
    );
    let by_session = grouped("manager-session");
    assert_eq!(
        rows(&by_session, "manager-session"),
        [row("mgr-a", 700), row("mgr-b", 200), (Value::Null, 100)]
    );
    let sessions = list(&by_session["tables"][0]["rows"]);
    let shares: Vec<&Value> = sessions.iter().map(|session| &session["share"]).collect();
    assert_eq!(shares, [&json!(0.7), &json!(0.2), &json!(0.1)]);
    assert_eq!(sessions[0]["own"]["calls"], 250);
    assert_eq!(sessions[0]["runs"][0]["run_id"], "run-a");
    assert_eq!(sessions[0]["runs"][0]["calls"], 450);
    assert_eq!(list(&sessions[0]["runs"]).len(), 1);
    assert_eq!(sessions[1]["own"]["calls"], 200);
    assert_eq!(sessions[1]["runs"], json!([]));
    assert!(desk
        .human(&["--by", "manager-session"])
        .contains("no manager session"));
}

#[test]
fn a_reading_s_gaps_are_stated_rather_than_filled() {
    let desk = Desk::new();
    let mine = pat("mine");
    let base = now() - 20 * HOUR;

    // A GraphQL window, one of whose costs GitHub never reported.
    let points = base;
    let mut queried = calls(mine, 2, (points - 600, points - 60), |n, record| {
        if n == 0 {
            graphql(record, 51, CostBasis::Reported);
        } else {
            graphql(record, 1, CostBasis::LowerBound);
        }
    });
    queried[1].rate_limit = Some(limit("graphql", 5000, 300, points));
    desk.keep(&queried);
    let report = reported(
        &desk,
        &["--window", &points.to_string(), "--resource", "graphql"],
    );
    let section = &window(&report)["sections"][0];
    assert_eq!(section["resource"], "graphql");
    assert_eq!(figures(section), exact(300, 52, 248));
    assert_eq!(section["recorded_spend"]["at_least"], true);
    assert_eq!(section["remainder"]["at_most"], true);

    // Two tokens of one account, whose readings name resets two seconds apart, then one.
    let other = token("other", "fine-grained-pat");
    for who in [mine, other] {
        desk.knows(who, 7, "dana");
    }
    for (reset, apart) in [(base + 4 * HOUR, 2), (base + 8 * HOUR, 0)] {
        let span = (reset - 3000, reset - 100);
        desk.keep(&climbing(mine, 5, span, &core(900, reset), |_, _| {}));
        desk.keep(&climbing(
            other,
            5,
            span,
            &core(1300, reset + apart),
            |_, _| {},
        ));
        let report = reported(&desk, &["--window", &reset.to_string()]);
        let section = account(window(&report), "dana");
        assert_eq!(figures(section), exact(1300, 10, 1290));
        assert_eq!(fingerprints(section), sorted(&[mine, other]));
        assert_eq!(section["total"]["uncertain"], apart != 0);
        if apart != 0 {
            let sequences: Vec<(u64, Vec<String>)> = list(&section["total"]["sequences"])
                .iter()
                .map(|sequence| {
                    (
                        sequence["highest_used"].as_u64().expect("used"),
                        strings(&sequence["fingerprints"]),
                    )
                })
                .collect();
            assert_eq!(
                sequences,
                [
                    (900, vec![mine.fingerprint()]),
                    (1300, vec![other.fingerprint()]),
                ]
            );
        }
    }

    // `GET /rate_limit` alone names no total.
    let reset = base + 12 * HOUR;
    desk.keep(&calls(mine, 3, (reset - 900, reset - 60), |_, record| {
        record.route = "/rate_limit".to_owned();
        record.cost.amount = 0;
        record.cost.basis = CostBasis::Uncharged;
        let mut said = core(5000, reset);
        said.source = RateLimitSource::RateLimitEndpoint;
        record.rate_limit = Some(said);
    }));
    let report = reported(&desk, &["--window", &reset.to_string()]);
    let section = account(window(&report), "dana");
    assert_eq!(section["total"], Value::Null);
    assert_eq!(section["remainder"], Value::Null);
    assert_eq!(section["exhausted_at"], Value::Null);
    assert_eq!(section["rate_limit_endpoint"]["used"], 5000);
    let because = section["total_unknown_because"].as_str().expect("why");
    assert!(
        because.contains("none of its recorded calls carried"),
        "{because}"
    );

    // And a window nothing was recorded in names nobody.
    let empty = (base + 16 * HOUR).to_string();
    let report = reported(&desk, &["--window", &empty]);
    let window = window(&report);
    assert_eq!(window["sections"], json!([]));
    let nothing = &window["nothing_recorded"];
    assert_eq!(nothing["total"], Value::Null);
    assert_eq!(nothing["remainder"], Value::Null);
    let because = nothing["because"].as_str().expect("why");
    assert!(
        because.contains("this machine recorded no GitHub call"),
        "{because}"
    );
    let human = desk.human(&["--window", &empty]);
    assert!(human.contains("remainder         unknown"), "{human}");
}

#[test]
fn a_ci_job_s_calls_join_the_account_both_tokens_were_looked_up_to() {
    let reset = now() - 10 * HOUR;
    let span = (reset - 3000, reset - 300);
    let (mine, theirs) = (pat("mine"), pat("theirs"));
    let ci = job("acme/alpha", "build", "501");
    let desk_with = |known: &[host::Token]| {
        let desk = Desk::new();
        desk.keep(&climbing(mine, 1000, span, &core(2000, reset), |_, _| {}));
        let queries = (reset - 2900, reset - 400);
        let points = limit("graphql", 5000, 60, reset);
        desk.keep(&climbing(mine, 40, queries, &points, |_, record| {
            graphql(record, 1, CostBasis::Reported);
        }));
        for who in known {
            desk.knows(*who, 7, "dana");
        }
        let its = climbing(theirs, 150, span, &core(1900, reset), |_, _| {});
        let artifact = Artifact::of(11, &ci, its, reset - 200);
        desk.lists("acme/alpha", &[vec![artifact]]);
        desk
    };
    let reset = reset.to_string();
    let asked = |more: &[&'static str]| {
        let mut args = vec!["--window", &reset, "--ci", "acme/alpha"];
        args.extend(more);
        args.into_iter().map(str::to_owned).collect::<Vec<_>>()
    };
    let report_of = |desk: &Desk, more: &[&'static str]| {
        let args = asked(more);
        reported(desk, &args.iter().map(String::as_str).collect::<Vec<_>>())
    };

    let desk = desk_with(&[mine, theirs]);
    let report = report_of(&desk, &["--by", "ci"]);
    assert_eq!(list(&window(&report)["sections"]).len(), 2);
    let section = account(window(&report), "dana");
    assert_eq!(figures(section), exact(2000, 1150, 850));
    assert_eq!(fingerprints(section), sorted(&[mine, theirs]));
    let by_job = rows(&section["answered"], "ci");
    assert_eq!(by_job[0], (Value::Null, 1000));
    assert_eq!(by_job[1].1, 150);
    assert_eq!(by_job[1].0["job"], "build");
    assert_eq!(by_job[1].0["run_id"], "501");
    assert_eq!(report["sources"]["ci"]["jobs"][0]["job"]["job"], "build");
    let report = report_of(&desk, &["--by", "machine"]);
    assert_eq!(
        rows(&account(window(&report), "dana")["answered"], "machine"),
        [row(MACHINE, 1000), row("runner-build", 150)]
    );
    let report = report_of(&desk, &["--by", "kind"]);
    let rest = account(window(&report), "dana");
    assert_eq!(rows(&rest["answered"], "kind"), [row("rest", 1150)]);
    let graphql = account_of(window(&report), "dana", "graphql");
    assert_eq!(rows(&graphql["answered"], "kind"), [row("graphql", 40)]);
    assert_eq!(figures(graphql), exact(60, 40, 20));
    let report = report_of(&desk, &[]);
    for section in list(&window(&report)["sections"]) {
        let shown: Vec<&Value> = list(&section["answered"]["tables"])
            .iter()
            .map(|table| &table["dimension"])
            .collect();
        assert_eq!(shown, ["machine", "ci", "tool", "caller", "kind"]);
    }

    // Nobody has named the second token's account, so each remainder is a range.
    let desk = desk_with(&[mine]);
    let report = report_of(&desk, &["--by", "ci"]);
    let known = account(window(&report), "dana");
    assert_eq!(figures(known), (2000, 1000, 850, 1000));
    assert!(is_credential(&known["may_be_one_account_with"][0], theirs));
    let unknown = credential(window(&report), theirs);
    assert_eq!(figures(unknown), (1900, 150, 850, 1750));
    assert_eq!(unknown["may_be_one_account_with"][0]["login"], "dana");
    assert!(!report.to_string().contains("not estimable"));
}

/// The path GitHub is asked for a page of a repository's artifacts.
fn page(repository: &str, number: usize) -> String {
    let path = format!("repos/{repository}/actions/artifacts?per_page=100");
    match number {
        1 => path,
        number => format!("{path}&page={number}"),
    }
}

fn zip_of(repository: &str, id: u64) -> String {
    format!("repos/{repository}/actions/artifacts/{id}/zip")
}

/// What a report says it sent, held to what the stand-in served.
fn sent(report: &Value, served: &[String]) {
    assert_eq!(
        report["sources"]["requests"]["sent"],
        served.len(),
        "{served:?}"
    );
}

#[test]
fn ci_fetch_reads_only_the_pages_and_artifacts_a_window_needs_and_each_once() {
    let desk = Desk::new();
    let mine = pat("mine");
    let reset = now() - 8 * HOUR;
    let begin = reset - HOUR;
    let span = (begin + 600, reset - 600);
    desk.knows(mine, 7, "dana");
    desk.keep(&climbing(mine, 100, span, &core(2000, reset), |_, _| {}));
    let held = |id: u64, n: usize, span: (i64, i64), created: i64| {
        let ci = job("acme/alpha", &format!("job-{id}"), &id.to_string());
        Artifact::of(id, &ci, calls(mine, n, span, |_, _| {}), created)
    };
    let mut pages = vec![
        vec![
            held(90, 7, (reset - 500, reset + 5 * HOUR), reset + 6 * HOUR),
            Artifact::named(89, "screenshots", reset + 5 * HOUR),
            held(
                88,
                3,
                (reset + 2 * HOUR, reset + 3 * HOUR),
                reset + 4 * HOUR,
            ),
        ],
        vec![
            held(70, 20, span, reset + 60),
            held(69, 9, span, reset + 50).expired(),
        ],
        vec![
            held(60, 30, (begin - 900, begin + 900), begin + 1000),
            held(50, 4, (begin - 2000, begin - 1500), begin - 1000),
        ],
        vec![held(40, 4, (begin - 9000, begin - 8000), begin - 7900)],
    ];
    desk.lists("acme/alpha", &pages);

    let window_arg = reset.to_string();
    let asked = ["--window", &window_arg, "--ci", "acme/alpha", "--by", "ci"];
    let first = desk.json(&asked);
    let served = desk.served();
    assert_eq!(
        served,
        [
            page("acme/alpha", 1),
            page("acme/alpha", 2),
            page("acme/alpha", 3),
            zip_of("acme/alpha", 90),
            zip_of("acme/alpha", 70),
            zip_of("acme/alpha", 60),
        ]
    );
    sent(&first, &served);
    let section = account(window(&first), "dana");
    // Of each job only the calls made in the window: one of seven, twenty, half of thirty.
    let by_job: Vec<(String, u64)> = rows(&section["answered"], "ci")
        .into_iter()
        .map(|(job, calls)| (job["job"].as_str().unwrap_or("-").to_owned(), calls))
        .collect();
    let named = |name: &str, calls: u64| (name.to_owned(), calls);
    assert_eq!(
        by_job,
        [
            named("-", 100),
            named("job-70", 20),
            named("job-60", 15),
            named("job-90", 1),
        ]
    );
    assert_eq!(figures(section), exact(2000, 136, 1864));

    let cache = desk.store().join("ci-cache/acme/alpha");
    let listing = read_json(&cache.join("listing.json"));
    assert_eq!(
        keys(&listing),
        ["artifacts", "complete_from", "listed_at", "schema_version"]
    );
    let mut spelled = shape(&documented_usage("listing"));
    assert!(
        spelled.remove(".next_page"),
        "only a listing cut short has one"
    );
    assert_eq!(shape(&listing), spelled);
    of_the_documented_version(&listing, "listing");
    let complete = listing["complete_from"].as_str().expect("a time");
    assert!(complete <= stamp(begin).as_str(), "{complete}");
    let kept: Vec<&Value> = list(&listing["artifacts"])
        .iter()
        .map(|a| &a["id"])
        .collect();
    assert_eq!(kept, [90, 88, 70, 69, 60, 50]);
    assert_eq!(
        listing["artifacts"][0],
        json!({
            "id": 90,
            "name": pages[0][0].name,
            "created_at": stamp(pages[0][0].created),
            "expires_at": pages[0][0].expires.map(stamp),
        })
    );
    for (id, artifact) in [(90, &pages[0][0]), (70, &pages[1][0]), (60, &pages[2][0])] {
        let entry = cache.join(id.to_string());
        let says = read_json(&entry.join("artifact.json"));
        assert_eq!(shape(&says), shape(&documented_usage("artifact")));
        of_the_documented_version(&says, "artifact");
        assert_eq!(says["expires_at"], json!(artifact.expires.map(stamp)));
        assert!(!tree(&entry.join("records")).is_empty());
    }
    assert!(
        !cache.join("69").exists(),
        "an expired artifact is not asked for"
    );

    // Asked again, nothing is sent, and when the listing was taken is said.
    let again = desk.report(&asked);
    assert_eq!(desk.served(), [""; 0]);
    assert_eq!(window(&again), window(&first));
    let listed = &again["sources"]["ci"]["repositories"][0];
    assert_eq!(listed["kept"], true);
    assert_eq!(listed["listed_at"], listing["listed_at"]);
    let taken = format!(
        "kept listing, taken {}",
        listing["listed_at"].as_str().expect("a time")
    );
    let human = desk.human(&asked);
    assert!(human.contains(&taken), "{human}");
    assert!(
        human.contains("GitHub requests this report sent: 0 "),
        "{human}"
    );

    // A range beginning halfway through the window answers it whole, as naming it does.
    let half = format!("{}..{}", reset - 1800, reset - 700);
    let ranged = desk.report(&["--window", &half, "--ci", "acme/alpha", "--by", "ci"]);
    assert_eq!(list(&ranged["windows"]), [window(&first).clone()]);
    desk.served();

    // `--refresh` lists again and downloads only what is new.
    pages[0].insert(0, held(95, 11, span, reset + 7 * HOUR));
    desk.lists("acme/alpha", &pages);
    let refreshed: Vec<&str> = asked.iter().copied().chain(["--refresh"]).collect();
    let report = desk.json(&refreshed);
    let served = desk.served();
    assert_eq!(served, [page("acme/alpha", 1), zip_of("acme/alpha", 95)]);
    sent(&report, &served);
    assert_eq!(
        figures(account(window(&report), "dana")),
        exact(2000, 147, 1853)
    );

    // Without `--ci` no request is sent for any of it.
    let local = desk.report(&["--window", &window_arg]);
    assert_eq!(desk.served(), [""; 0]);
    assert_eq!(local["sources"]["ci"], Value::Null);
    assert_eq!(
        figures(account(window(&local), "dana")),
        exact(2000, 100, 1900)
    );
}

/// How many of `served` are listings, downloads and account lookups.
fn by_purpose(served: &[String]) -> Value {
    let downloads = served.iter().filter(|path| path.ends_with("/zip")).count();
    let lookups = served.iter().filter(|path| *path == "user").count();
    json!({
        "artifact_lists": served.len() - downloads - lookups,
        "artifact_downloads": downloads,
        "account_lookups": lookups,
    })
}

/// Keeps what two asks of one ended window sent for the `usage-report-ci-fetch-requests`
/// budget, which `tests/usage-workload/` reads and judges.
fn keep_telemetry(first: &[String], second: &[String]) {
    let records =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/budget-records");
    std::fs::create_dir_all(&records).expect("the budgets' records");
    let sent = json!({"asks": [by_purpose(first), by_purpose(second)]});
    std::fs::write(records.join("usage-ci-fetch.json"), format!("{sent}\n")).expect("a record");
}

#[test]
fn ci_fetch_of_the_last_exhausted_window_is_recorded_as_the_report_s_own_and_sent_once() {
    let desk = Desk::new();
    let (mine, theirs) = (pat("mine"), token("jobs", "installation"));
    desk.set("GH_TOKEN", &mine.value());
    desk.names(mine, 1, "dana");
    let reset = now() - 3 * HOUR;
    let span = (reset - 3000, reset - 300);
    desk.keep(&climbing(mine, 100, span, &core(5000, reset), |_, _| {}));

    // The busiest hour sized for: thirty repositories, twenty jobs, and beside their
    // artifacts ones that are gone, are somebody else's or hold another hour's calls.
    let mut expected = vec!["user".to_owned()];
    for at in 0..30_u64 {
        let repository = format!("acme/r{at:02}");
        desk.registers(&repository);
        let id = |kind: u64| 10 * at + kind;
        let held = |kind: u64, span: (i64, i64)| {
            let ci = job(&repository, "build", &id(kind).to_string());
            Artifact::of(
                id(kind),
                &ci,
                calls(theirs, 5, span, |_, _| {}),
                span.1 + 60,
            )
        };
        let listing = page(&repository, 1);
        let mut artifacts = vec![
            held(1, (reset + 600, reset + HOUR)),
            held(2, span).expired(),
            Artifact::named(id(3), "screenshots", reset - 100),
        ];
        expected.push(listing);
        if at < 20 {
            artifacts.push(held(4, span));
            expected.push(zip_of(&repository, id(4)));
        }
        desk.lists(&repository, &[artifacts]);
    }
    expected.sort();
    desk.shows_its_requests();
    desk.served();
    let before = desk.records().len();

    let asked = [
        "--window",
        "last-exhausted",
        "--ci",
        "registered",
        "--by",
        "ci",
    ];
    let first = desk.json(&asked);
    let served = desk.served();
    sent(&first, &served);
    assert_eq!(
        by_purpose(&served),
        json!({
            "artifact_lists": 30, "artifact_downloads": 20, "account_lookups": 1,
        })
    );
    let mut asked_for = served.clone();
    asked_for.sort();
    assert_eq!(asked_for, expected);
    let jobs = credential(window(&first), theirs);
    assert_eq!(jobs["answered"]["calls"], 20 * 5);
    assert_eq!(
        figures(account(window(&first), "dana")),
        exact(5000, 100, 4900)
    );

    // Each is one record of the report's own, and the storage a download ends at is none.
    let records = desk.records();
    let mut recorded: Vec<String> = records[before..]
        .iter()
        .map(|record| {
            assert_eq!(record.tool, "onevcs");
            assert_eq!(record.caller, "onevcs");
            assert_eq!(record.labels["onevcs.verb"], "usage report");
            let used = record.credential.as_ref().expect("a credential");
            assert_eq!(used.fingerprint.as_str(), mine.fingerprint());
            let path = record.route.trim_start_matches('/');
            match &record.repository {
                Some(repository) => path.replace("{owner}/{repo}", repository),
                None => path.to_owned(),
            }
        })
        .collect();
    recorded.sort();
    let mut routes: Vec<String> = served
        .iter()
        .map(|path| match path.split_once("/artifacts/") {
            Some((before, _)) => format!("{before}/artifacts/{{n}}/zip"),
            None => path.replace("=100", ""),
        })
        .collect();
    routes.sort();
    assert_eq!(recorded, routes);

    // Asked again, and asked without `--ci`, GitHub is sent nothing and nothing is recorded.
    let again = desk.json(&asked);
    let served_again = desk.served();
    assert_eq!(served_again, [""; 0]);
    sent(&again, &served_again);
    assert_eq!(window(&again), window(&first));
    desk.json(&["--window", "last-exhausted"]);
    assert_eq!(desk.served(), [""; 0]);
    assert_eq!(desk.records().len(), records.len());
    desk.holds_no_token();
    keep_telemetry(&served, &served_again);
}

#[test]
fn ci_fetch_lists_a_live_window_each_time_and_downloads_a_job_once() {
    let desk = Desk::new();
    let mine = pat("mine");
    let reset = now() + 1800;
    desk.knows(mine, 7, "dana");
    let span = (now() - 900, now() - 60);
    desk.keep(&climbing(mine, 10, span, &core(500, reset), |_, _| {}));
    let ci = job("acme/alpha", "build", "7");
    let records = climbing(mine, 5, span, &core(400, reset), |_, _| {});
    let old = Artifact::named(3, "old", now() - 5 * HOUR);
    let held = Artifact::of(4, &ci, records, now() - 30);
    desk.lists("acme/alpha", &[vec![held, old]]);
    for expected in [
        vec![page("acme/alpha", 1), zip_of("acme/alpha", 4)],
        vec![page("acme/alpha", 1)],
    ] {
        let report = desk.json(&["--ci", "acme/alpha"]);
        let served = desk.served();
        assert_eq!(served, expected);
        sent(&report, &served);
        let section = account(window(&report), "dana");
        assert_eq!(figures(section), exact(500, 15, 485));
    }
}

#[test]
fn ci_fetch_names_what_github_would_not_give_and_answers_without_it() {
    let desk = Desk::new();
    let mine = pat("mine");
    let reset = now() - 5 * HOUR;
    let span = (reset - 3000, reset - 300);
    desk.keep(&climbing(mine, 10, span, &core(500, reset), |_, _| {}));
    let name = |run: &str| Artifact::job_name(run, "build", span);
    let created = reset - 200;
    // An archive whose entries climb out of the cache, one that is no archive, one GitHub
    // refuses, one whose name says nothing of when its calls were made, and an archive
    // whose entries name no day or hour a store has.
    let climbing_out = archive("records/../../../../escaped.jsonl", b"");
    let of_no_day = archive("records/2026-99-99/25.jsonl", b"");
    desk.lists(
        "acme/alpha",
        &[vec![
            Artifact::named(1, &name("1"), created).holding(&climbing_out),
            Artifact::named(2, &name("2"), created).holding(b"no archive"),
            Artifact::named(3, &name("3"), created),
            Artifact::named(4, "github-usage-soon", created),
            Artifact::named(5, &name("5"), created).holding(&of_no_day),
        ]],
    );
    desk.refuses(&zip_of("acme/alpha", 3), 410, "", "Artifact has expired");
    desk.refuses(&page("acme/gone", 1), 404, "", "Not Found");
    let window_arg = reset.to_string();
    let asked = [
        "--window",
        &window_arg,
        "--ci",
        "acme/alpha,acme/gone,Acme/Alpha",
    ];
    let report = desk.report(&asked);
    assert_eq!(
        figures(credential(window(&report), mine)),
        exact(500, 10, 490)
    );
    let ci = &report["sources"]["ci"];
    let missed: Vec<(&Value, &str)> = list(&ci["not_downloaded"])
        .iter()
        .map(|job| (&job["artifact"], job["because"].as_str().expect("why")))
        .collect();
    assert_eq!(missed.len(), 5, "{missed:#?}");
    for (at, why) in [
        "it holds no record file",
        "does not say when its calls were made",
        "the download was refused",
        "not an archive of usage records",
        "it holds no record file",
    ]
    .iter()
    .enumerate()
    {
        assert!(missed[at].1.contains(why), "{why}: {missed:#?}");
    }
    assert_eq!(ci["not_listed"][0]["repository"], "acme/gone");
    let because = ci["not_listed"][0]["because"].as_str().expect("why");
    assert!(because.contains("HTTP 404: Not Found"), "{because}");
    assert!(tree(desk.path())
        .iter()
        .all(|file| !file.ends_with("escaped.jsonl")));
    let human = desk.human(&asked);
    assert!(
        human.contains("acme/gone · not listed to the end"),
        "{human}"
    );
    assert!(
        human.contains("acme/alpha · not downloaded: github-usage-soon"),
        "{human}"
    );

    // A refusal that says nothing this build reads is named by its status.
    let silent = "HTTP/2.0 451 Unavailable\r\n\r\n<html></html>";
    desk.prints(&page("acme/silent", 1), silent);
    let report = desk.json(&["--window", &window_arg, "--ci", "acme/silent"]);
    let because = &report["sources"]["ci"]["not_listed"][0]["because"];
    let because = because.as_str().expect("why");
    assert!(because.contains("GitHub answered HTTP 451"), "{because}");

    // A rate limit stops the fetch rather than being met once per repository.
    desk.served();
    let limited = "X-Ratelimit-Limit: 5000\r\nX-Ratelimit-Remaining: 0\r\n";
    desk.refuses(
        &page("acme/one", 1),
        403,
        limited,
        "API rate limit exceeded",
    );
    let args = ["--window", &window_arg, "--ci", "acme/one,acme/two"];
    let report = desk.json(&args);
    assert_eq!(desk.served(), [page("acme/one", 1)]);
    let unlisted = list(&report["sources"]["ci"]["not_listed"]);
    assert_eq!(unlisted.len(), 2);
    let because = unlisted[1]["because"].as_str().expect("why");
    assert!(because.contains("rate limit"), "{because}");
}

#[test]
fn each_account_s_window_holds_only_its_own_tokens_however_jobs_mix_them() {
    let desk = Desk::new();
    let first = now() - 6 * HOUR;
    let second = first + 600;
    let mine = [pat("one-classic"), pat("two-classic")];
    let fine = [
        token("one-fine", "fine-grained-pat"),
        token("two-fine", "fine-grained-pat"),
    ];
    for (who, id, login) in [
        (mine[0], 1, "dana"),
        (fine[0], 1, "dana"),
        (mine[1], 2, "robin"),
        (fine[1], 2, "robin"),
    ] {
        desk.knows(who, id, login);
    }
    let third = pat("third");
    let runner = token("runner", "installation");
    let span = (first - 2800, first - 400);
    let smaller = limit("core", 2000, 2000, second);
    desk.keep(&climbing(
        mine[0],
        2850,
        span,
        &core(5000, first),
        |_, _| {},
    ));
    desk.keep(&climbing(mine[1], 400, span, &smaller, |_, _| {}));
    desk.keep(&calls(third, 40, span, |_, record| refused(record)));

    let mut mixed = climbing(fine[0], 150, span, &core(4900, first), |_, _| {});
    let installed = limit("core", 1000, 120, first - 300);
    mixed.extend(climbing(runner, 120, span, &installed, |_, _| {}));
    mixed.sort_by_key(|record| record.at);
    let of_second = limit("core", 2000, 1900, second);
    let alone = climbing(fine[1], 200, span, &of_second, |_, _| {});
    desk.lists(
        "acme/alpha",
        &[vec![
            Artifact::of(2, &job("acme/alpha", "deploy", "2"), alone, first - 100),
            Artifact::of(1, &job("acme/alpha", "test", "1"), mixed, first - 200),
        ]],
    );

    let report = reported(
        &desk,
        &["--window", &first.to_string(), "--ci", "acme/alpha"],
    );
    let window_one = window(&report);
    let section = account(window_one, "dana");
    assert_eq!(figures(section), exact(5000, 3000, 2000));
    assert_eq!(section["total"]["uncertain"], false);
    assert_eq!(fingerprints(section), sorted(&[mine[0], fine[0]]));
    let runner_s = list(&window_one["other_windows"])
        .iter()
        .find(|other| is_credential(&other["owner"], runner))
        .expect("the job token's own window");
    assert_eq!(runner_s["calls"], 120);
    assert_eq!(runner_s["highest_used"], 120);
    assert!(runner_s.get("remainder").is_none());
    let unread = credential(window_one, third);
    assert_eq!(unread["answered"]["calls"], 40);
    assert_eq!(unread["total"], Value::Null);
    assert_eq!(unread["remainder"], Value::Null);

    let report = reported(
        &desk,
        &["--window", &second.to_string(), "--ci", "acme/alpha"],
    );
    let section = account(window(&report), "robin");
    assert_eq!(figures(section), exact(2000, 600, 1400));
    assert_eq!(fingerprints(section), sorted(&[mine[1], fine[1]]));
}

/// `GET /user` requests among what the stand-in served.
fn lookups(desk: &Desk) -> usize {
    desk.served().iter().filter(|path| *path == "user").count()
}

#[test]
fn a_token_s_account_is_asked_once_and_an_unknown_one_turns_remainders_into_ranges() {
    let reset = now() - 3 * HOUR;
    let span = (reset - 3000, reset - 300);
    let [a, b, c, d] = ["a", "b", "c", "d"].map(pat);
    let desk = Desk::new();
    let spend = |who, n, top| desk.keep(&climbing(who, n, span, &core(top, reset), |_, _| {}));
    spend(a, 700, 1300);
    spend(b, 300, 1100);
    spend(c, 500, 900);
    spend(d, 100, 350);
    let runner = token("runner", "installation");
    spend(runner, 20, 20);
    desk.names(a, 1, "dana");
    desk.names(b, 1, "dana");
    desk.names(c, 2, "robin");
    desk.set("GH_TOKEN", &a.value());
    desk.set("GITHUB_TOKEN", &b.value());
    desk.signed_in("robin", c);

    let window_arg = reset.to_string();
    let asked = ["--window", window_arg.as_str()];
    let check = |report: &Value| {
        let window = window(report);
        let dana = account(window, "dana");
        assert_eq!(figures(dana), (1300, 1000, 200, 300));
        assert!(is_credential(&dana["may_be_one_account_with"][0], d));
        let robin = account(window, "robin");
        assert_eq!(figures(robin), (900, 500, 300, 400));
        assert!(is_credential(&robin["may_be_one_account_with"][0], d));
        let unknown = credential(window, d);
        assert_eq!(unknown["owner"]["account_unknown"], true);
        assert_eq!(figures(unknown), (350, 100, 200, 300));
        let either: Vec<&Value> = list(&unknown["may_be_one_account_with"])
            .iter()
            .map(|owner| &owner["login"])
            .collect();
        assert_eq!(either, ["dana", "robin"]);
        let job = credential(window, runner);
        assert_eq!(job["may_be_one_account_with"], json!([]));
        assert_eq!(figures(job), exact(20, 20, 0));
    };
    let report = desk.json(&asked);
    let served = desk.served();
    assert_eq!(served, ["user"; 3]);
    sent(&report, &served);
    check(&report);
    let kept = desk.owner(a);
    assert_eq!(
        keys(&kept),
        [
            "account",
            "attempts",
            "last_attempt_at",
            "schema_version",
            "state"
        ]
    );
    assert_eq!(shape(&kept), shape(&documented_usage("owner")));
    of_the_documented_version(&kept, "owner");
    assert_eq!(kept["state"], "known");
    assert_eq!(kept["account"], json!({"id": 1, "login": "dana"}));
    assert_eq!(kept["attempts"], 1);

    check(&desk.report(&asked));
    for name in ["GH_TOKEN", "GITHUB_TOKEN"] {
        desk.unset(name);
    }
    check(&desk.report(&asked));
    assert_eq!(lookups(&desk), 0, "a kept answer is never asked for again");
    desk.holds_no_token();
}

#[test]
fn every_remainder_is_exact_where_no_account_is_unknown_and_spans_two_unknowns_otherwise() {
    let reset = now() - 3 * HOUR;
    let span = (reset - 3000, reset - 300);
    let window_arg = reset.to_string();
    let asked = ["--window", window_arg.as_str()];
    let [a, c, e, f] = ["a", "c", "e", "f"].map(pat);

    let exactly = Desk::new();
    let spend = |desk: &Desk, who, n, top| {
        desk.keep(&climbing(who, n, span, &core(top, reset), |_, _| {}));
    };
    spend(&exactly, a, 1000, 1300);
    spend(&exactly, c, 500, 900);
    exactly.knows(a, 1, "dana");
    exactly.knows(c, 2, "robin");
    let report = exactly.report(&asked);
    assert_eq!(
        figures(account(window(&report), "dana")),
        exact(1300, 1000, 300)
    );
    assert_eq!(
        figures(account(window(&report), "robin")),
        exact(900, 500, 400)
    );

    let desk = Desk::new();
    spend(&desk, a, 1000, 1300);
    spend(&desk, e, 100, 350);
    spend(&desk, f, 100, 350);
    desk.knows(a, 1, "dana");
    let report = desk.report(&asked);
    let window = window(&report);
    let dana = account(window, "dana");
    assert_eq!(figures(dana), (1300, 1000, 100, 300));
    assert_eq!(list(&dana["may_be_one_account_with"]).len(), 2);
    for (who, other) in [(e, f), (f, e)] {
        let section = credential(window, who);
        assert_eq!(figures(section), (350, 100, 100, 250));
        let named = list(&section["may_be_one_account_with"]);
        assert_eq!(named.len(), 2);
        assert!(named.iter().any(|owner| owner["login"] == "dana"));
        assert!(named.iter().any(|owner| is_credential(owner, other)));
    }
}

#[test]
fn an_oauth_token_is_looked_up_and_joined_to_its_account_as_a_personal_access_token_is() {
    let desk = Desk::new();
    let (mine, reset) = an_ended_window(&desk);
    let [held, unread] = ["held", "unread"].map(|name| token(name, "oauth"));
    let span = (reset - 3000, reset - 300);
    desk.keep(&climbing(held, 20, span, &core(700, reset), |_, _| {}));
    desk.set("GH_TOKEN", &mine.value());
    desk.set("GITHUB_TOKEN", &held.value());
    desk.names(mine, 1, "dana");
    desk.names(held, 1, "dana");
    let asked = ["--window", &reset.to_string()];
    let report = desk.json(&asked);
    assert_eq!(desk.served(), ["user"; 2], "one lookup for each token");
    assert_eq!(
        desk.owner(held)["account"],
        json!({"id": 1, "login": "dana"})
    );
    let answered = window(&report);
    assert_eq!(list(&answered["sections"]).len(), 1);
    let dana = account(answered, "dana");
    assert_eq!(fingerprints(dana), sorted(&[mine, held]));
    assert_eq!(figures(dana), exact(700, 30, 670));

    // One whose account nobody has named may be dana's, so both remainders are ranges.
    desk.keep(&climbing(unread, 40, span, &core(300, reset), |_, _| {}));
    let report = desk.report(&asked);
    assert_eq!(desk.served(), [""; 0]);
    let dana = account(window(&report), "dana");
    assert!(is_credential(&dana["may_be_one_account_with"][0], unread));
    assert_eq!(figures(dana), (700, 30, 630, 670));
    let section = credential(window(&report), unread);
    assert_eq!(section["owner"]["account_unknown"], true);
    assert_eq!(figures(section), (300, 40, 260, 630));
}

#[test]
fn a_token_whose_window_has_another_limit_is_never_taken_for_the_same_account() {
    let desk = Desk::new();
    let (mine, reset) = an_ended_window(&desk);
    desk.knows(mine, 1, "dana");
    let span = (reset - 3000, reset - 300);
    let [same, other] = ["same", "other"].map(pat);
    let lower = limit("core", 1000, 350, reset);
    desk.keep(&climbing(other, 100, span, &lower, |_, _| {}));
    let asked = ["--window", &reset.to_string()];
    let apart = |report: &Value| {
        let section = credential(window(report), other);
        assert_eq!(section["owner"]["account_unknown"], true);
        assert_eq!(section["may_be_one_account_with"], json!([]));
        assert_eq!(figures(section), exact(350, 100, 250));
    };
    let report = desk.report(&asked);
    apart(&report);
    let dana = account(window(&report), "dana");
    assert_eq!(dana["may_be_one_account_with"], json!([]));
    assert_eq!(figures(dana), exact(500, 10, 490));

    // The same calls under the account's own limit do widen its remainder.
    desk.keep(&climbing(same, 100, span, &core(350, reset), |_, _| {}));
    let report = desk.report(&asked);
    apart(&report);
    let dana = account(window(&report), "dana");
    let named = list(&dana["may_be_one_account_with"]);
    assert_eq!(named.len(), 1);
    assert!(is_credential(&named[0], same));
    assert_eq!(figures(dana), (500, 10, 390, 490));
}

#[test]
fn an_account_lookup_is_tried_three_times_at_most_and_an_hour_apart() {
    let reset = now() - 3 * HOUR;
    let span = (reset - 3000, reset - 300);
    let window_arg = reset.to_string();
    let asked = ["--window", window_arg.as_str()];
    let desk = Desk::new();
    let [nobody, limited, dropped, later] = ["nobody", "limited", "dropped", "later"].map(pat);
    let known = pat("known");
    desk.knows(known, 1, "dana");
    desk.keep(&climbing(known, 1000, span, &core(1300, reset), |_, _| {}));
    // Ask with one token at a time: the last readable one is the only one due.
    let ask = |who: host::Token| {
        desk.set("GH_TOKEN", &who.value());
        let report = desk.json(&asked);
        (lookups(&desk), report)
    };
    let hours_ago = |who: host::Token, hours: i64| desk.looked_up_hours_ago(who, hours);
    for who in [nobody, limited, dropped, later] {
        desk.keep(&climbing(who, 100, span, &core(350, reset), |_, _| {}));
    }

    desk.answers_user(nobody, 401, &json!({"message": "Bad credentials"}));
    assert_eq!(ask(nobody).0, 1);
    assert_eq!(desk.owner(nobody)["state"], "none");
    assert_eq!(desk.owner(nobody)["account"], Value::Null);
    hours_ago(nobody, 5);
    let (sent, report) = ask(nobody);
    assert_eq!(sent, 0, "an answer that names nobody is kept for good");
    credential(window(&report), nobody);

    desk.answers_user(limited, 429, &json!({"message": "API rate limit exceeded"}));
    // `dropped` has no answer routed, so the connection is refused.
    for who in [limited, dropped] {
        for attempt in 1..=3 {
            assert_eq!(ask(who).0, 1, "attempt {attempt}");
            assert_eq!(desk.owner(who)["state"], "pending");
            assert_eq!(desk.owner(who)["attempts"], attempt);
            assert_eq!(ask(who).0, 0, "not asked again within the hour");
            hours_ago(who, 2);
        }
        let (sent, report) = ask(who);
        assert_eq!(sent, 0, "never again after three");
        let section = credential(window(&report), who);
        // Alone 250; as one of the four unknown tokens of the known account, 1,300 less
        // all 1,400 recorded, which is nothing.
        assert_eq!(figures(section), (350, 100, 0, 250));
    }

    assert_eq!(ask(later).0, 1);
    hours_ago(later, 2);
    desk.names(later, 1, "dana");
    let (sent, report) = ask(later);
    assert_eq!(sent, 1);
    let dana = account(window(&report), "dana");
    assert_eq!(fingerprints(dana), sorted(&[known, later]));
    assert_eq!(dana["total"]["used"], 1300);
    hours_ago(later, 50);
    assert_eq!(ask(later).0, 0);

    // A file a person deletes is the one thing that has the account asked for again.
    std::fs::remove_file(desk.owner_path(nobody)).expect("the file is deleted");
    assert_eq!(ask(nobody).0, 1);
    // And one this build cannot read is never taken for a token nobody has asked about.
    let mut uncounted = desk.owner(limited);
    uncounted["attempts"] = 0.into();
    desk.owner_file(limited, &uncounted);
    assert_eq!(ask(limited).0, 0);
    desk.owner_file(nobody, &json!({"schema_version": 9}));
    let (sent, report) = ask(nobody);
    assert_eq!(sent, 0);
    let said = strings(&report["statements"]).join("\n");
    assert!(
        said.contains("delete it to have the account looked up again"),
        "{said}"
    );
    desk.holds_no_token();
}

#[test]
fn a_lookup_is_not_spent_on_a_token_that_could_not_answer_or_that_nobody_here_used() {
    let reset = now() + 1800;
    let span = (now() - 900, now() - 60);
    let mine = pat("mine");

    // Two reports at once over one new token.
    let desk = Desk::new();
    desk.keep(&climbing(mine, 10, span, &core(100, reset), |_, _| {}));
    desk.names(mine, 1, "dana");
    desk.signed_in("dana", mine);
    // One waits for the other's answer rather than asking, or answering without it.
    for report in desk.both_at_once(&[]) {
        assert_eq!(
            figures(account(window(&report), "dana")),
            exact(100, 10, 90)
        );
    }
    assert_eq!(lookups(&desk), 1);

    // One whose window is spent: the lookup would be refused.
    let desk = Desk::new();
    desk.keep(&climbing(mine, 10, span, &core(5000, reset), |_, _| {}));
    desk.names(mine, 1, "dana");
    desk.set("GH_TOKEN", &mine.value());
    let report = desk.json(&[]);
    assert_eq!(
        figures(credential(window(&report), mine)),
        exact(5000, 10, 4990)
    );
    assert_eq!(lookups(&desk), 0);

    // Spent GraphQL points refuse nothing `GET /user` is charged to.
    let desk = Desk::new();
    let points = limit("graphql", 5000, 5000, reset);
    desk.keep(&climbing(mine, 2, span, &points, |_, record| {
        graphql(record, 1, CostBasis::Reported);
    }));
    desk.names(mine, 1, "dana");
    desk.set("GH_TOKEN", &mine.value());
    account_of(window(&desk.json(&[])), "dana", "graphql");
    assert_eq!(lookups(&desk), 1);

    // One only a CI job used, though this machine could read it.
    let desk = Desk::new();
    let theirs = pat("theirs");
    let its = climbing(theirs, 5, span, &core(90, reset), |_, _| {});
    let artifact = Artifact::of(1, &job("acme/alpha", "build", "1"), its, now() - 30);
    desk.lists("acme/alpha", &[vec![artifact]]);
    desk.names(theirs, 1, "dana");
    desk.set("GH_TOKEN", &theirs.value());
    let report = desk.json(&["--ci", "acme/alpha"]);
    assert_eq!(
        figures(credential(window(&report), theirs)),
        exact(90, 5, 85)
    );
    assert_eq!(lookups(&desk), 0);

    // And none at all inside a CI job.
    let desk = Desk::new();
    desk.keep(&climbing(mine, 10, span, &core(100, reset), |_, _| {}));
    desk.names(mine, 1, "dana");
    desk.set("GH_TOKEN", &mine.value());
    desk.set("GITHUB_ACTIONS", "true");
    credential(window(&desk.json(&[])), mine);
    assert_eq!(desk.served(), [""; 0]);
    desk.unset("GITHUB_ACTIONS");
    account(window(&desk.json(&[])), "dana");
    assert_eq!(lookups(&desk), 1, "only that variable held it back");
    desk.holds_no_token();
}

/// Two consecutive windows of one token, the first ending at `first`, and a CI job running
/// across the reset between them.
fn a_straddling_job(desk: &Desk, first: i64) {
    let second = first + HOUR;
    let mine = pat("mine");
    desk.knows(mine, 1, "dana");
    let before = (first - 3000, first - 200);
    let after = (first + 10, first + 1500);
    desk.keep(&climbing(mine, 2900, before, &core(5000, first), |_, _| {}));
    desk.keep(&climbing(mine, 600, after, &core(1200, second), |_, _| {}));
    let its_before = (first - 400, first - 5);
    let mut its = climbing(mine, 100, its_before, &core(4950, first), |n, record| {
        // Sent in the first window and answered in the second.
        if n == 99 {
            record.rate_limit = Some(core(220, second));
        }
    });
    let its_after = (first + 5, first + 300);
    its.extend(climbing(mine, 80, its_after, &core(300, second), |_, _| {}));
    let ci = job("acme/alpha", "release", "77");
    desk.lists(
        "acme/alpha",
        &[vec![Artifact::of(1, &ci, its, first + 320)]],
    );
}

#[test]
fn a_job_running_across_a_reset_counts_in_each_window_for_the_calls_it_made_there() {
    let desk = Desk::new();
    let first = now() - 20 * HOUR;
    a_straddling_job(&desk, first);
    let mut named = Vec::new();
    for (reset, in_window, expected) in [
        (first, 100, exact(5000, 3000, 2000)),
        (first + HOUR, 80, exact(1200, 680, 520)),
    ] {
        let report = reported(
            &desk,
            &["--window", &reset.to_string(), "--ci", "acme/alpha"],
        );
        let section = account(window(&report), "dana");
        assert_eq!(figures(section), expected);
        let (job, calls) = rows(&section["answered"], "ci")[1].clone();
        assert_eq!((job["run_id"].as_str(), calls), (Some("77"), in_window));
        named.push(window(&report).clone());
    }

    let across = format!("{}..{}", first - 2600, first + 1400);
    let report = reported(&desk, &["--window", &across, "--ci", "acme/alpha"]);
    assert_eq!(
        list(&report["windows"]),
        named,
        "each as naming it answers it"
    );
    let human = desk.human(&["--window", &across, "--ci", "acme/alpha"]);
    assert_eq!(human.matches("  owner  ").count(), 2);
    assert!(!human.contains("6,200"), "nothing is summed across windows");
}

#[test]
fn ci_fetch_of_registered_repositories_asks_each_of_them_and_no_other() {
    let desk = Desk::new();
    let reset = now() - 4 * HOUR;
    let span = (reset - 3000, reset - 300);
    let (mine, theirs) = (pat("mine"), pat("theirs"));
    desk.knows(mine, 1, "dana");
    desk.knows(theirs, 1, "dana");
    desk.keep(&climbing(mine, 1000, span, &core(2000, reset), |_, _| {}));
    for (repository, id, n) in [("acme/alpha", 1, 150), ("acme/beta", 2, 250)] {
        desk.registers(repository);
        let ci = job(repository, "build", &id.to_string());
        let its = climbing(theirs, n, span, &core(1900, reset), |_, _| {});
        let held = Artifact::of(id, &ci, its, reset - 100);
        desk.lists(repository, &[vec![held]]);
    }
    desk.lists("acme/gamma", &[vec![]]);
    desk.served();

    let window_arg = reset.to_string();
    let asked = |scope| ["--window", &window_arg, "--ci", scope, "--by", "ci"];
    let report = desk.json(&asked("registered"));
    let mut served = desk.served();
    served.sort();
    assert_eq!(
        served,
        [
            zip_of("acme/alpha", 1),
            page("acme/alpha", 1),
            zip_of("acme/beta", 2),
            page("acme/beta", 1),
        ]
    );
    let check = |report: &Value| {
        let named: Vec<&Value> = list(&report["sources"]["ci"]["repositories"])
            .iter()
            .map(|listed| &listed["repository"])
            .collect();
        assert_eq!(named, ["acme/alpha", "acme/beta"]);
        let section = account(window(report), "dana");
        assert_eq!(list(&window(report)["sections"]).len(), 1);
        assert_eq!(figures(section), exact(2000, 1400, 600));
        let jobs: Vec<(Value, u64)> = rows(&section["answered"], "ci")
            .into_iter()
            .map(|(job, calls)| (job["repository"].clone(), calls))
            .collect();
        assert_eq!(
            jobs,
            [
                (Value::Null, 1000),
                row("acme/beta", 250),
                row("acme/alpha", 150),
            ]
        );
    };
    check(&report);
    check(&desk.report(&asked("acme/alpha,acme/beta")));
}

#[test]
fn ci_fetch_answers_a_machine_that_recorded_nothing_from_the_jobs_it_is_told_to_fetch() {
    let desk = Desk::new();
    desk.registers("acme/alpha");
    let theirs = pat("theirs");
    let (ended, live) = (now() - 5 * HOUR, now() + 1200);
    let held = |id: u64, n: usize, top: u32, reset: i64, span: (i64, i64)| {
        let its = climbing(theirs, n, span, &core(top, reset), |_, _| {});
        Artifact::of(
            id,
            &job("acme/alpha", "build", &id.to_string()),
            its,
            span.1 + 20,
        )
    };
    desk.lists(
        "acme/alpha",
        &[vec![
            held(2, 80, 1200, live, (now() - 800, now() - 60)),
            held(1, 100, 5000, ended, (ended - 3000, ended - 300)),
        ]],
    );
    desk.served();

    for args in [
        &["--window", "last-exhausted"][..],
        &["--window", "last-exhausted", "--ci", "registered"],
    ] {
        let report = desk.report(args);
        assert_eq!(report["windows"], json!([]));
        let said = strings(&report["statements"]).join("\n");
        assert!(
            said.contains("no exhausted window within its 30-day retention"),
            "{said}"
        );
        assert!(said.contains("--window") && said.contains("--ci"), "{said}");
        assert_eq!(report["sources"]["requests"]["sent"], 0);
    }
    assert_eq!(desk.served(), [""; 0]);

    let ended = ended.to_string();
    let report = desk.report(&["--window", &ended, "--ci", "registered"]);
    let section = credential(window(&report), theirs);
    assert_eq!(figures(section), exact(5000, 100, 4900));
    let report = desk.report(&["--window", "current", "--ci", "registered"]);
    let section = credential(window(&report), theirs);
    assert_eq!(figures(section), exact(1200, 80, 1120));

    // A window older than every artifact GitHub still holds says why it is empty.
    let old = (now() - 200 * HOUR).to_string();
    let report = desk.report(&["--window", &old, "--ci", "acme/alpha"]);
    let said = strings(&report["statements"]).join("\n");
    assert!(
        said.contains("only while it keeps that job's artifact"),
        "{said}"
    );
}

#[test]
fn ci_fetch_stops_at_sixty_requests_names_what_is_left_and_goes_on_next_time() {
    let desk = Desk::new();
    let reset = now() - 4 * HOUR;
    let span = (reset - 3000, reset - 300);
    let (mine, theirs) = (pat("mine"), pat("theirs"));
    desk.names(mine, 1, "dana");
    desk.set("GH_TOKEN", &mine.value());
    desk.knows(theirs, 1, "dana");
    desk.keep(&climbing(mine, 100, span, &core(2000, reset), |_, _| {}));
    let held = |repository: &str, id: u64| {
        let its = climbing(theirs, 10, span, &core(1900, reset), |_, _| {});
        Artifact::of(id, &job(repository, "build", &id.to_string()), its, reset)
    };
    for repository in ["acme/alpha", "acme/beta", "acme/gamma"] {
        desk.registers(repository);
    }
    desk.lists(
        "acme/alpha",
        &[vec![held("acme/alpha", 1), held("acme/alpha", 2)]],
    );
    // Sixty-five pages of artifacts made since, then the one this window needs.
    let mut pages: Vec<Vec<Artifact>> = (0..65)
        .map(|at| vec![Artifact::named(1000 - at, "logs", now() - 600 - at as i64)])
        .collect();
    pages.push(vec![held("acme/beta", 3)]);
    let later = Artifact::job_name("9", "later", (now() - 1200, now() - 900));
    pages[0][0].name = later;
    desk.lists("acme/beta", &pages);
    desk.lists("acme/gamma", &[vec![held("acme/gamma", 4)]]);
    desk.served();

    let window_arg = reset.to_string();
    let asked = ["--window", &window_arg, "--ci", "registered"];
    let report = desk.json(&asked);
    let served = desk.served();
    assert_eq!(served.len(), 60);
    sent(&report, &served);
    assert_eq!(served[0], "user", "the account lookup is one of the sixty");
    assert_eq!(served[59], page("acme/beta", 58));
    let section = account(window(&report), "dana");
    assert_eq!(figures(section), exact(2000, 100, 1900));
    let label = section["remainder"]["is"].as_str().expect("a label");
    assert!(label.starts_with(NOT_READ), "{label}");
    let ci = &report["sources"]["ci"];
    let of = |missed: &Value, key: &str| -> Vec<String> {
        list(missed)
            .iter()
            .map(|one| one[key].as_str().expect("text").to_owned())
            .collect()
    };
    assert_eq!(
        of(&ci["not_listed"], "repository"),
        ["acme/beta", "acme/gamma"]
    );
    let undone = of(&ci["not_downloaded"], "artifact");
    assert_eq!(undone.len(), 2);
    let listing = desk.store().join("ci-cache/acme/beta/listing.json");
    let cut_short = read_json(&listing);
    assert_eq!(cut_short["next_page"], 59);
    assert_eq!(shape(&cut_short), shape(&documented_usage("listing")));

    // Asked again, only what was not read: beta from where it stopped, gamma, four jobs.
    let human = desk.human(&asked);
    assert_eq!(
        desk.served(),
        (59..=66)
            .map(|number| page("acme/beta", number))
            .chain([
                page("acme/gamma", 1),
                zip_of("acme/alpha", 2),
                zip_of("acme/alpha", 1),
                zip_of("acme/beta", 3),
                zip_of("acme/gamma", 4),
            ])
            .collect::<Vec<_>>()
    );
    assert!(
        human.contains("GitHub requests this report sent: 13 "),
        "{human}"
    );
    assert!(read_json(&listing).get("next_page").is_none());
    let report = desk.report(&asked);
    assert_eq!(desk.served(), [""; 0]);
    assert_eq!(
        figures(account(window(&report), "dana")),
        exact(2000, 140, 1860)
    );
    assert_eq!(report["sources"]["ci"]["not_listed"], json!([]));
    assert_eq!(report["sources"]["ci"]["not_downloaded"], json!([]));
}

#[test]
fn ci_fetch_tells_a_person_what_the_request_ceiling_left_unread() {
    let desk = Desk::new();
    let reset = now() - 4 * HOUR;
    let span = (reset - 3000, reset - 300);
    let mine = pat("mine");
    desk.keep(&climbing(mine, 10, span, &core(2000, reset), |_, _| {}));
    let its = climbing(mine, 10, span, &core(1900, reset), |_, _| {});
    let held = Artifact::of(1, &job("acme/alpha", "build", "1"), its, reset);
    desk.lists("acme/alpha", &[vec![held.clone()]]);
    let pages: Vec<Vec<Artifact>> = (0..70)
        .map(|at| vec![Artifact::named(1000 - at, "logs", now() - 600 - at as i64)])
        .collect();
    desk.lists("acme/beta", &pages);
    let window_arg = reset.to_string();
    let asked = [
        "--window",
        &window_arg,
        "--ci",
        "acme/alpha,acme/beta,acme/gamma",
    ];
    let human = desk.human(&asked);
    assert_eq!(desk.served().len(), 60);
    for line in [
        "GitHub requests this report sent: 60 ".to_owned(),
        "acme/beta · not listed to the end".to_owned(),
        "acme/gamma · not listed to the end".to_owned(),
        format!("acme/alpha · not downloaded: {}", held.name),
        "remainder         1,990".to_owned(),
        NOT_READ.to_owned(),
    ] {
        assert!(human.contains(&line), "{line} in {human}");
    }

    // Listed again from the first page, beta goes on from where it stopped once that page
    // meets what is kept.
    let refreshed: Vec<&str> = asked.iter().copied().chain(["--refresh"]).collect();
    desk.human(&refreshed);
    let mut expected = vec![page("acme/alpha", 1), page("acme/beta", 1)];
    expected.extend((60..=70).map(|number| page("acme/beta", number)));
    expected.extend([page("acme/gamma", 1), zip_of("acme/alpha", 1)]);
    assert_eq!(desk.served(), expected);
}

#[test]
fn a_question_the_report_cannot_take_is_refused_naming_what_it_takes() {
    let desk = Desk::new();
    for (args, named) in [
        (&["--window", "yesterday"][..], "last-exhausted"),
        (&["--window", "200..100"], "<from>..<to>"),
        (&["--by", "colour"], "manager-session"),
        (&["--by", "label:Not A Key"], "label key"),
        (&["--resource", "Core!"], "core or graphql"),
        (&["--ci", "acme"], "acme"),
        (&["--refresh"], "--ci"),
    ] {
        desk.onevcs()
            .args(["usage", "report"])
            .args(args)
            .assert()
            .code(2)
            .stderr(predicates::str::contains(named));
    }
    desk.set(onevcs_usage::DIR_ENV, "");
    desk.onevcs()
        .args(["usage", "report"])
        .assert()
        .code(2)
        .stderr(predicates::str::contains("no usage store to read"));
    // Lines nothing can read are counted, and never hide the ones that can be.
    desk.unset(onevcs_usage::DIR_ENV);
    let mine = pat("mine");
    let span = (now() - 900, now() - 60);
    desk.keep(&climbing(mine, 3, span, &core(50, now() + 900), |_, _| {}));
    for file in tree(&desk.store().join("records")) {
        let mut text = std::fs::read_to_string(&file).expect("records");
        text.push_str("torn\n");
        std::fs::write(&file, text).expect("a torn line");
    }
    let report = desk.json(&[]);
    agree(&report, &desk.human(&[]));
    assert!(report["sources"]["unreadable"].as_u64() > Some(0));
    assert_eq!(figures(credential(window(&report), mine)), exact(50, 3, 47));
}

#[test]
fn the_json_report_carries_the_version_and_every_field_the_contract_spells() {
    let desk = Desk::new();
    let reset = now() - 6 * HOUR;
    let span = (reset - 3000, reset - 300);
    let (mine, theirs, unknown) = (pat("mine"), pat("theirs"), pat("unknown"));
    desk.knows(mine, 1, "dana");
    let of_a_run = json!({RUN_ID_LABEL: "run-a"}).to_string();
    let env = [
        (onevcs_usage::MANAGER_SESSION_ENV, "mgr-a"),
        (onevcs_usage::LABELS_ENV, of_a_run.as_str()),
    ];
    let mut own = climbing(mine, 10, span, &core(40, reset), |_, _| {});
    let mut said = call(mine, at(reset - 1000));
    let mut free = core(12, reset);
    free.source = RateLimitSource::RateLimitEndpoint;
    said.rate_limit = Some(free);
    own.push(said);
    let mut nobody_s = core(7, reset + 900);
    nobody_s.limit = 60;
    own.extend(climbing(mine, 1, span, &nobody_s, |_, record| {
        record.credential = None;
    }));
    own.extend(climbing(theirs, 2, span, &core(7, reset + 600), |_, _| {}));
    own.extend(climbing(unknown, 2, span, &core(30, reset), |_, _| {}));
    keep(&desk.store(), &env, &own);
    let its = climbing(mine, 3, span, &core(35, reset), |_, _| {});
    let created = reset - 200;
    desk.lists(
        "acme/alpha",
        &[vec![
            Artifact::of(1, &job("acme/alpha", "build", "1"), its, created),
            Artifact::named(2, "github-usage-soon", created),
        ]],
    );
    let ci = "acme/alpha,acme/gone";
    let args = ["--ci", ci, "--by", "manager-session,ci", "--window"];
    let mut carried = std::collections::BTreeSet::new();
    for window in [reset, reset - 48 * HOUR] {
        let window = window.to_string();
        let args: Vec<&str> = args.iter().copied().chain([window.as_str()]).collect();
        let report = desk.json(&args);
        of_the_documented_version(&report, "report");
        carried.extend(shape(&report));
    }
    let nothing_ran_out = Desk::new().json(&["--window", "last-exhausted"]);
    of_the_documented_version(&nothing_ran_out, "report");
    let spelled = shape(&documented_usage("report"));
    let missing: Vec<&String> = spelled.difference(&carried).collect();
    assert!(missing.is_empty(), "{missing:#?}");
}

#[test]
fn a_window_with_no_reading_to_trust_gives_its_calls_and_no_total() {
    let desk = Desk::new();
    let mine = pat("mine");
    let reset = now() - 6 * HOUR;
    let span = (reset - 3000, reset - 300);
    let ambiguous = |_: usize, record: &mut Record| record.ambiguous = true;
    desk.keep(&climbing(mine, 5, span, &core(400, reset), ambiguous));
    // Refusals no writer could say the limit of.
    desk.keep(&calls(mine, 3, span, |_, record| {
        rate_limited(record, RateLimitKind::Primary);
        record.rate_limit_kind = None;
    }));
    let window_arg = reset.to_string();
    let args = ["--window", &window_arg, "--by", "tool"];
    let report = desk.report(&args);
    let section = credential(window(&report), mine);
    assert_eq!(section["total"], Value::Null);
    assert_eq!(section["remainder"], Value::Null);
    let because = section["total_unknown_because"].as_str().expect("why");
    assert!(
        because.contains("another request of the same burst"),
        "{because}"
    );
    assert_eq!(section["recorded_spend"]["amount"], 5);
    assert_eq!(section["exhausted_at"], Value::Null);
    let after = &section["rate_limited"];
    assert_eq!(after["calls"], 3);
    assert_eq!(rows(&after["unspecified"], "tool"), [row("onevcs", 3)]);
    let human = desk.human(&args);
    assert!(
        human.contains("Refused for a rate limit, limit not named: 3"),
        "{human}"
    );
}

#[test]
fn a_range_lists_the_calls_made_outside_every_window_it_holds() {
    let desk = Desk::new();
    let (mine, other) = (pat("mine"), pat("other"));
    let reset = now() - 9 * HOUR;
    let span = (reset - 3000, reset - 300);
    desk.keep(&climbing(mine, 10, span, &core(400, reset), |_, _| {}));
    // Two hours on, calls nothing read a limit off.
    let later = (reset + 2 * HOUR, reset + 2 * HOUR + 600);
    desk.keep(&calls(other, 4, later, |_, record| refused(record)));

    let both = format!("{}..{}", reset - 1800, reset + 3 * HOUR);
    let report = desk.report(&["--window", &both]);
    let windows = list(&report["windows"]);
    assert_eq!(windows.len(), 2);
    assert_eq!(figures(credential(&windows[0], mine)), exact(400, 10, 390));
    assert_eq!(list(&windows[0]["sections"]).len(), 1);
    assert_eq!(windows[1]["reset"], Value::Null);
    let outside = credential(&windows[1], other);
    assert_eq!(outside["answered"]["calls"], 4);
    assert_eq!(outside["total"], Value::Null);

    let alone = format!("{}..{}", reset + HOUR, reset + 3 * HOUR);
    let report = desk.report(&["--window", &alone]);
    let section = credential(window(&report), other);
    assert_eq!(section["answered"], outside["answered"]);
    assert_eq!(list(&window(&report)["sections"]).len(), 1);
}

#[test]
fn ci_fetch_replaces_what_it_kept_and_can_no_longer_read() {
    let desk = Desk::new();
    let mine = pat("mine");
    let reset = now() - 5 * HOUR;
    let span = (reset - 3000, reset - 300);
    desk.knows(mine, 1, "dana");
    desk.keep(&climbing(mine, 10, span, &core(500, reset), |_, _| {}));
    let ci = job("acme/alpha", "build", "1");
    let its = climbing(mine, 5, span, &core(400, reset), |_, _| {});
    let held = Artifact::of(1, &ci, its, reset - 200);
    desk.lists("acme/alpha", &[vec![held]]);
    let window_arg = reset.to_string();
    let asked = ["--window", &window_arg, "--ci", "acme/alpha"];
    let whole = |report: &Value| {
        assert_eq!(
            figures(account(window(report), "dana")),
            exact(500, 15, 485)
        );
    };
    whole(&desk.json(&asked));
    desk.served();

    let cache = desk.store().join("ci-cache/acme/alpha");
    let listing = cache.join("listing.json");
    let kept = read_json(&listing);
    let changed = |key: &str, value: Value| {
        let mut changed = kept.clone();
        changed[key] = value;
        changed.to_string()
    };
    for unreadable in [
        "{".to_owned(),
        changed("schema_version", 2.into()),
        changed("next_page", 0.into()),
        changed("listed_at", "yesterday".into()),
        changed("listed_at", "0000-01-01T00:00:00Z".into()),
        changed("complete_from", stamp(now() + 24 * HOUR).into()),
    ] {
        std::fs::write(&listing, &unreadable).expect("a damaged listing");
        whole(&desk.json(&asked));
        assert_eq!(desk.served(), [page("acme/alpha", 1)], "{unreadable}");
        let mut again = read_json(&listing);
        again["listed_at"] = kept["listed_at"].clone();
        assert_eq!(again, kept, "kept whole again");
    }

    // An entry without its `artifact.json` was never finished, whatever records it holds.
    let entry = cache.join("1");
    for damage in [None, Some(r#"{"schema_version": 2}"#)] {
        let says = entry.join("artifact.json");
        match damage {
            None => std::fs::remove_file(&says).expect("an unfinished entry"),
            Some(text) => std::fs::write(&says, text).expect("another build's entry"),
        }
        std::fs::write(entry.join("records/left-behind"), "").expect("a leftover");
        whole(&desk.json(&asked));
        assert_eq!(desk.served(), [zip_of("acme/alpha", 1)]);
        assert_eq!(read_json(&says)["schema_version"], 1);
        assert!(!entry.join("records/left-behind").exists());
    }

    // A listing that cannot be written down still answers, and says so.
    std::fs::remove_file(&listing).expect("the listing goes");
    std::fs::create_dir_all(listing.join("in-the-way")).expect("a directory in its place");
    let report = desk.json(&asked);
    whole(&report);
    let because = &report["sources"]["ci"]["not_listed"][0]["because"];
    let because = because.as_str().expect("why");
    assert!(because.contains("could not be kept"), "{because}");

    // And a cache that cannot be opened costs its repository alone.
    std::fs::write(desk.store().join("ci-cache/acme/beta"), "").expect("a file in its place");
    desk.served();
    let args = ["--window", &window_arg, "--ci", "acme/beta"];
    let report = desk.json(&args);
    assert_eq!(desk.served(), [""; 0]);
    let unlisted = &report["sources"]["ci"]["not_listed"][0];
    assert_eq!(unlisted["repository"], "acme/beta");
    assert_eq!(
        figures(account(window(&report), "dana")),
        exact(500, 10, 490)
    );
}

#[test]
fn ci_fetch_refuses_an_answer_or_an_archive_that_is_not_what_was_asked_for() {
    let desk = Desk::new();
    let mine = pat("mine");
    let reset = now() - 5 * HOUR;
    let span = (reset - 3000, reset - 300);
    desk.keep(&climbing(mine, 10, span, &core(500, reset), |_, _| {}));
    desk.answers(&page("acme/proxy", 1), "<html>sign in</html>");
    // 80 MiB of nothing, in a few KiB.
    let bomb = archive("records/2026-01-01/00.jsonl", &vec![0; 80 << 20]);
    assert!(bomb.len() < 1 << 20);
    let inner = archive("records/2026-01-01/00.jsonl.gz", &gzip(&vec![0; 80 << 20]));
    let held = |id: u64, bytes: &[u8]| {
        let name = Artifact::job_name(&id.to_string(), "build", span);
        Artifact::named(id, &name, reset - 200).holding(bytes)
    };
    // And one that is as large as it says.
    let large = vec![0; (64 << 20) + 1];
    desk.lists(
        "acme/alpha",
        &[vec![held(3, &large), held(2, &inner), held(1, &bomb)]],
    );
    let window_arg = reset.to_string();
    let args = ["--window", &window_arg, "--ci", "acme/proxy,acme/alpha"];
    let report = desk.json(&args);
    assert_eq!(
        figures(credential(window(&report), mine)),
        exact(500, 10, 490)
    );
    let ci = &report["sources"]["ci"];
    let why = |missed: &Value| missed["because"].as_str().expect("why").to_owned();
    let unlisted = why(&ci["not_listed"][0]);
    assert!(unlisted.contains("not one this build reads"), "{unlisted}");
    let undone = list(&ci["not_downloaded"]);
    assert_eq!(undone.len(), 3);
    assert!(
        why(&undone[0]).contains("the archive is over"),
        "{undone:#?}"
    );
    for one in &undone[1..] {
        assert!(why(one).contains("it unpacks to over"), "{one}");
    }
    let cache = desk.store().join("ci-cache/acme/alpha");
    assert!(!cache.join("1").exists() && !cache.join("2").exists());
}

#[test]
fn ci_fetch_records_a_download_that_was_ended_for_its_size_or_refused_and_shows_no_debug_output() {
    let desk = Desk::new();
    let (mine, reset) = an_ended_window(&desk);
    desk.set("GH_TOKEN", &mine.value());
    desk.knows(mine, 1, "dana");
    let span = (reset - 3000, reset - 300);
    let named = |id: u64| {
        let name = Artifact::job_name(&id.to_string(), "build", span);
        Artifact::named(id, &name, reset - 200)
    };
    let large = vec![0; (64 << 20) + 1];
    desk.lists("acme/alpha", &[vec![named(1).holding(&large), named(2)]]);
    desk.refuses(&zip_of("acme/alpha", 2), 410, "", "Artifact has expired");
    desk.shows_its_requests();
    let before = desk.records().len();

    let report = desk.json(&["--window", &reset.to_string(), "--ci", "acme/alpha"]);
    sent(&report, &desk.served());
    let undone = list(&report["sources"]["ci"]["not_downloaded"]);
    let mut why: Vec<&str> = undone
        .iter()
        .map(|missed| missed["because"].as_str().expect("why"))
        .collect();
    why.sort_unstable();
    assert_eq!(
        why,
        [
            "the archive is over 67108864 bytes",
            "the download was refused: gh: refused (HTTP 410)",
        ]
    );
    let records = desk.records();
    let mut made: Vec<(&str, Option<u16>, onevcs_usage::Outcome)> = records[before..]
        .iter()
        .map(|record| {
            assert_eq!(record.labels["onevcs.verb"], "usage report");
            (record.route.as_str(), record.status, record.outcome)
        })
        .collect();
    made.sort_by_key(|(route, status, _)| (*route, *status));
    let zip = "/repos/{owner}/{repo}/actions/artifacts/{n}/zip";
    assert_eq!(
        made,
        [
            (zip, Some(302), onevcs_usage::Outcome::Answered),
            (zip, Some(410), onevcs_usage::Outcome::Refused),
            (
                "/repos/{owner}/{repo}/actions/artifacts?per_page",
                Some(200),
                onevcs_usage::Outcome::Answered
            ),
        ]
    );
    desk.holds_no_token();
}

#[test]
fn a_lookup_nothing_came_of_is_counted_only_if_it_was_sent() {
    let desk = Desk::new();
    let mine = pat("mine");
    let reset = now() - 3 * HOUR;
    let span = (reset - 3000, reset - 300);
    desk.keep(&climbing(mine, 10, span, &core(500, reset), |_, _| {}));
    desk.set("GH_TOKEN", &mine.value());
    let window_arg = reset.to_string();
    let asked = ["--window", window_arg.as_str()];
    let gh = desk.path().join("bin/gh").display().to_string();
    let missing = desk.path().join("bin/absent").display().to_string();

    desk.set("ONEVCS_GH", &missing);
    let report = desk.json(&asked);
    assert_eq!(report["sources"]["requests"]["sent"], 0);
    credential(window(&report), mine);
    assert!(!desk.owner_path(mine).exists(), "nothing was asked");

    // A success that names nobody usable leaves the question open.
    desk.set("ONEVCS_GH", &gh);
    for body in [
        json!({"login": "", "id": 5}),
        json!({"login": "dana", "id": 0}),
    ] {
        let _ = std::fs::remove_file(desk.owner_path(mine));
        desk.answers_user(mine, 200, &body);
        credential(window(&desk.json(&asked)), mine);
        assert_eq!(lookups(&desk), 1);
        assert_eq!(desk.owner(mine)["state"], "pending");
        assert_eq!(desk.owner(mine)["account"], Value::Null);
        assert_eq!(desk.owner(mine)["attempts"], 1);
    }

    desk.looked_up_hours_ago(mine, 2);
    let held = desk.owner(mine);
    desk.set("ONEVCS_GH", &missing);
    desk.json(&asked);
    assert_eq!(desk.owner(mine), held, "an attempt not sent is not one");
    desk.set("ONEVCS_GH", &gh);
    desk.names(mine, 1, "dana");
    account(window(&desk.json(&asked)), "dana");

    // A kept account that could be nobody's joins nothing.
    let mut nobody_s = desk.owner(mine);
    nobody_s["account"]["id"] = 0.into();
    desk.owner_file(mine, &nobody_s);
    let report = desk.json(&asked);
    credential(window(&report), mine);
    let said = strings(&report["statements"]).join("\n");
    assert!(
        said.contains("is not an account file this build reads"),
        "{said}"
    );
}

#[test]
fn the_window_answered_is_the_nearest_to_the_reset_asked_and_the_latest_to_run_out() {
    let desk = Desk::new();
    let mine = pat("mine");
    let reset = now() - 30 * HOUR;
    let ended = |resource: &str, used: u32, reset: i64| {
        let top = limit(resource, 5000, used, reset);
        let edit = |_: usize, record: &mut Record| {
            if resource == "graphql" {
                graphql(record, 1, CostBasis::Reported);
            }
        };
        desk.keep(&climbing(mine, 5, (reset - 900, reset - 300), &top, edit));
    };
    // Two windows of one token 100 seconds apart, and a reset asked for between them.
    ended("core", 5000, reset);
    ended("core", 700, reset + 100);
    for (near, used) in [(45, 5000), (55, 700)] {
        let report = desk.report(&["--window", &(reset + near).to_string()]);
        assert_eq!(credential(window(&report), mine)["total"]["used"], used);
    }

    ended("graphql", 5000, reset + 10 * HOUR);
    ended("core", 4000, reset + 20 * HOUR);
    let last = |args: &[&str]| {
        let args: Vec<&str> = ["--window", "last-exhausted"]
            .iter()
            .chain(args)
            .copied()
            .collect();
        let report = desk.report(&args);
        let answered = window(&report);
        assert_eq!(list(&answered["sections"]).len(), 1);
        let resource = answered["sections"][0]["resource"].clone();
        (resource, answered["reset"].as_i64().expect("a reset"))
    };
    assert_eq!(last(&[]), (json!("graphql"), reset + 10 * HOUR));
    assert_eq!(last(&["--resource", "core"]), (json!("core"), reset));
}

#[test]
fn a_remainder_joins_no_two_windows_that_could_not_be_one() {
    let desk = Desk::new();
    let reset = now() - 6 * HOUR;
    let span = (reset - 3000, reset - 300);
    let (early, middle, late) = (pat("early"), pat("middle"), pat("late"));
    for (who, resets) in [(early, reset - 50), (middle, reset), (late, reset + 50)] {
        desk.keep(&climbing(who, 100, span, &core(350, resets), |_, _| {}));
    }
    let report = desk.report(&["--window", &reset.to_string(), "--by", "tool,tool"]);
    // Each of the others may be one account with the middle one, never both at once:
    // 350 less two tokens' calls at the least, where all three would leave 50.
    let section = credential(window(&report), middle);
    assert_eq!(list(&section["may_be_one_account_with"]).len(), 2);
    assert_eq!(figures(section), (350, 100, 150, 250));
    assert_eq!(list(&section["answered"]["tables"]).len(), 1, "asked twice");
}

#[test]
fn a_call_whose_borrowed_reading_is_another_api_s_counts_against_the_one_it_asked() {
    let desk = Desk::new();
    let mine = pat("mine");
    let reset = now() - 6 * HOUR;
    let span = (reset - 3000, reset - 300);
    let points = limit("graphql", 5000, 60, reset);
    // A burst's headers answer whichever call of it is read last.
    let mut crossed = climbing(mine, 4, span, &points, |_, record| record.ambiguous = true);
    crossed.extend(climbing(mine, 3, span, &core(90, reset), |_, record| {
        graphql(record, 2, CostBasis::Reported);
        record.ambiguous = true;
    }));
    crossed.extend(climbing(mine, 10, span, &core(100, reset), |_, _| {}));
    crossed.extend(climbing(mine, 1, span, &points, |_, record| {
        graphql(record, 2, CostBasis::Reported);
    }));
    desk.keep(&crossed);
    desk.knows(mine, 1, "dana");
    let report = desk.report(&["--window", &reset.to_string()]);
    let answered = window(&report);
    assert_eq!(figures(account(answered, "dana")), exact(100, 14, 86));
    let graphql = account_of(answered, "dana", "graphql");
    assert_eq!(figures(graphql), exact(60, 8, 52));
}

#[test]
fn ci_fetch_stops_downloading_at_a_rate_limit_and_takes_an_artifact_with_no_stated_end() {
    let desk = Desk::new();
    let mine = pat("mine");
    let reset = now() - 5 * HOUR;
    let span = (reset - 3000, reset - 300);
    desk.keep(&climbing(mine, 10, span, &core(500, reset), |_, _| {}));
    let held = |id: u64| {
        let its = climbing(mine, 5, span, &core(400, reset), |_, _| {});
        let ci = job("acme/alpha", "build", &id.to_string());
        Artifact::of(id, &ci, its, reset - 200)
    };
    let gone = held(4).expired().without_expiry();
    desk.lists(
        "acme/alpha",
        &[vec![gone, held(3).without_expiry(), held(2), held(1)]],
    );
    desk.refuses(&zip_of("acme/alpha", 2), 429, "", "");
    desk.prints(&page("acme/proxy", 1), "nothing GitHub says");
    let window_arg = reset.to_string();
    let args = ["--window", &window_arg, "--ci", "acme/proxy,acme/alpha"];
    let report = desk.json(&args);
    assert_eq!(
        desk.served(),
        [
            page("acme/proxy", 1),
            page("acme/alpha", 1),
            zip_of("acme/alpha", 3),
            zip_of("acme/alpha", 2),
        ]
    );
    assert_eq!(
        figures(credential(window(&report), mine)),
        exact(500, 15, 485)
    );
    let ci = &report["sources"]["ci"];
    let because = ci["not_listed"][0]["because"].as_str().expect("why");
    assert!(because.contains("no HTTP response"), "{because}");
    let undone = list(&ci["not_downloaded"]);
    assert_eq!(undone.len(), 2);
    for one in undone {
        let because = one["because"].as_str().expect("why");
        assert!(because.contains("HTTP 429"), "{because}");
    }
}

#[test]
fn ci_fetch_takes_an_artifact_with_no_stated_end_to_last_ninety_days_from_its_creation() {
    const NINETY_DAYS: i64 = 90 * 24 * HOUR;
    let desk = Desk::new();
    let mine = pat("mine");
    // A window both artifacts hold calls of, which ended before either was uploaded.
    let reset = now() - NINETY_DAYS - 2 * HOUR;
    let span = (reset - 3000, reset - 300);
    let held = |id: u64, n: usize, created: i64| {
        let its = climbing(mine, n, span, &core(400, reset), |_, _| {});
        let ci = job("acme/alpha", "build", &id.to_string());
        Artifact::of(id, &ci, its, created).without_expiry()
    };
    let kept = held(2, 5, now() - NINETY_DAYS + HOUR);
    let ended = held(1, 7, now() - NINETY_DAYS - HOUR);
    let until = |artifact: &Artifact| stamp(artifact.created + NINETY_DAYS);
    let (kept_until, ended_at) = (until(&kept), until(&ended));
    desk.lists("acme/alpha", &[vec![kept, ended]]);
    let window_arg = reset.to_string();
    let report = desk.report(&["--window", &window_arg, "--ci", "acme/alpha"]);
    assert_eq!(
        desk.served(),
        [page("acme/alpha", 1), zip_of("acme/alpha", 2)],
        "the one past its ninety days is not asked for"
    );
    assert_eq!(
        figures(credential(window(&report), mine)),
        exact(400, 5, 395)
    );
    let cache = desk.store().join("ci-cache/acme/alpha");
    let listing = read_json(&cache.join("listing.json"));
    let ends: Vec<&Value> = list(&listing["artifacts"])
        .iter()
        .map(|artifact| &artifact["expires_at"])
        .collect();
    assert_eq!(ends, [&kept_until, &ended_at]);
    let entry = read_json(&cache.join("2/artifact.json"));
    assert_eq!(entry["expires_at"], kept_until);
}

#[test]
fn a_token_gh_holds_is_found_wherever_gh_keeps_its_configuration() {
    let mine = pat("mine");
    let reset = now() - 3 * HOUR;
    let span = (reset - 3000, reset - 300);
    let window_arg = reset.to_string();
    for (variable, directory) in [
        (Some("GH_CONFIG_DIR"), "elsewhere"),
        (Some("XDG_CONFIG_HOME"), "xdg"),
        // Where Windows has it, which is looked in wherever the variable is set.
        (Some("AppData"), "roaming"),
        // No configuration to read the accounts from: gh answers for the active one.
        (None, ""),
    ] {
        let desk = Desk::new();
        desk.keep(&climbing(mine, 10, span, &core(500, reset), |_, _| {}));
        desk.names(mine, 1, "dana");
        let directory = desk.path().join(directory);
        match variable {
            Some(variable) => {
                desk.set(variable, &directory.display().to_string());
                let config = match variable {
                    "XDG_CONFIG_HOME" => directory.join("gh"),
                    "AppData" => directory.join("GitHub CLI"),
                    _ => directory,
                };
                desk.signed_in_at(&config, "dana", mine);
            }
            None => {
                let held = desk.path().join("accounts/active");
                std::fs::write(held, mine.value()).expect("the token gh holds");
            }
        }
        let report = desk.json(&["--window", &window_arg]);
        account(window(&report), "dana");
        assert_eq!(lookups(&desk), 1, "{variable:?}");
    }
}

#[test]
fn ci_fetch_of_registered_repositories_says_so_where_there_are_none() {
    let desk = Desk::new();
    let report = desk.report(&["--ci", "registered"]);
    let said = strings(&report["statements"]).join("\n");
    assert!(
        said.contains("no GitHub repository is registered"),
        "{said}"
    );
    assert_eq!(desk.served(), [""; 0]);
}

#[test]
fn ci_fetch_goes_on_to_the_page_that_may_hold_more_of_the_same_second() {
    let desk = Desk::new();
    let mine = pat("mine");
    let second = now() - 20 * HOUR;
    let ci = job("acme/alpha", "build", "1");
    let reset = second + HOUR;
    let its = climbing(mine, 5, (second, second + 1), &core(90, reset), |_, _| {});
    // Two artifacts uploaded in one second, a page boundary between them.
    let pages = [
        vec![
            Artifact::named(3, "logs", second + 2 * HOUR),
            Artifact::named(2, "logs", second),
        ],
        vec![Artifact::of(1, &ci, its, second)],
    ];
    desk.lists("acme/alpha", &pages);
    let ask = |reset: i64| desk.json(&["--window", &reset.to_string(), "--ci", "acme/alpha"]);
    ask(reset + 1);
    assert_eq!(desk.served(), [page("acme/alpha", 1)]);
    let report = ask(reset);
    assert_eq!(
        desk.served(),
        [
            page("acme/alpha", 1),
            page("acme/alpha", 2),
            zip_of("acme/alpha", 1),
        ]
    );
    assert_eq!(figures(credential(window(&report), mine)), exact(90, 5, 85));
}

#[test]
fn a_total_is_dated_by_the_first_call_that_read_it() {
    let desk = Desk::new();
    let mine = pat("mine");
    let reset = now() - 3 * HOUR;
    let first = reset - 2000;
    for at in [first, first + 60] {
        let top = core(90, reset);
        desk.keep(&climbing(mine, 1, (at, at + 1), &top, |_, _| {}));
    }
    let report = desk.report(&["--window", &reset.to_string()]);
    let section = credential(window(&report), mine);
    assert_eq!(section["total"]["read_at"], stamp(first));
}

#[test]
fn a_name_from_outside_cannot_write_to_the_terminal_that_shows_it() {
    let desk = Desk::new();
    let mine = pat("mine");
    let reset = now() - 3 * HOUR;
    let span = (reset - 3000, reset - 300);
    let hostile = "\u{1b}[2Jbuild\n  total  0";
    desk.keep(&climbing(mine, 10, span, &core(90, reset), |_, record| {
        record.caller = hostile.to_owned();
    }));
    let mut ci = job("acme/alpha", "build", "1");
    ci.workflow = hostile.to_owned();
    let its = climbing(mine, 5, span, &core(80, reset), |_, _| {});
    let held = Artifact::of(1, &ci, its, reset - 200);
    let named = Artifact::named(2, &format!("github-usage-{hostile}"), reset - 200);
    desk.lists("acme/alpha", &[vec![held, named]]);
    desk.refuses(&page("acme/gone", 1), 404, "", hostile);
    let window_arg = reset.to_string();
    let args = ["--window", &window_arg, "--ci", "acme/alpha,acme/gone"];
    let human = desk.human(&args);
    let controls = human.chars().filter(|c| c.is_control() && *c != '\n');
    assert_eq!(controls.count(), 0, "{human:?}");
    assert!(!human.contains("\n  total  0"), "{human}");
    // Each of the caller, the workflow, the artifact and GitHub's message is still shown.
    let shown = human.matches(r"\u{1b}[2Jbuild\n  total  0").count();
    assert!(shown >= 4, "{shown} in {human}");
}

#[test]
fn ci_fetch_reads_compressed_records_and_takes_up_a_listing_github_broke_off() {
    let desk = Desk::new();
    let mine = pat("mine");
    let reset = (now() - 5 * HOUR) / HOUR * HOUR;
    let span = (reset - 3000, reset - 300);
    desk.keep(&climbing(mine, 10, span, &core(500, reset), |_, _| {}));
    let held = |id: u64| {
        let its = climbing(mine, 5, span, &core(400, reset), |_, _| {});
        let ci = job("acme/alpha", "build", &id.to_string());
        Artifact::of(id, &ci, its, reset - 200).compressed()
    };
    let pages = [vec![held(2)], vec![held(1)]];
    desk.lists("acme/alpha", &pages);
    desk.refuses(&page("acme/alpha", 2), 502, "", "Bad Gateway");
    let window_arg = reset.to_string();
    let asked = ["--window", &window_arg, "--ci", "acme/alpha"];
    let report = desk.json(&asked);
    assert_eq!(
        desk.served(),
        [
            page("acme/alpha", 1),
            page("acme/alpha", 2),
            zip_of("acme/alpha", 2),
        ]
    );
    let section = credential(window(&report), mine);
    assert_eq!(figures(section), exact(500, 15, 485));
    let because = &report["sources"]["ci"]["not_listed"][0]["because"];
    assert!(because.as_str().expect("why").contains("HTTP 502"));

    desk.lists("acme/alpha", &pages);
    let report = desk.json(&asked);
    assert_eq!(
        desk.served(),
        [
            page("acme/alpha", 1),
            page("acme/alpha", 2),
            zip_of("acme/alpha", 1),
        ]
    );
    let section = credential(window(&report), mine);
    assert_eq!(figures(section), exact(500, 20, 480));
    assert_eq!(report["sources"]["ci"]["not_listed"], json!([]));
    desk.report(&asked);
    assert_eq!(desk.served(), [""; 0], "what was read compressed is kept");
}

#[test]
fn a_primary_refusal_exhausts_a_window_and_a_cached_answer_s_reading_defines_none() {
    let desk = Desk::new();
    let mine = pat("mine");
    let untyped = token("untyped", "unknown");
    let reset = now() - 6 * HOUR;
    let span = (reset - 3000, reset - 900);
    desk.knows(mine, 1, "dana");
    let mut made = climbing(mine, 10, span, &core(4900, reset), |_, _| {});
    // The burst's refusals carried no reading: that GitHub refused them is the evidence.
    made.extend(calls(mine, 4, (reset - 600, reset - 60), |_, record| {
        rate_limited(record, RateLimitKind::Primary);
    }));
    made.extend(calls(mine, 2, span, |_, record| {
        record.outcome = onevcs_usage::Outcome::Unanswered;
        record.status = None;
    }));
    // What `gh` kept on disk repeats the headers of the hour it was asked in.
    for stale in [core(4990, reset), core(5000, reset - 2 * HOUR)] {
        made.extend(climbing(mine, 1, span, &stale, |_, record| {
            record.outcome = onevcs_usage::Outcome::Cached;
            record.cost.amount = 0;
            record.cost.basis = CostBasis::NotRun;
        }));
    }
    made.extend(climbing(untyped, 10, span, &core(300, reset), |_, _| {}));
    desk.keep(&made);

    let report = desk.report(&["--window", "last-exhausted", "--by", "outcome"]);
    let answered = window(&report);
    assert_eq!(answered["reset"], reset);
    assert_eq!(answered["exhausted_at"], stamp(reset - 600));
    let dana = account(answered, "dana");
    assert_eq!(figures(dana), (4900, 12, 4878, 4888));
    assert_eq!(
        rows(&dana["answered"], "outcome"),
        [row("answered", 10), row("unanswered", 2)]
    );
    assert_eq!(
        rows(&dana["rate_limited"]["primary"], "outcome"),
        [row("rate-limited", 4)]
    );
    let alone = credential(answered, untyped);
    assert_eq!(alone["owner"]["account_unknown"], true);
    assert_eq!(figures(alone), (300, 10, 290, 4878));
    assert_eq!(alone["may_be_one_account_with"][0]["login"], "dana");
}

#[test]
fn ci_fetch_refuses_a_listing_dated_where_no_artifact_can_be() {
    let desk = Desk::new();
    let reset = now() - 5 * HOUR;
    for (repository, expires_at) in [
        ("acme/alpha", Value::Null),
        ("acme/beta", "2026-01-01T00:00:00Z".into()),
    ] {
        let last = serde_json::json!({
            "total_count": 1,
            "artifacts": [{
                "id": 1,
                "name": "github-usage-1-1-build",
                "expired": false,
                "created_at": "9999-12-31T23:59:59Z",
                "expires_at": expires_at,
            }],
        });
        desk.answers(&page(repository, 1), &last.to_string());
    }
    let window_arg = reset.to_string();
    let report = desk.json(&["--window", &window_arg, "--ci", "acme/alpha,acme/beta"]);
    let unlisted = list(&report["sources"]["ci"]["not_listed"]);
    assert_eq!(unlisted.len(), 2, "{unlisted:#?}");
    for one in unlisted {
        let because = one["because"].as_str().expect("why");
        assert!(because.contains("outside 1970 to 9998"), "{because}");
    }
}

#[test]
fn a_lookup_the_store_cannot_write_down_is_never_sent_and_one_already_sent_is_not_repeated() {
    let desk = Desk::new();
    let mine = pat("mine");
    let reset = now() - 3 * HOUR;
    let span = (reset - 3000, reset - 300);
    desk.keep(&climbing(mine, 10, span, &core(500, reset), |_, _| {}));
    desk.set("GH_TOKEN", &mine.value());
    desk.names(mine, 1, "dana");
    let window_arg = reset.to_string();
    let asked = ["--window", window_arg.as_str()];
    let refusal = || {
        let run = desk.onevcs().args(["usage", "report"]).args(asked).output();
        let run = run.expect("the binary runs");
        assert!(!run.status.success());
        String::from_utf8(run.stderr).expect("UTF-8")
    };
    let owners = desk.store().join("owners");
    let lock = owners.join(format!("{}.lock", mine.fingerprint()));

    // No directory for it, then no turn at it, then no way to write the attempt down.
    permit(&desk.store(), 0o555);
    let said = refusal();
    permit(&desk.store(), 0o755);
    assert!(said.contains("usage/owners"), "{said}");
    std::fs::create_dir_all(&lock).expect("a directory where the lock goes");
    let said = refusal();
    std::fs::remove_dir(&lock).expect("the lock's place is cleared");
    assert!(said.contains(".lock"), "{said}");
    std::fs::write(&lock, "").expect("a lock somebody took before");
    permit(&owners, 0o555);
    let said = refusal();
    assert!(said.contains("usage/owners"), "{said}");
    assert_eq!(desk.served(), [""; 0], "nothing was asked unrecorded");
    assert!(!desk.owner_path(mine).exists());
    permit(&owners, 0o755);

    // An answer that cannot be kept leaves the attempt that bought it standing.
    desk.before_each_answer(&format!(
        "[ \"$1\" = api ] && chmod 555 '{}'",
        owners.display()
    ));
    let said = refusal();
    permit(&owners, 0o755);
    assert!(said.contains("usage/owners"), "{said}");
    assert_eq!(lookups(&desk), 1);
    assert_eq!(desk.owner(mine)["state"], "pending");
    assert_eq!(desk.owner(mine)["attempts"], 1);
    desk.before_each_answer("");
    credential(window(&desk.report(&asked)), mine);
    assert_eq!(lookups(&desk), 0, "not again within the hour");
    desk.looked_up_hours_ago(mine, 2);
    account(window(&desk.report(&asked)), "dana");
    assert_eq!(lookups(&desk), 1);
}

#[test]
fn ci_fetch_names_a_download_that_could_not_start_uncounted_and_makes_it_in_the_next_report() {
    let desk = Desk::new();
    let mine = pat("mine");
    let reset = now() - 5 * HOUR;
    let span = (reset - 3000, reset - 300);
    let made = climbing(mine, 10, span, &core(500, reset), |_, _| {});
    let ci = job("acme/alpha", "build", "77");
    desk.lists(
        "acme/alpha",
        &[vec![Artifact::of(7, &ci, made, reset - 200)]],
    );
    let window_arg = reset.to_string();
    let asked = ["--window", &window_arg, "--ci", "acme/alpha"];

    // `gh` goes away once it has answered the listing.
    desk.before_each_answer("rm \"$0\"");
    let report = desk.json(&asked);
    let sources = &report["sources"];
    assert_eq!(desk.served(), [page("acme/alpha", 1)]);
    assert_eq!(sources["requests"]["sent"], 1);
    assert_eq!(sources["requests"]["downloads"], 0);
    let undone = list(&sources["ci"]["not_downloaded"]);
    assert_eq!(undone.len(), 1);
    let because = undone[0]["because"].as_str().expect("why");
    assert!(because.contains("wrapped"), "{because}");

    desk.before_each_answer("");
    let report = desk.json(&asked);
    assert_eq!(desk.served(), [zip_of("acme/alpha", 7)]);
    assert_eq!(report["sources"]["requests"]["downloads"], 1);
    assert_eq!(
        figures(credential(window(&report), mine)),
        exact(500, 10, 490)
    );
}

#[test]
fn a_cost_known_only_as_a_floor_marks_every_figure_it_is_in_and_no_other() {
    let desk = Desk::new();
    let mine = pat("mine");
    let reset = now() - 3 * HOUR;
    let run = |id: &str| json!({RUN_ID_LABEL: id}).to_string();
    // Of one session's calls only run-b's had a cost GitHub never reported.
    for (session, labels, points, basis) in [
        ("mgr-a", "{}".to_owned(), 5, CostBasis::Reported),
        ("mgr-a", run("run-a"), 7, CostBasis::Reported),
        ("mgr-a", run("run-b"), 1, CostBasis::LowerBound),
        ("mgr-b", "{}".to_owned(), 3, CostBasis::Reported),
    ] {
        let mut made = calls(mine, 1, (reset - 900, reset - 60), |_, record| {
            graphql(record, points, basis);
        });
        made[0].rate_limit = Some(limit("graphql", 5000, 300, reset));
        let env = [
            (onevcs_usage::MANAGER_SESSION_ENV, session),
            (onevcs_usage::LABELS_ENV, labels.as_str()),
        ];
        keep(&desk.store(), &env, &made);
    }
    let window_arg = reset.to_string();
    let asked = ["--window", &window_arg, "--resource", "graphql"];
    let asked = [&asked[..], &["--by", "manager-session"]].concat();
    let report = desk.report(&asked);
    let split = &window(&report)["sections"][0]["answered"];
    let floor = |of: &Value| {
        let spend = of["spend"].as_u64().expect("a spend");
        (spend, of["spend_at_least"].as_bool().expect("a flag"))
    };
    let each = |of: &Value| list(of).iter().map(floor).collect::<Vec<_>>();
    assert_eq!(floor(split), (16, true));
    assert_eq!(each(&split["groups"]), [(13, true), (3, false)]);
    let sessions = &split["tables"][0]["rows"];
    assert_eq!(each(sessions), [(13, true), (3, false)]);
    assert_eq!(floor(&sessions[0]["own"]), (5, false));
    assert_eq!(each(&sessions[0]["runs"]), [(7, false), (1, true)]);
    assert_eq!(floor(&sessions[1]["own"]), (3, false));
    let human = desk.human(&asked);
    let line = |named: &str| {
        let found = human.lines().find(|line| line.contains(named));
        found.unwrap_or_else(|| panic!("{named} in:\n{human}"))
    };
    for (named, bounded) in [
        ("mgr-a", true),
        ("run-a", false),
        ("run-b", true),
        ("mgr-b", false),
    ] {
        assert_eq!(line(named).contains("at least"), bounded, "{human}");
    }
}

#[test]
fn an_answer_standard_output_will_not_take_is_an_error_and_not_a_panic() {
    let desk = Desk::new();
    let mine = pat("mine");
    let reset = now() - 3 * HOUR;
    let span = (reset - 3000, reset - 300);
    desk.keep(&climbing(mine, 10, span, &core(500, reset), |_, _| {}));
    let window_arg = reset.to_string();
    let closed = || {
        let (reader, writer) = std::io::pipe().expect("a pipe");
        drop(reader);
        std::process::Stdio::from(writer)
    };
    let mut outputs = vec![closed(), closed()];
    if cfg!(target_os = "linux") {
        for _ in 0..2 {
            let full = std::fs::File::options().write(true).open("/dev/full");
            outputs.push(full.expect("a full device").into());
        }
    }
    let asked = ["--window", window_arg.as_str()];
    let forms = [asked.to_vec(), [&asked[..], &["--json"]].concat()];
    for (output, args) in outputs.into_iter().zip(forms.iter().cycle()) {
        let run = desk.launched(&[], args).stdout(output).output();
        let run = run.expect("the binary runs");
        let said = String::from_utf8(run.stderr).expect("UTF-8");
        assert_eq!(run.status.code(), Some(2), "{args:?}: {said}");
        assert!(
            said.starts_with(
                "onevcs: invalid input: cannot write the usage report to standard output: "
            ),
            "{said}"
        );
        assert_eq!(said.lines().count(), 1, "{said}");
    }
}

#[test]
fn a_session_s_runs_are_told_apart_by_the_label_every_launcher_links() {
    // Records already stored, and a launcher that only sets the variable, carry the spelling.
    assert_eq!(RUN_ID_LABEL, "onepipeline.run_id");
    let desk = Desk::new();
    let mine = pat("mine");
    let reset = now() - 3 * HOUR;
    let span = (reset - 3000, reset - 300);
    let made = climbing(mine, 4, span, &core(500, reset), |_, _| {});
    let env = [(onevcs_usage::MANAGER_SESSION_ENV, "mgr-a")];
    let labelled = |key: &str, run: &str, records: &[Record]| {
        onevcs_usage::with_labels(&[(key, run)], || keep(&desk.store(), &env, records));
    };
    // What a launcher does with the published constant, then one spelling it otherwise.
    labelled(RUN_ID_LABEL, "run-a", &made[..3]);
    labelled("onepipeline.run", "run-b", &made[3..]);
    let report = desk.report(&["--window", &reset.to_string(), "--by", "manager-session"]);
    let tables = &window(&report)["sections"][0]["answered"]["tables"];
    let session = &tables[0]["rows"][0];
    assert_eq!(session["value"], "mgr-a");
    assert_eq!(session["own"]["calls"], 1);
    let runs = list(&session["runs"]);
    assert_eq!(runs.len(), 1, "{runs:#?}");
    assert_eq!(
        (&runs[0]["run_id"], &runs[0]["calls"]),
        (&json!("run-a"), &json!(3))
    );
}

#[test]
fn calls_grouped_by_the_run_label_are_counted_per_run_and_apart_where_they_carry_none() {
    let desk = Desk::new();
    let reset = now() - 3 * HOUR;
    let span = (reset - 3000, reset - 300);
    let made = climbing(pat("mine"), 10, span, &core(500, reset), |_, _| {});
    let of_run = |run: &str, records: &[Record]| {
        onevcs_usage::with_labels(&[(RUN_ID_LABEL, run)], || desk.keep(records));
    };
    of_run("run-a", &made[..5]);
    of_run("run-b", &made[5..8]);
    desk.keep(&made[8..]);

    let window_arg = reset.to_string();
    let by = "label:onepipeline.run_id";
    let asked = ["--window", window_arg.as_str(), "--by", by];
    let answered = window(&desk.json(&asked))["sections"][0]["answered"].clone();
    assert_eq!(answered["calls"], 10);
    assert_eq!(
        rows(&answered, by),
        [row("run-a", 5), row("run-b", 3), (Value::Null, 2)]
    );

    let printed = desk.human(&asked);
    let table: Vec<(&str, &str)> = printed
        .lines()
        .skip_while(|line| !line.trim_start().starts_with("LABEL:ONEPIPELINE.RUN_ID"))
        .skip(1)
        .take_while(|line| !line.trim().is_empty())
        .map(|line| {
            let (group, figures) = line.trim().split_once("  ").expect("a name, then figures");
            (group, figures.split_whitespace().next().expect("a count"))
        })
        .collect();
    assert_eq!(
        table,
        [("run-a", "5"), ("run-b", "3"), ("(no label)", "2")],
        "{printed}"
    );
}

#[test]
fn a_lookup_lost_after_gh_started_counts_for_good_and_one_that_never_started_does_not() {
    let desk = Desk::new();
    let mine = pat("mine");
    let reset = now() - 3 * HOUR;
    let span = (reset - 3000, reset - 300);
    desk.keep(&climbing(mine, 10, span, &core(500, reset), |_, _| {}));
    desk.set("GH_TOKEN", &mine.value());
    desk.names(mine, 1, "dana");
    let window_arg = reset.to_string();
    let asked = ["--window", window_arg.as_str(), "--json"];
    let counted = |mut report: std::process::Command| {
        let run = report.output().expect("the binary runs");
        let said = String::from_utf8_lossy(&run.stderr);
        assert!(run.status.success(), "{said}");
        let report: Value = serde_json::from_slice(&run.stdout).expect("a report");
        credential(window(&report), mine);
        report["sources"]["requests"]["account_lookups"].clone()
    };

    // More than the three a token has, none of them spent.
    let gh = desk.path().join("bin/gh").display().to_string();
    let missing = desk.path().join("bin/absent").display().to_string();
    desk.set("ONEVCS_GH", &missing);
    for _ in 0..4 {
        assert_eq!(counted(desk.launched(&[], &asked)), 0);
        assert!(!desk.owner_path(mine).exists(), "nothing was asked");
    }

    // `gh` runs and sends its request, and how it ended cannot be read.
    desk.set("ONEVCS_GH", &gh);
    for attempt in 1..=3 {
        assert_eq!(counted(desk.with_ends_discarded(&asked)), 1);
        assert_eq!(lookups(&desk), 1, "it was sent");
        assert_eq!(desk.owner(mine)["state"], "pending");
        assert_eq!(desk.owner(mine)["attempts"], attempt);
        desk.looked_up_hours_ago(mine, 2);
        // One that never starts in between takes nothing back and adds nothing.
        desk.set("ONEVCS_GH", &missing);
        assert_eq!(counted(desk.launched(&[], &asked)), 0);
        assert_eq!(desk.owner(mine)["attempts"], attempt);
        desk.set("ONEVCS_GH", &gh);
    }
    assert_eq!(
        counted(desk.launched(&[], &asked)),
        0,
        "its three are spent"
    );
    assert_eq!(lookups(&desk), 0);
}

/// An ended window of ten of this machine's calls, total 500, and the question about it.
fn an_ended_window(desk: &Desk) -> (host::Token, i64) {
    let mine = pat("mine");
    let reset = now() - 5 * HOUR;
    let span = (reset - 3000, reset - 300);
    desk.keep(&climbing(mine, 10, span, &core(500, reset), |_, _| {}));
    (mine, reset)
}

/// A job of `repository` that made five calls of that window.
fn five_calls(token: host::Token, reset: i64, id: u64) -> Artifact {
    let span = (reset - 3000, reset - 300);
    let its = climbing(token, 5, span, &core(400, reset), |_, _| {});
    let ci = job("acme/alpha", "build", &id.to_string());
    Artifact::of(id, &ci, its, reset - 200)
}

#[test]
fn ci_fetch_reads_an_archive_however_much_gh_says_beside_it() {
    let desk = Desk::new();
    let (mine, reset) = an_ended_window(&desk);
    let mut absent = Artifact::named(2, "", reset - 200);
    absent.name = Artifact::job_name("2", "build", (reset - 3000, reset - 300));
    desk.lists("acme/alpha", &[vec![five_calls(mine, reset, 1), absent]]);
    // Sixteen times what a pipe holds, before the first byte of the archive.
    desk.before_each_answer(
        "for last; do :; done\n\
         case \"$last\" in */zip) head -c 1048576 /dev/zero | tr '\\0' x >&2 ;; esac",
    );
    let window_arg = reset.to_string();
    let run = desk
        .onevcs()
        .args(["usage", "report", "--json", "--window", &window_arg])
        .args(["--ci", "acme/alpha"])
        .timeout(std::time::Duration::from_secs(60))
        .output()
        .expect("the binary runs");
    assert!(run.status.success(), "it ended by itself: {:?}", run.status);
    let report: Value = serde_json::from_slice(&run.stdout).expect("a report");
    let section = credential(window(&report), mine);
    assert_eq!(figures(section), exact(500, 15, 485));
    let undone = list(&report["sources"]["ci"]["not_downloaded"]);
    assert_eq!(undone.len(), 1);
    let because = undone[0]["because"].as_str().expect("why");
    assert!(because.contains("the download was refused: xxx"));
    assert!(because.len() < 10_000, "{} bytes", because.len());
}

#[test]
fn the_current_window_lists_recent_calls_that_no_reading_places() {
    let desk = Desk::new();
    let now = now();
    let reset = now + HOUR / 2;
    let (mine, quiet) = (pat("mine"), pat("quiet"));
    let unread = |_: usize, record: &mut Record| refused(record);
    desk.keep(&climbing(
        mine,
        10,
        (now - 900, now - 60),
        &core(500, reset),
        |_, _| {},
    ));
    // Before its own window began, so the hour before's: not a second section for it.
    desk.keep(&calls(mine, 2, (now - 3000, now - 2000), unread));
    desk.keep(&calls(quiet, 3, (now - 3000, now - 60), unread));
    desk.keep(&calls(quiet, 4, (now - 3 * HOUR, now - 2 * HOUR), unread));

    let report = desk.report(&["--window", "current", "--by", "outcome"]);
    let answered = window(&report);
    assert_eq!(list(&answered["sections"]).len(), 2);
    assert_eq!(figures(credential(answered, mine)), exact(500, 10, 490));
    let section = credential(answered, quiet);
    assert_eq!(section["total"], Value::Null);
    assert_eq!(section["remainder"], Value::Null);
    let because = section["total_unknown_because"].as_str().expect("why");
    assert!(because.contains("charged rate-limit reading"), "{because}");
    assert_eq!(section["recorded_spend"]["amount"], 3);
    assert_eq!(rows(&section["answered"], "outcome"), [row("refused", 3)]);
}

#[test]
fn a_token_whose_only_reading_came_with_a_call_of_the_window_before_is_still_listed() {
    let desk = Desk::new();
    let reset = now() - 6 * HOUR;
    let next = reset + HOUR;
    let (mine, also) = (pat("mine"), token("also", "fine-grained-pat"));
    desk.knows(mine, 1, "dana");
    desk.knows(also, 1, "dana");
    for (top, reset) in [(900, reset), (500, next)] {
        let span = (reset - 3000, reset - 300);
        desk.keep(&climbing(mine, 10, span, &core(top, reset), |_, _| {}));
    }
    // Sent in the window's last second and answered in the next one's first.
    let mut across = call(also, at(reset - 1));
    across.rate_limit = Some(core(1, next));
    desk.keep(&[across]);

    let both = sorted(&[mine, also]);
    for (window_arg, expected) in [(reset, exact(900, 11, 889)), (next, exact(500, 10, 490))] {
        let report = desk.report(&["--window", &window_arg.to_string()]);
        let section = account(window(&report), "dana");
        assert_eq!(figures(section), expected);
        assert_eq!(fingerprints(section), both, "{window_arg}");
        let kinds: Vec<&Value> = list(&section["tokens"])
            .iter()
            .filter(|listed| listed["fingerprint"] == also.fingerprint())
            .map(|listed| &listed["type"])
            .collect();
        assert_eq!(kinds, ["fine-grained-pat"]);
    }
}

#[test]
fn ci_fetch_of_two_reports_at_once_downloads_an_artifact_once_and_both_read_it() {
    let desk = Desk::new();
    let (mine, reset) = an_ended_window(&desk);
    let held = five_calls(mine, reset, 7);
    let window_arg = reset.to_string();
    let asked = ["--window", &window_arg, "--ci", "acme/alpha,acme/beta"];
    // Listed while its archive could not be served. The other repository is listed by one
    // of them while the other waits, so both come to the download together.
    let unserved = Artifact::named(7, &held.name, held.created);
    desk.lists("acme/alpha", &[vec![unserved]]);
    desk.json(&["--window", &window_arg, "--ci", "acme/alpha"]);
    desk.lists("acme/alpha", &[vec![held]]);
    desk.lists("acme/beta", &[vec![]]);
    desk.served();

    let reports = desk.both_at_once(&asked);
    assert_eq!(
        desk.served(),
        [page("acme/beta", 1), zip_of("acme/alpha", 7)]
    );
    let downloads: Vec<u64> = reports
        .iter()
        .filter_map(|report| report["sources"]["requests"]["downloads"].as_u64())
        .collect();
    assert_eq!(downloads.len(), 2);
    assert_eq!(downloads.iter().sum::<u64>(), 1);
    for report in &reports {
        let section = credential(window(report), mine);
        assert_eq!(figures(section), exact(500, 15, 485));
        assert_eq!(report["sources"]["ci"]["not_downloaded"], json!([]));
    }
}

#[test]
fn ci_fetch_names_an_artifact_that_cannot_be_kept_and_the_next_report_fetches_it() {
    // Where `onevcs` may write nothing to a file, whatever else it may do.
    const NO_FILE_GROWS: [&str; 4] = [
        "sh",
        "-c",
        "trap '' XFSZ; ulimit -S -f 0; exec \"$@\"",
        "sh",
    ];
    // GitHub is under no such limit, so its stand-in lifts the one it inherits. macOS's
    // `sh` would otherwise put a log line it could not write into the next thing it prints,
    // and look for the archive under that name.
    const STAND_IN_WRITES: &str = "ulimit -S -f unlimited";
    // What stops it being kept: no place to unpack it, a record file that cannot be
    // written, the mark of a whole entry that cannot be, a place already taken, or a name
    // that leads nowhere.
    for stopped_at in ["unpacking", "records", "mark", "place", "name"] {
        let desk = Desk::new();
        desk.before_each_answer(STAND_IN_WRITES);
        let (mine, reset) = an_ended_window(&desk);
        let held = match stopped_at {
            // An hour's file with nothing in it is written whole where nothing grows.
            "mark" => {
                let name = Artifact::job_name("7", "build", (reset - 3000, reset - 300));
                let empty = archive("records/2026-01-01/00.jsonl", b"");
                Artifact::named(7, &name, reset - 200).holding(&empty)
            }
            _ => five_calls(mine, reset, 7),
        };
        let window_arg = reset.to_string();
        let asked = ["--window", &window_arg, "--ci", "acme/alpha", "--json"];
        let unserved = Artifact::named(7, &held.name, held.created);
        desk.lists("acme/alpha", &[vec![unserved]]);
        desk.json(&asked[..4]);
        desk.lists("acme/alpha", &[vec![held]]);
        desk.served();

        let cache = desk.store().join("ci-cache/acme/alpha");
        let entry = cache.join("7");
        let launcher = match stopped_at {
            "records" | "mark" => &NO_FILE_GROWS[..],
            _ => &[],
        };
        let closed = entry.join("records");
        match stopped_at {
            "unpacking" => permit(&cache, 0o555),
            "place" => {
                std::fs::create_dir_all(closed.join("2026-01-01")).expect("a half-kept entry");
                permit(&closed, 0o555);
            }
            "name" => std::os::unix::fs::symlink("nowhere", &entry).expect("a stray link"),
            _ => {}
        }
        let mut command = desk.launched(launcher, &asked);
        // Its coverage goes beside the desk, where a file that could not grow is no loss.
        command.env_remove("LLVM_PROFILE_FILE");
        let run = command.output().expect("the binary runs");
        match stopped_at {
            "unpacking" => permit(&cache, 0o755),
            "place" => permit(&closed, 0o755),
            "name" => std::fs::remove_file(&entry).expect("the link goes"),
            _ => {}
        }
        let said = String::from_utf8_lossy(&run.stderr);
        assert!(run.status.success(), "{stopped_at}: {said}");
        let report: Value = serde_json::from_slice(&run.stdout).expect("a report");
        assert_eq!(
            report["sources"]["requests"]["downloads"], 1,
            "{stopped_at}"
        );
        let undone = list(&report["sources"]["ci"]["not_downloaded"]);
        assert_eq!(undone.len(), 1, "{stopped_at}");
        let because = undone[0]["because"].as_str().expect("why");
        assert!(because.contains("it could not be kept"), "{because}");
        assert_eq!(
            figures(credential(window(&report), mine)),
            exact(500, 10, 490),
            "{stopped_at}: its spend is not read"
        );
        assert!(!entry.join("artifact.json").exists(), "{stopped_at}");
        assert_eq!(desk.served(), [zip_of("acme/alpha", 7)], "{stopped_at}");

        let report = desk.json(&asked[..4]);
        assert_eq!(desk.served(), [zip_of("acme/alpha", 7)], "{stopped_at}");
        assert_eq!(report["sources"]["ci"]["not_downloaded"], json!([]));
        let read = if stopped_at == "mark" { 10 } else { 15 };
        assert_eq!(
            figures(credential(window(&report), mine)),
            exact(500, read, 500 - read),
            "{stopped_at}"
        );
        assert!(entry.join("artifact.json").exists(), "{stopped_at}");
        desk.json(&asked[..4]);
        assert_eq!(desk.served(), [""; 0], "{stopped_at}: now it is kept");
    }
}

#[test]
fn ci_fetch_refuses_an_archive_whose_files_are_only_together_too_much() {
    let desk = Desk::new();
    let (mine, reset) = an_ended_window(&desk);
    // Either file alone is within the 64 MiB an artifact may unpack to.
    let hour = vec![0; 33 << 20];
    let both = archive_of(&[
        ("records/2026-01-01/00.jsonl", &hour),
        ("records/2026-01-01/01.jsonl", &hour),
    ]);
    let name = Artifact::job_name("1", "build", (reset - 3000, reset - 300));
    let held = Artifact::named(1, &name, reset - 200).holding(&both);
    desk.lists("acme/alpha", &[vec![held]]);
    let report = desk.json(&["--window", &reset.to_string(), "--ci", "acme/alpha"]);
    let undone = list(&report["sources"]["ci"]["not_downloaded"]);
    assert_eq!(undone.len(), 1);
    let because = undone[0]["because"].as_str().expect("why");
    assert!(because.contains("it unpacks to over"), "{because}");
    assert_eq!(
        figures(credential(window(&report), mine)),
        exact(500, 10, 490)
    );
    assert!(!desk.store().join("ci-cache/acme/alpha/1").exists());
}

#[test]
fn each_instance_of_a_matrix_job_is_its_own_group_named_by_its_instance() {
    let desk = Desk::new();
    let (mine, reset) = an_ended_window(&desk);
    let instances = [("m0-1a2b3c4d", 7), ("m1-5e6f7a8b", 5)];
    let span = (reset - 3000, reset - 300);
    let held = instances.iter().zip(1..).map(|((instance, made), id)| {
        let mut ci = job("acme/alpha", "build", "77");
        ci.instance = (*instance).to_owned();
        let its = climbing(mine, *made, span, &core(400, reset), |_, _| {});
        Artifact::of(id, &ci, its, reset - 200)
    });
    desk.lists("acme/alpha", &[held.collect()]);
    let window_arg = reset.to_string();
    let asked = ["--window", &window_arg, "--ci", "acme/alpha", "--by", "ci"];
    let report = desk.report(&asked);
    let section = credential(window(&report), mine);
    let by_job: Vec<(Value, u64)> = rows(&section["answered"], "ci")
        .into_iter()
        .map(|(job, calls)| (job["instance"].clone(), calls))
        .collect();
    let expected = [row("m0-1a2b3c4d", 7), row("m1-5e6f7a8b", 5)];
    assert_eq!(
        by_job,
        [vec![(Value::Null, 10)], expected.to_vec()].concat()
    );
    let human = desk.human(&asked);
    for (instance, _) in instances {
        let named = format!("acme/alpha · ci.yml / build [{instance}] · run 77 attempt 1");
        // Once among the sources and once in the table.
        assert_eq!(human.matches(&named).count(), 2, "{named} in {human}");
    }
}

/// The instance keys the contract gives two jobs of one matrix: by their check runs, and where
/// the runner names none, by their places in the matrix and its values.
fn instance_keys() -> [[String; 2]; 2] {
    let documented = crate::support::documented_usage("ci-instances");
    let of = |by_check_run: bool, shard: u64| {
        list(&documented)
            .iter()
            .find(|job| {
                job["matrix"] == json!({"shard": shard})
                    && job["job"]["check_run_id"].is_u64() == by_check_run
            })
            .and_then(|job| job["instance"].as_str())
            .expect("the contract gives the shard's instance key")
            .to_owned()
    };
    [true, false].map(|by_check_run| [1, 2].map(|shard| of(by_check_run, shard)))
}

#[test]
fn ci_fetch_keeps_the_recorded_calls_of_two_instances_of_one_matrix_job_apart() {
    for instances in instance_keys() {
        let (desk, _) = a_recording_desk();
        // No prefix of a real token, so none of their types.
        let mine = token("mine", "unknown");
        for (name, value) in [
            ("GH_TOKEN", mine.value().as_str()),
            ("GITHUB_ACTIONS", "true"),
            ("GITHUB_REPOSITORY", "acme/alpha"),
            ("GITHUB_WORKFLOW", "ci.yml"),
            ("GITHUB_JOB", "build"),
            ("GITHUB_RUN_ID", "77"),
            ("GITHUB_RUN_ATTEMPT", "1"),
            ("RUNNER_OS", "Linux"),
        ] {
            desk.set(name, value);
        }
        let made = [3, 5];
        let stores = [1, 2].map(|id| desk.path().join(format!("job-{id}")));
        for ((instance, made), store) in instances.iter().zip(made).zip(&stores) {
            desk.set(onevcs_usage::CI_INSTANCE_ENV, instance);
            desk.set(onevcs_usage::DIR_ENV, &store.display().to_string());
            for _ in 0..made {
                let called = desk.running(&["gh", "api", "repos/acme/alpha/pulls"]);
                assert!({ called }.status().expect("the binary runs").success());
            }
        }
        for name in [
            onevcs_usage::CI_INSTANCE_ENV,
            onevcs_usage::DIR_ENV,
            "GITHUB_ACTIONS",
        ] {
            desk.unset(name);
        }
        let held = [(1, &stores[0]), (2, &stores[1])]
            .map(|(id, store)| Artifact::left_in(id, store, now()));
        let of_one_job = |artifact: &Artifact, instance: &str| {
            let name = artifact
                .name
                .strip_suffix(&format!("-77-1-build-{instance}"));
            assert!(name.is_some(), "{} names {instance}", artifact.name);
        };
        of_one_job(&held[0], &instances[0]);
        of_one_job(&held[1], &instances[1]);
        assert_ne!(held[0].name, held[1].name);
        desk.lists("acme/alpha", &[held.to_vec()]);

        let calls = stores.clone().map(|store| records_in(&store));
        let reset = calls[0][0].rate_limit.as_ref().expect("a reading").reset;
        let window_arg = reset.to_string();
        let asked = ["--window", &window_arg, "--ci", "acme/alpha", "--by", "ci"];
        // The window is live, so what the report itself asks of GitHub would count in it.
        desk.set(onevcs_usage::DISABLE_ENV, "1");
        let report = desk.report(&asked);

        for (id, ((store, calls), instance)) in (1..).zip(stores.iter().zip(&calls).zip(&instances))
        {
            let kept = desk.store().join(format!("ci-cache/acme/alpha/{id}"));
            let bytes = |root: &std::path::Path| -> Vec<(std::path::PathBuf, Vec<u8>)> {
                let files = files(&root.join("records")).into_iter();
                files.map(|(name, (holds, _))| (name, holds)).collect()
            };
            assert_eq!(
                bytes(&kept),
                bytes(store),
                "{instance}'s own records, whole"
            );
            for call in calls {
                let mut expected = job("acme/alpha", "build", "77");
                expected.instance.clone_from(instance);
                assert_eq!(call.ci.as_ref(), Some(&expected));
            }
        }
        let section = credential(window(&report), mine);
        let by_job: Vec<(Value, u64)> = rows(&section["answered"], "ci")
            .into_iter()
            .map(|(job, calls)| (job["instance"].clone(), calls))
            .collect();
        assert_eq!(by_job, [row(&instances[1], 5), row(&instances[0], 3)]);
    }
}

#[test]
fn another_window_with_no_reading_to_trust_is_listed_without_a_highest() {
    let desk = Desk::new();
    let (mine, reset) = an_ended_window(&desk);
    let other = pat("other");
    let span = (reset - 2000, reset - 300);
    desk.keep(&climbing(
        other,
        3,
        span,
        &core(70, reset + 900),
        |_, record| {
            record.ambiguous = true;
        },
    ));
    let asked = ["--window", &reset.to_string()];
    let report = desk.report(&asked);
    let answered = window(&report);
    assert_eq!(figures(credential(answered, mine)), exact(500, 10, 490));
    let others = list(&answered["other_windows"]);
    assert_eq!(others.len(), 1);
    assert!(is_credential(&others[0]["owner"], other));
    assert_eq!(others[0]["calls"], 3);
    assert_eq!(others[0]["reset"], reset + 900);
    for unknown in ["highest_used", "limit", "read_at"] {
        assert_eq!(others[0][unknown], Value::Null, "{unknown}");
    }
    let line = format!(
        "core · 3 calls · no reading of its own · ask --window {}",
        reset + 900
    );
    let human = desk.human(&asked);
    assert!(human.contains(&line), "{line} in {human}");
}

#[test]
fn a_floor_in_the_spend_of_a_token_that_may_share_the_account_bounds_the_remainder_too() {
    let desk = Desk::new();
    let reset = now() - 3 * HOUR;
    let span = (reset - 3000, reset - 300);
    let (mine, other) = (pat("mine"), pat("other"));
    for (who, used, basis) in [
        (mine, 300, CostBasis::Reported),
        (other, 200, CostBasis::LowerBound),
    ] {
        let top = limit("graphql", 5000, used, reset);
        desk.keep(&climbing(who, 5, span, &top, |_, record| {
            graphql(record, 1, basis);
        }));
    }
    let report = desk.report(&["--window", &reset.to_string()]);
    let section = |who| {
        let sections = list(&window(&report)["sections"]).iter();
        let mut its = sections.filter(move |section| is_credential(&section["owner"], who));
        its.next().expect("its section")
    };
    for (who, expected, floor) in [
        (mine, (300, 5, 290, 295), false),
        (other, (200, 5, 195, 290), true),
    ] {
        assert_eq!(figures(section(who)), expected);
        assert_eq!(section(who)["recorded_spend"]["at_least"], floor);
        assert_eq!(section(who)["remainder"]["at_most"], true);
    }
}

/// The one reason a list of missed jobs or repositories gives.
fn only_because(missed: &Value) -> &str {
    let missed = list(missed);
    assert_eq!(missed.len(), 1, "{missed:#?}");
    missed[0]["because"].as_str().expect("why")
}

#[test]
fn ci_fetch_sends_no_download_with_nowhere_to_keep_what_gh_says_and_counts_one_lost_after_it_started(
) {
    let desk = Desk::new();
    let (mine, reset) = an_ended_window(&desk);
    let held = five_calls(mine, reset, 7);
    let window_arg = reset.to_string();
    let asked = ["--window", &window_arg, "--ci", "acme/alpha", "--json"];
    desk.lists(
        "acme/alpha",
        &[vec![Artifact::named(7, &held.name, held.created)]],
    );
    desk.json(&asked[..4]);
    desk.served();
    let entry = desk.store().join("ci-cache/acme/alpha/7");
    let missed = |mut report: std::process::Command, downloads: u64| {
        let run = report.output().expect("the binary runs");
        let said = String::from_utf8_lossy(&run.stderr);
        assert!(run.status.success(), "{said}");
        let report: Value = serde_json::from_slice(&run.stdout).expect("a report");
        let requests = &report["sources"]["requests"];
        assert_eq!(requests["downloads"], downloads);
        assert_eq!(requests["sent"], downloads);
        assert_eq!(
            figures(credential(window(&report), mine)),
            exact(500, 10, 490),
            "its spend is left in the remainder"
        );
        assert!(!entry.exists());
        only_because(&report["sources"]["ci"]["not_downloaded"]).to_owned()
    };

    let nowhere = desk.path().join("absent").display().to_string();
    desk.set("TMPDIR", &nowhere);
    let because = missed(desk.launched(&[], &asked), 0);
    assert!(because.contains("cannot keep what is said by"), "{because}");
    assert_eq!(desk.served(), [""; 0], "gh was never started");
    desk.unset("TMPDIR");

    // GitHub has the request and drops the connection without answering it, whether or not
    // how `gh` ended can be read.
    for (report, why) in [
        (desk.launched(&[], &asked), "the download was refused"),
        (
            desk.with_ends_discarded(&asked),
            "cannot read the answer of",
        ),
    ] {
        let because = missed(report, 1);
        assert!(because.contains(why), "{because}");
        assert_eq!(desk.served(), [zip_of("acme/alpha", 7)], "{why}");
    }

    desk.lists("acme/alpha", &[vec![held]]);
    let report = desk.report(&asked[..4]);
    assert_eq!(report["sources"]["ci"]["not_downloaded"], json!([]));
    assert_eq!(
        figures(credential(window(&report), mine)),
        exact(500, 15, 485)
    );
    assert_eq!(desk.served(), [zip_of("acme/alpha", 7)]);
}

#[test]
fn ci_fetch_answers_from_a_kept_listing_where_its_turn_cannot_be_taken_or_github_not_asked_again() {
    let desk = Desk::new();
    let (mine, reset) = an_ended_window(&desk);
    let unread = Artifact::named(
        2,
        &Artifact::job_name("2", "build", (reset - 3000, reset - 300)),
        reset - 200,
    );
    desk.lists("acme/alpha", &[vec![five_calls(mine, reset, 1), unread]]);
    let window_arg = reset.to_string();
    let asked = ["--window", &window_arg, "--ci", "acme/alpha"];
    let first = desk.json(&asked);
    desk.served();
    let kept_answers = |report: &Value| {
        let ci = &report["sources"]["ci"];
        assert_eq!(ci["repositories"][0]["kept"], true);
        assert_eq!(
            ci["repositories"][0]["listed_at"],
            first["sources"]["ci"]["repositories"][0]["listed_at"]
        );
        assert_eq!(
            figures(credential(window(report), mine)),
            exact(500, 15, 485),
            "the job already downloaded still counts"
        );
        only_because(&ci["not_listed"]).to_owned()
    };

    let lock = desk.store().join("ci-cache/acme/alpha/listing.lock");
    std::fs::remove_file(&lock).expect("the lock goes");
    std::fs::create_dir(&lock).expect("a directory where the lock goes");
    let report = desk.report(&asked);
    let because = kept_answers(&report);
    assert!(because.contains("listing.lock"), "{because}");
    // Nor can a job that is not kept be downloaded without that turn.
    let because = only_because(&report["sources"]["ci"]["not_downloaded"]);
    assert!(because.contains("listing.lock"), "{because}");
    assert_eq!(desk.served(), [""; 0]);
    std::fs::remove_dir(&lock).expect("the lock's place is cleared");

    // Asked to list again with no `gh` to ask.
    let gh = desk.path().join("bin/gh").display().to_string();
    let missing = desk.path().join("bin/absent").display().to_string();
    desk.set("ONEVCS_GH", &missing);
    let refreshed = [&asked[..], &["--refresh"]].concat();
    let report = desk.report(&refreshed);
    let because = kept_answers(&report);
    assert!(because.contains("bin/absent"), "{because}");
    assert_eq!(report["sources"]["requests"]["sent"], 0);
    desk.set("ONEVCS_GH", &gh);

    // And asked of a GitHub that refuses without saying why.
    desk.prints(&page("acme/alpha", 1), "HTTP/2.0 404 Not Found\r\n\r\n{}");
    let because = kept_answers(&desk.report(&refreshed));
    assert!(because.contains("GitHub answered HTTP 404"), "{because}");
}

#[test]
fn account_lookups_stop_at_sixty_and_the_next_report_asks_for_the_tokens_left() {
    let desk = Desk::new();
    let reset = now() - 3 * HOUR;
    let span = (reset - 3000, reset - 300);
    let tokens: Vec<host::Token> = (0..62)
        .map(|at| pat(Box::leak(format!("person-{at}").into_boxed_str())))
        .collect();
    for (at, token) in tokens.iter().enumerate() {
        desk.keep(&climbing(*token, 1, span, &core(10, reset), |_, _| {}));
        desk.names(*token, at as u64 + 1, &format!("person-{at}"));
    }
    desk.signed_in_to_each(&tokens);
    desk.lists("acme/alpha", &[vec![]]);
    let unasked = || {
        let of = |token: &&host::Token| !desk.owner_path(**token).exists();
        tokens.iter().filter(of).count()
    };
    let window_arg = reset.to_string();
    let asked = ["--window", &window_arg, "--ci", "acme/alpha"];
    let accounts = |report: &Value| {
        let named = |section: &&Value| section["owner"]["kind"] == "account";
        let sections = list(&window(report)["sections"]);
        assert_eq!(sections.len(), 62);
        sections.iter().filter(named).count()
    };

    let report = desk.json(&asked);
    let requests = &report["sources"]["requests"];
    assert_eq!(requests["account_lookups"], 60);
    assert_eq!(requests["sent"], 60);
    assert_eq!(desk.served(), ["user"; 60], "and nothing of CI's");
    assert_eq!(accounts(&report), 60);
    assert_eq!(unasked(), 2, "no attempt is written for one not asked");
    let because = only_because(&report["sources"]["ci"]["not_listed"]);
    assert!(because.contains("60 requests"), "{because}");

    let report = desk.json(&asked);
    let listing = page("acme/alpha", 1);
    assert_eq!(desk.served(), ["user", "user", listing.as_str()]);
    assert_eq!(accounts(&report), 62);
    assert_eq!(unasked(), 0);
    assert_eq!(report["sources"]["ci"]["not_listed"], json!([]));
}

#[test]
fn a_search_for_the_last_exhausted_window_says_what_it_could_not_read() {
    let desk = Desk::new();
    let mine = pat("mine");
    let counted = |report: &Value, lines: u64| {
        assert_eq!(report["sources"]["unreadable"], lines);
        let said = strings(&report["statements"]).join("\n");
        let unread = format!("{lines} of the records asked for could not be read");
        assert_eq!(said.contains(&unread), lines > 0, "{said}");
        said
    };
    let asked = ["--window", "last-exhausted"];
    // What the torn line said is anybody's guess, a window running out included.
    desk.keep(&[call(mine, at(now() - 5 * HOUR))]);
    counted(&desk.report(&asked), 0);
    let recent = tree(&desk.store().join("records"));
    assert_eq!(recent.len(), 1);
    let mut text = std::fs::read_to_string(&recent[0]).expect("records");
    text.push_str("torn\n");
    std::fs::write(&recent[0], text).expect("a torn line");
    let report = desk.report(&asked);
    assert_eq!(report["windows"], json!([]));
    let said = counted(&report, 1);
    assert!(said.contains("recorded no exhausted window"), "{said}");

    // An earlier window that did run out is answered, the line after it still counted.
    let reset = now() - 48 * HOUR;
    let span = (reset - 3000, reset - 300);
    desk.keep(&climbing(mine, 10, span, &core(5000, reset), |_, _| {}));
    let report = desk.report(&asked);
    assert_eq!(window(&report)["reset"], reset);
    assert_eq!(
        figures(credential(window(&report), mine)),
        exact(5000, 10, 4990)
    );
    counted(&report, 1);
    // Asked for by its reset, nothing that far on is read.
    counted(&desk.report(&["--window", &reset.to_string()]), 0);
    assert_eq!(desk.served(), [""; 0]);
}

#[test]
fn an_account_file_nothing_can_read_is_named_and_its_token_never_asked_about() {
    let desk = Desk::new();
    let (mine, reset) = an_ended_window(&desk);
    desk.names(mine, 1, "dana");
    desk.signed_in("dana", mine);
    let window_arg = reset.to_string();
    let asked = ["--window", window_arg.as_str()];
    let named = |why: &str| {
        let report = desk.report(&asked);
        credential(window(&report), mine);
        let said = strings(&report["statements"]).join("\n");
        assert!(said.contains(why), "{why}: {said}");
        assert!(said.contains(&mine.fingerprint()), "{said}");
        assert_eq!(desk.served(), [""; 0], "{why}");
    };
    desk.knows(mine, 1, "dana");
    let kept = desk.owner(mine);
    for (key, value, why) in [
        ("schema_version", json!(2), "schema_version 2"),
        ("attempts", json!(0), "attempts 0"),
        ("attempts", json!(4), "attempts 4"),
        ("last_attempt_at", json!("yesterday"), "not an account file"),
    ] {
        let mut other = kept.clone();
        other[key] = value;
        desk.owner_file(mine, &other);
        named(why);
    }
    desk.owner_file(mine, &kept);
    permit(&desk.owner_path(mine), 0o000);
    named("cannot read ");
    permit(&desk.owner_path(mine), 0o644);

    // One damaged after the lookup was found due, while `gh` was handing over the token.
    std::fs::remove_file(desk.owner_path(mine)).expect("the file goes");
    desk.before_each_answer(&format!(
        "printf '{{' > '{}'",
        desk.owner_path(mine).display()
    ));
    named("not an account file");
    desk.before_each_answer("");
    std::fs::remove_file(desk.owner_path(mine)).expect("a person deletes it");
    account(window(&desk.report(&asked)), "dana");
    assert_eq!(lookups(&desk), 1);
}

#[test]
fn gh_is_asked_for_its_active_token_where_its_configuration_lists_no_account() {
    let others = "git.example.com:\n    users:\n        dana:\n";
    for hosts in [
        others,
        "github.com:\n    user: dana\n",
        "github.com:\n    users: 3\n",
        "{",
    ] {
        let desk = Desk::new();
        let (mine, reset) = an_ended_window(&desk);
        desk.names(mine, 1, "dana");
        desk.signed_in("active", mine);
        let listed = desk.path().join(".config/gh/hosts.yml");
        std::fs::write(listed, hosts).expect("hosts.yml");
        let report = desk.json(&["--window", &reset.to_string()]);
        account(window(&report), "dana");
        assert_eq!(lookups(&desk), 1, "{hosts}");
    }
}

#[test]
fn ci_fetch_names_each_artifact_whose_name_or_archive_is_damaged() {
    let desk = Desk::new();
    let (mine, reset) = an_ended_window(&desk);
    let (first, last) = (reset - 3000, reset - 300);
    let entry = "records/2026-01-01/00.jsonl";
    let whole = archive(entry, b"{}");
    // The entry's own header, then what follows that header's 30 bytes and the name, then
    // the name.
    let mut headless = whole.clone();
    headless[0] = 0;
    let mut torn = whole.clone();
    torn[30 + entry.len()] ^= 0xff;
    let mut unnamed = archive("records/2026-01-01/é.jsonl", b"{}");
    for at in 0..unnamed.len() - 1 {
        if unnamed[at..].starts_with("é".as_bytes()) {
            unnamed[at] = 0xff;
        }
    }
    let strays = archive_of(&[
        ("notes", b"x"),
        ("records", b"x"),
        ("records/00.jsonl", b"x"),
    ]);
    let damaged: Vec<Artifact> = [&headless, &torn, &unnamed, &strays]
        .iter()
        .zip(10..)
        .map(|(bytes, id)| {
            let name = Artifact::job_name(&id.to_string(), "build", (first, last));
            Artifact::named(id, &name, reset - 200).holding(bytes)
        })
        .collect();
    let misnamed: Vec<Artifact> = [
        format!("github-usage-{first}"),
        format!("github-usage-{first}-soon-1-1-build"),
        format!("github-usage-{first}-{last}"),
        format!("github-usage-{first}-{last}-"),
        format!("github-usage-{last}-{first}-1-1-build"),
    ]
    .iter()
    .zip(20..)
    .map(|(name, id)| Artifact::named(id, name, reset - 200))
    .collect();
    desk.lists("acme/alpha", &[damaged, misnamed]);
    let report = desk.json(&["--window", &reset.to_string(), "--ci", "acme/alpha"]);
    let archives = |path: &String| path.ends_with("/zip");
    assert_eq!(
        desk.served().into_iter().filter(archives).count(),
        4,
        "none is asked for by a name that says nothing"
    );
    let undone = list(&report["sources"]["ci"]["not_downloaded"]);
    let of = |why: &str| {
        let says = |one: &&Value| one["because"].as_str().expect("why").contains(why);
        undone.iter().filter(says).count()
    };
    assert_eq!(undone.len(), 9, "{undone:#?}");
    assert_eq!(
        of("it is not an archive of usage records"),
        4,
        "{undone:#?}"
    );
    assert_eq!(of("it holds no record file"), 2, "{undone:#?}");
    assert_eq!(
        of("does not say when its calls were made"),
        5,
        "{undone:#?}"
    );
    assert_eq!(
        figures(credential(window(&report), mine)),
        exact(500, 10, 490)
    );
}

#[test]
fn ci_fetch_of_registered_repositories_passes_over_other_hosts_and_refuses_a_registry_it_cannot_read(
) {
    let desk = Desk::new();
    let (mine, reset) = an_ended_window(&desk);
    desk.registers("acme/alpha");
    desk.registers_from("gitlab.com", "acme/beta");
    desk.lists("acme/alpha", &[vec![five_calls(mine, reset, 1)]]);
    desk.served();
    let window_arg = reset.to_string();
    let asked = ["--window", &window_arg, "--ci", "registered"];
    let report = desk.report(&asked);
    let listed = list(&report["sources"]["ci"]["repositories"]);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["repository"], "acme/alpha");
    assert_eq!(report["sources"]["ci"]["not_listed"], json!([]));
    assert_eq!(
        desk.served(),
        [page("acme/alpha", 1), zip_of("acme/alpha", 1)]
    );

    let registry = desk.path().join("home/registry.json");
    std::fs::write(&registry, "{").expect("a damaged registry");
    desk.onevcs()
        .args(["usage", "report"])
        .args(asked)
        .assert()
        .code(2)
        .stderr(predicates::str::contains("registry.json"));
    assert_eq!(desk.served(), [""; 0]);
}

#[test]
fn a_call_naming_no_token_or_repository_and_a_job_silent_in_the_window_are_shown_as_that() {
    let desk = Desk::new();
    let mine = pat("mine");
    let reset = now() + 1800;
    let span = (now() - 900, now() - 60);
    let mut made = climbing(mine, 3, span, &core(50, reset), |_, record| {
        record.repository = None;
    });
    // Beside its `core` window, a query nothing read a limit off.
    made.extend(calls(mine, 1, span, |_, record| {
        graphql(record, 1, CostBasis::Reported);
    }));
    made.extend(climbing(mine, 1, span, &core(9, reset), |_, record| {
        record.credential = None;
    }));
    desk.keep(&made);
    // Its name spans the window, and its one call was made long before it.
    let before = (now() - 9 * HOUR, now() - 9 * HOUR + 60);
    let its = calls(mine, 1, before, |_, _| {});
    let mut silent = Artifact::of(1, &job("acme/alpha", "build", "1"), its, now() - 30);
    silent.name = Artifact::job_name("1", "build", (before.0, now() - 60));
    desk.lists("acme/alpha", &[vec![silent]]);
    // The signed-in token is asked about: what nobody's token read says nothing of it.
    desk.names(mine, 1, "dana");
    desk.set("GH_TOKEN", &mine.value());

    let asked = ["--ci", "acme/alpha", "--by", "repository"];
    let report = desk.report(&asked);
    let answered = window(&report);
    let dana = account(answered, "dana");
    assert_eq!(figures(dana), exact(50, 3, 47));
    assert_eq!(rows(&dana["answered"], "repository"), [(Value::Null, 3)]);
    let queries = account_of(answered, "dana", "graphql");
    assert_eq!(queries["answered"]["calls"], 1);
    assert_eq!(queries["total"], Value::Null);
    let by_reset = desk.report(&["--window", &reset.to_string(), "--by", "repository"]);
    assert_eq!(
        account_of(window(&by_reset), "dana", "graphql")["answered"],
        queries["answered"]
    );
    let unidentified = |section: &&Value| section["owner"]["kind"] == "unidentified";
    let nobody_s: Vec<&Value> = list(&answered["sections"])
        .iter()
        .filter(unidentified)
        .collect();
    assert_eq!(nobody_s.len(), 1);
    assert_eq!(figures(nobody_s[0]), exact(9, 1, 8));
    assert_eq!(report["sources"]["ci"]["jobs"][0]["job"], Value::Null);
    let human = desk.human(&asked);
    for said in [
        "unidentified: calls whose token could not be read",
        "acme/alpha · no record near this window",
        "over 1 call\n",
        "(none named)",
    ] {
        assert!(human.contains(said), "{said} in {human}");
    }
}

#[test]
fn a_range_of_times_is_the_range_of_their_epoch_seconds() {
    let desk = Desk::new();
    let (mine, reset) = an_ended_window(&desk);
    let seconds = format!("{}..{}", reset - 1800, reset - 600);
    let times = format!("{}..{}", stamp(reset - 1800), stamp(reset - 600));
    let report = desk.report(&["--window", &times]);
    assert_eq!(
        figures(credential(window(&report), mine)),
        exact(500, 10, 490)
    );
    assert_eq!(report, desk.report(&["--window", &seconds]));
    for wrong in ["1969-12-31T00:00:00Z..100", "soon..100"] {
        desk.onevcs()
            .args(["usage", "report", "--window", wrong])
            .assert()
            .code(2)
            .stderr(predicates::str::contains("an RFC 3339 time"));
    }
}

#[test]
fn ci_fetch_counts_damaged_records_of_an_archive_beside_the_ones_that_read() {
    let desk = Desk::new();
    let mine = pat("mine");
    let reset = (now() - 5 * HOUR) / HOUR * HOUR;
    let span = (reset - 3000, reset - 300);
    desk.keep(&climbing(mine, 10, span, &core(500, reset), |_, _| {}));
    let torn = five_calls(mine, reset, 1);
    let cut_short = five_calls(mine, reset, 2);
    let (name, mut lines) = torn.hour();
    lines.extend(b"torn\n");
    let late = name.replace(".jsonl", ".late-1.jsonl");
    let hour_before = at(reset - 2 * HOUR);
    let garbage = format!(
        "records/{}/{:02}.jsonl.gz",
        hour_before.date(),
        hour_before.hour()
    );
    let torn = torn.holding(&archive_of(&[
        (&name, &lines),
        (&late, b"{}\n"),
        (&garbage, b"not compressed"),
    ]));
    // Its lines are whole; what a compressed file ends with is not there.
    let (name, lines) = cut_short.hour();
    let packed = gzip(&lines);
    let cut_short = cut_short.holding(&archive(&format!("{name}.gz"), &packed[..packed.len() - 8]));
    desk.lists("acme/alpha", &[vec![cut_short, torn]]);

    let window_arg = reset.to_string();
    let asked = ["--window", &window_arg, "--ci", "acme/alpha", "--by", "ci"];
    for (read, sent) in [("fetched", 3), ("from the cache", 0)] {
        let report = desk.json(&asked);
        assert_eq!(desk.served().len(), sent, "{read}");
        let section = credential(window(&report), mine);
        assert_eq!(figures(section), exact(500, 20, 480), "{read}");
        let jobs = rows(&section["answered"], "ci");
        let counted: Vec<u64> = jobs.iter().map(|(_, calls)| *calls).collect();
        assert_eq!(counted, [10, 5, 5], "{read}");
        let ci = &report["sources"]["ci"];
        assert_eq!(list(&ci["jobs"]).len(), 2, "{read}");
        assert_eq!(ci["not_downloaded"], json!([]), "{read}");
        // The torn line, the late file's, the hour that never was compressed and the one
        // that breaks off.
        assert_eq!(report["sources"]["unreadable"], 4, "{read}");
        let warning = "4 of the records asked for could not be read and are in no figure";
        let said = strings(&report["statements"]).join("\n");
        assert!(said.contains(warning), "{read}: {said}");
        let human = desk.human(&asked);
        assert!(human.contains(warning), "{read}: {human}");
        assert_eq!(desk.served(), [""; 0], "{read}");
    }
}

#[test]
fn calls_are_grouped_by_exactly_the_label_keys_a_record_keeps() {
    let of_length = |length: usize| "k".repeat(length);
    let mut keys: Vec<String> = (0..=66).map(of_length).collect();
    for character in (0..=0x17f).filter_map(char::from_u32) {
        keys.extend([character.to_string(), format!("k{character}")]);
        keys.push(format!("{character}k"));
        // The bound is on bytes, whatever they spell.
        keys.push(format!("{}{character}", of_length(63)));
    }
    let labels: Vec<(&str, &str)> = keys.iter().map(|key| (key.as_str(), "v")).collect();
    let kept = onevcs_usage::with_labels(&labels, onevcs_usage::labels);
    for key in &keys {
        let grouped = format!("label:{key}").parse::<onevcs::usage::Dimension>();
        assert_eq!(grouped.is_ok(), kept.contains_key(key), "{key:?}");
    }
    assert!(kept.contains_key("k.") && !kept.contains_key(".k"));

    let desk = Desk::new();
    let mine = pat("mine");
    let reset = now() - 3 * HOUR;
    let span = (reset - 3000, reset - 300);
    let made = climbing(mine, 4, span, &core(500, reset), |_, _| {});
    let (longest, over) = (of_length(64), of_length(65));
    onevcs_usage::with_labels(&[(&longest, "in"), (&over, "out")], || desk.keep(&made));
    let window_arg = reset.to_string();
    let by = format!("label:{longest}");
    let report = desk.report(&["--window", &window_arg, "--by", &by]);
    let section = credential(window(&report), mine);
    assert_eq!(rows(&section["answered"], &by), [row("in", 4)]);
    let refused = desk
        .onevcs()
        .args(["usage", "report", "--window", &window_arg])
        .args(["--by", &format!("label:{over}")])
        .output()
        .expect("the binary runs");
    assert_eq!(refused.status.code(), Some(2));
    let said = String::from_utf8_lossy(&refused.stderr);
    assert!(said.contains("is not a label key"), "{said}");
}

/// Calls of `n` routes, so that each record is one of a kind, over the hour that was under
/// way `hours` ago, the last of them reading `top` of a window that reset as it ended.
fn an_hour_of(token: host::Token, n: usize, hours: i64, top: u32) -> Vec<Record> {
    let begins = now().div_euclid(HOUR) * HOUR - hours * HOUR;
    let reset = core(top, begins + HOUR);
    climbing(
        token,
        n,
        (begins + 60, begins + 3000),
        &reset,
        |at, record| {
            record.route = format!("/made/{hours}/{at}");
        },
    )
}

/// Each route `desk`'s store reads back, one for every record, sorted.
fn routes(desk: &Desk) -> Vec<String> {
    let mut routes: Vec<String> = desk
        .records()
        .into_iter()
        .map(|record| record.route)
        .collect();
    routes.sort();
    routes
}

fn routes_of(records: &[Record]) -> Vec<String> {
    let mut routes: Vec<String> = records.iter().map(|record| record.route.clone()).collect();
    routes.sort();
    routes
}

/// The artifact `id` of a job of `acme/alpha`, its five calls in the window ending at `reset`.
fn a_job_s(token: host::Token, id: u64, reset: i64) -> Artifact {
    let span = (reset - 3000, reset - 60);
    let its = climbing(token, 5, span, &core(400, reset), |_, _| {});
    let ci = job("acme/alpha", "build", &id.to_string());
    Artifact::of(id, &ci, its, reset - 30)
}

/// A `gh` in every place this desk's `onevcs` could find one, which writes down that it ran.
fn any_gh_is_written_down(desk: &Desk) -> impl Fn() -> bool {
    let ran = desk.path().join("a-gh-ran");
    let trap = format!("#!/bin/sh\n: > '{}'\nexit 1\n", ran.display());
    std::fs::write(desk.path().join("bin/gh"), trap).expect("a gh");
    let path = std::env::var("PATH").expect("a PATH");
    let bin = desk.path().join("bin");
    desk.set("PATH", &format!("{}:{path}", bin.display()));
    move || ran.exists()
}

#[test]
fn compaction_keeps_thirty_days_of_records_and_nothing_made_of_them() {
    clear_of_the_hour_s_end();
    let desk = Desk::new();
    let mine = pat("mine");
    let remote = std::net::TcpListener::bind("127.0.0.1:0").expect("a git remote");
    remote
        .set_nonblocking(true)
        .expect("a remote that is asked");
    let address = remote.local_addr().expect("its address").to_string();
    desk.registers_from(&address, "acme/alpha");

    // A request recorded now leaves the credential `gh` answered with, and no compaction.
    desk.shows_its_requests();
    desk.answers("repos/acme/alpha/pulls", "[]");
    desk.signed_in("dana", mine);
    desk.set(
        "ONEVCS_USAGE_REAL_GH",
        &desk.path().join("bin/gh").display().to_string(),
    );
    let asked = desk
        .running(&["gh", "api", "repos/acme/alpha/pulls"])
        .output();
    assert!(asked.expect("the binary runs").status.success());
    assert!(!desk.store().join("compaction.json").exists());
    desk.knows(mine, 1, "dana");

    // Two jobs' records, one of which GitHub then lets go.
    let reset = now() - 2 * HOUR;
    let its = |id: u64| {
        let records = climbing(
            mine,
            3,
            (reset - 900, reset - 60),
            &core(9, reset),
            |_, _| {},
        );
        let ci = job("acme/alpha", "build", &id.to_string());
        Artifact::of(id, &ci, records, reset - 30)
    };
    desk.lists("acme/alpha", &[vec![its(2), its(1)]]);
    desk.json(&["--window", &reset.to_string(), "--ci", "acme/alpha"]);
    let cache = desk.store().join("ci-cache/acme/alpha");
    desk.lets_go_of(1);

    // Records of more than a year: the hour still plain and the one just past it, the last
    // day kept and the first that is not.
    desk.keep(&an_hour_of(mine, 4, 1, 40));
    desk.keep_aged(1, &an_hour_of(mine, 4, 23, 40));
    for hours in [25, 30] {
        desk.keep_aged(1, &an_hour_of(mine, 4, hours - 1, 40));
    }
    for days in [3, 10, 30, 31, 32, 60, 200, 400] {
        desk.keep_aged(days, &an_hour_of(mine, 4, 0, 40));
        // Written days late, in a file of its own.
        desk.keep(&an_hour_of(mine, 1, days * 24, 7));
    }
    let today = now().div_euclid(host::DAY);
    let hour = now().div_euclid(HOUR);

    let gh_ran = any_gh_is_written_down(&desk);
    desk.served();
    while remote.accept().is_ok() {}
    let everything = files(desk.path());
    let before = files(&desk.store());
    let said = desk.compacts();
    let after = files(&desk.store());
    assert_eq!(now().div_euclid(host::DAY), today, "the days counted from");

    let mut expected = std::collections::BTreeMap::new();
    let (mut compressed, mut days_deleted) = (0, std::collections::BTreeSet::new());
    for (name, (holds, _)) in &before {
        let path = name.to_str().expect("a name");
        let Some(of_an_hour) = path.strip_prefix("records/") else {
            if !path.starts_with("ci-cache/acme/alpha/1/") {
                expected.insert(path.to_owned(), holds.clone());
            }
            continue;
        };
        let (day, file) = of_an_hour.split_once('/').expect("a day and its file");
        let begins = format!("{day}T{}:00:00Z", &file[..2]);
        let begins =
            time::OffsetDateTime::parse(&begins, &time::format_description::well_known::Rfc3339)
                .expect("an hour")
                .unix_timestamp();
        if today - begins.div_euclid(host::DAY) > 30 {
            days_deleted.insert(day.to_owned());
        } else if hour - begins.div_euclid(HOUR) > 48 && !file.contains("late") {
            compressed += 1;
            expected.insert(format!("{path}.gz"), holds.clone());
        } else {
            expected.insert(path.to_owned(), holds.clone());
        }
    }
    assert_eq!(days_deleted.len(), 5, "{days_deleted:?}");
    assert!(compressed >= 4, "{compressed}");
    let plain: Vec<&String> = expected
        .keys()
        .filter(|path| path.starts_with("records/") && path.ends_with(".jsonl"))
        .collect();
    let late = plain.iter().filter(|path| path.contains(".late-")).count();
    assert_eq!(late, 3, "one written late in each day kept: {plain:?}");
    assert!(
        plain.len() - late >= 2,
        "an hour is plain for 48: {plain:?}"
    );
    assert_eq!(
        said,
        format!("hours compressed: {compressed}; days deleted: 5; CI artifacts deleted: 1\n")
    );
    let operational = ["compaction.json", "compaction.json.lock", "compaction.lock"];
    let left: std::collections::BTreeMap<String, Vec<u8>> = after
        .iter()
        .map(|(name, (holds, _))| (name.to_str().expect("a name").to_owned(), holds))
        .filter(|(name, _)| !operational.contains(&name.as_str()))
        .map(|(name, holds)| {
            let is_new = name.ends_with(".gz");
            (name, if is_new { gunzip(holds) } else { holds.clone() })
        })
        .collect();
    assert_eq!(
        left.keys().collect::<Vec<_>>(),
        expected.keys().collect::<Vec<_>>(),
        "what the store holds, and nothing made of its records"
    );
    // A lock's file says who held it last.
    let written = left.iter().filter(|(name, _)| !name.ends_with(".lock"));
    for (name, holds) in written {
        let [left, expected] = [holds, &expected[name]].map(|it| String::from_utf8_lossy(it));
        assert_eq!(left, expected, "{name} is as it was written");
    }
    for kept in ["owners/", "credential/", "ci-cache/acme/alpha/listing.json"] {
        let of = |files: &Files| {
            let named = |name: &&std::path::PathBuf| name.to_string_lossy().starts_with(kept);
            let found: Vec<_> = files.keys().filter(named).cloned().collect();
            found
                .into_iter()
                .map(|name| (files[&name].clone(), name))
                .collect::<Vec<_>>()
        };
        assert!(!of(&before).is_empty(), "{kept} was there to keep");
        assert_eq!(of(&after), of(&before), "{kept} is not written again");
    }
    assert!(cache.join("2/records").is_dir());
    assert!(!cache.join("1").exists());

    let state = desk.state();
    of_the_documented_version(&state, "compaction");
    let mut documented = documented_usage("compaction");
    let spelled = documented.as_object_mut().expect("an object");
    spelled.remove("started_at").expect("what finishing clears");
    assert_eq!(keys(&state), keys(&documented));

    assert!(!gh_ran(), "a compaction starts no gh");
    assert_eq!(desk.served(), [""; 0]);
    assert!(remote.accept().is_err(), "and asks no git remote");
    let mut outside = everything;
    let store = desk.store();
    let store = store.strip_prefix(desk.path()).expect("the desk's store");
    outside.retain(|name, _| !name.starts_with(store));
    let mut outside_after = files(desk.path());
    outside_after.retain(|name, _| !name.starts_with(store));
    assert_eq!(
        outside_after, outside,
        "nothing is written outside the store"
    );

    // Run again, there is nothing left to do.
    let nothing = "hours compressed: 0; days deleted: 0; CI artifacts deleted: 0\n";
    assert_eq!(desk.compacts(), nothing);
    let mut again = files(&desk.store());
    let mut after = after;
    for files in [&mut again, &mut after] {
        files.retain(|name, _| !operational.contains(&name.to_str().expect("a name")));
    }
    assert_eq!(again, after);
}

/// A desk whose `gh` shows its requests, holding an hour's records three days old.
fn a_recording_desk() -> (Desk, std::path::PathBuf) {
    let desk = Desk::new();
    desk.shows_its_requests();
    desk.answers("repos/acme/alpha/pulls", "[]");
    desk.set(
        "ONEVCS_USAGE_REAL_GH",
        &desk.path().join("bin/gh").display().to_string(),
    );
    desk.keep_aged(3, &an_hour_of(pat("mine"), 4, 1, 40));
    let hours = tree(&desk.store().join("records"));
    assert_eq!(hours.len(), 1);
    (desk, hours[0].clone())
}

/// Has an `onevcs` record one request, with whatever `desk` has set.
fn records_a_request(desk: &Desk) {
    let before = desk.records().len();
    let recorded = desk
        .running(&["gh", "api", "repos/acme/alpha/pulls"])
        .output()
        .expect("the binary runs");
    assert!(recorded.status.success(), "{recorded:?}");
    assert_eq!(desk.records().len(), before + 1);
}

#[test]
fn compaction_is_started_by_whoever_records_once_the_last_is_a_day_old() {
    let ago = |seconds: i64| stamp(now() - seconds);
    let minute = 60;
    let versioned = |mut state: Value| {
        if state["schema_version"].is_null() {
            state["schema_version"] = 1.into();
        }
        state.to_string()
    };
    for (said, is_due) in [
        (versioned(json!({"compacted_at": ago(24 * HOUR)})), true),
        (
            versioned(json!({"compacted_at": ago(24 * HOUR - 5 * minute)})),
            false,
        ),
        // One started earlier has had its hour, or has not.
        (
            versioned(json!({"compacted_at": ago(70 * HOUR), "started_at": ago(HOUR)})),
            true,
        ),
        (
            versioned(json!({"compacted_at": ago(70 * HOUR), "started_at": ago(50 * minute)})),
            false,
        ),
        // Never compacted, and what a wrong clock wrote.
        (versioned(json!({})), true),
        (versioned(json!({"compacted_at": ago(-HOUR)})), true),
        // What says nothing this build can read.
        ("{\"schema_ver".to_owned(), true),
        (versioned(json!({"compacted_at": "yesterday"})), true),
        (
            versioned(json!({"compacted_at": ago(70 * HOUR), "started_at": "just now"})),
            true,
        ),
        // Another build's, which this one does not read.
        (
            versioned(json!({"schema_version": 2, "compacted_at": ago(minute)})),
            true,
        ),
    ] {
        let (desk, hour) = a_recording_desk();
        desk.says_of_compaction(&said);
        records_a_request(&desk);
        if is_due {
            // It is not waited for, so it may still be at it.
            until("the store is compacted", || {
                desk.state()["started_at"].is_null()
            });
            assert!(!hour.exists(), "{said}");
            assert!(hour.with_extension("jsonl.gz").exists(), "{said}");
        } else {
            // Starting one is written down before whoever records goes on.
            let state = desk.state().to_string();
            assert_eq!(state, said, "none is started");
            assert!(hour.exists());
        }
    }
}

#[test]
fn compaction_is_started_in_the_store_a_relative_path_names() {
    let (desk, hour) = a_recording_desk();
    let store = desk.store();
    let relative = store.strip_prefix(desk.path()).expect("under the desk");
    desk.set(onevcs_usage::DIR_ENV, &relative.display().to_string());
    records_a_request(&desk);
    until("the store is compacted", || {
        desk.state()["compacted_at"].is_string()
    });
    assert!(hour.with_extension("jsonl.gz").exists());
}

#[test]
#[cfg(target_os = "linux")]
fn compaction_found_due_by_two_recorders_at_once_is_started_by_one() {
    let (desk, hour) = a_recording_desk();
    desk.was_compacted(now() - 25 * HOUR);
    let due = desk.state();
    let ask = ["gh", "api", "repos/acme/alpha/pulls"];
    let mut first = desk.running(&ask);
    let held = Held::at(&mut first, "rename", "/compaction.json");
    let mut second = desk.running(&ask);
    for (name, value) in first.get_envs() {
        if let Some(value) = value {
            second.env(name, value);
        }
    }
    let mut first = first.spawn().expect("the binary runs");
    assert_eq!(held.reached(), first.id(), "about to say it starts one");
    let second = second.output().expect("the binary runs");
    assert!(second.status.success(), "{second:?}");
    assert_eq!(desk.state(), due, "the second starts none");
    assert!(hour.exists());
    held.let_go();
    assert!(first.wait().expect("it ends").success());
    until("the store is compacted", || {
        desk.state()["started_at"].is_null() && working_in(&desk.store()).is_empty()
    });
    assert!(!hour.exists());
    // Said once by the one that started it and once by the one compaction, finished.
    assert_eq!(held.renames_begun("/compaction.json").len(), 2);
    assert_eq!(desk.records().len(), 6);
}

#[test]
fn compaction_is_started_in_no_store_with_nothing_to_do_and_by_nothing_but_onevcs() {
    // A store this young has no hour to compress.
    let desk = a_recording_desk().0;
    std::fs::remove_dir_all(desk.store()).expect("a store that is new");
    records_a_request(&desk);
    assert!(!desk.store().join("compaction.json").exists());

    // Nor has one whose only old record was written late: that file is left as it is.
    desk.keep(&an_hour_of(pat("mine"), 1, 72, 7));
    records_a_request(&desk);
    assert!(!desk.store().join("compaction.json").exists());
    // A day to delete is something to do, whatever it holds.
    desk.keep(&an_hour_of(pat("mine"), 1, 40 * 24, 7));
    let recorded = desk
        .running(&["gh", "api", "repos/acme/alpha/pulls"])
        .output();
    assert!(recorded.expect("the binary runs").status.success());
    until("the store is compacted", || {
        desk.store().join("compaction.json").exists() && desk.state()["started_at"].is_null()
    });
    assert_eq!(desk.records().len(), 4);

    // An hour that is a link is none of the store's, and nothing a compaction would do.
    let (desk, hour) = a_recording_desk();
    let elsewhere = desk.path().join("elsewhere");
    std::fs::rename(&hour, &elsewhere).expect("an hour kept elsewhere");
    std::os::unix::fs::symlink(&elsewhere, &hour).expect("a link");
    records_a_request(&desk);
    assert!(!desk.store().join("compaction.json").exists());

    // A program of another name has no such command, as one that links the library has not.
    let (desk, hour) = a_recording_desk();
    let other = desk.path().join("bin/links-the-library");
    std::fs::copy(desk.onevcs().get_program(), &other).expect("another program");
    let named = desk.running(&["gh", "api", "repos/acme/alpha/pulls"]);
    let mut command = std::process::Command::new(&other);
    command.env_clear().args(named.get_args());
    command.envs(
        named
            .get_envs()
            .filter_map(|(name, value)| Some((name, value?))),
    );
    let ended = command.output().expect("it runs");
    assert!(ended.status.success(), "{ended:?}");
    assert_eq!(desk.records().len(), 5);
    assert!(!desk.store().join("compaction.json").exists());
    assert!(hour.exists());

    // Nor is there anything to compact where nothing was ever recorded, or no store to name.
    let desk = Desk::new();
    let nothing = "hours compressed: 0; days deleted: 0; CI artifacts deleted: 0\n";
    assert_eq!(desk.compacts(), nothing);
    assert!(!desk.store().exists(), "and it makes no store");
    desk.set(onevcs_usage::DIR_ENV, "");
    let refused = desk.compaction().output().expect("the binary runs");
    assert_eq!(refused.status.code(), Some(2));
    let said = String::from_utf8_lossy(&refused.stderr);
    assert!(
        said.contains("no usage store to compact: ONEVCS_USAGE_DIR"),
        "{said}"
    );
}

#[test]
fn compaction_that_cannot_be_started_costs_a_request_nothing_and_is_not_tried_at_each() {
    // Nowhere to write down that one was started, so none is.
    let (desk, hour) = a_recording_desk();
    permit(&desk.store(), 0o555);
    records_a_request(&desk);
    permit(&desk.store(), 0o755);
    assert!(!desk.store().join("compaction.json").exists());
    assert!(hour.exists());

    // An `onevcs` that can no longer be run by the time its `gh` has ended.
    let (desk, hour) = a_recording_desk();
    desk.was_compacted(now() - 25 * HOUR);
    let before = desk.state();
    let onevcs = desk.path().join("bin/onevcs");
    std::fs::copy(desk.onevcs().get_program(), &onevcs).expect("an onevcs");
    desk.before_each_answer(&format!("chmod 644 '{}'", onevcs.display()));
    let wrapped = desk.path().join("bin/wrapped");
    desk.set("ONEVCS_USAGE_REAL_GH", &wrapped.display().to_string());
    let mut stamped = Vec::new();
    for _ in 0..2 {
        permit(&onevcs, 0o755);
        let recording = desk.running(&["gh", "api", "repos/acme/alpha/pulls"]);
        let mut command = std::process::Command::new(&onevcs);
        command.env_clear().args(recording.get_args());
        command.envs(
            recording
                .get_envs()
                .filter_map(|(name, value)| Some((name, value?))),
        );
        let ended = command.output().expect("it runs");
        assert!(ended.status.success(), "{ended:?}");
        assert_eq!(ended.stderr, b"", "nobody is told");
        stamped.push(desk.state());
    }
    assert_eq!(desk.records().len(), 6);
    assert!(hour.exists());
    of_the_documented_version(&stamped[0], "compaction");
    assert_eq!(keys(&stamped[0]), keys(&documented_usage("compaction")));
    assert!(stamped[0]["started_at"].is_string());
    assert_eq!(stamped[0]["compacted_at"], before["compacted_at"]);
    assert_eq!(stamped[1], stamped[0], "not tried again within the hour");
}

#[test]
fn compaction_does_all_it_can_and_says_what_it_could_not() {
    let desk = Desk::new();
    let mine = pat("mine");
    let mut all = Vec::new();
    for (days, hours) in [(3, 1), (4, 2), (40, 3)] {
        let records = an_hour_of(mine, 4, hours, 40);
        desk.keep_aged(days, &records);
        if days < 30 {
            all.extend(records);
        }
    }
    // Two artifacts GitHub has let go, and one whose file no longer says.
    let reset = now() - 2 * HOUR;
    let jobs = [8, 7, 6].map(|id| a_job_s(mine, id, reset));
    desk.lists("acme/alpha", &[jobs.to_vec()]);
    desk.json(&["--window", &reset.to_string(), "--ci", "acme/alpha"]);
    desk.lets_go_of(6);
    desk.lets_go_of(7);
    let unsaid = desk.kept(8);
    // llmlint: ignore[tests_mirror_real_usage] no interface damages a file the binary wrote, as a failing disk does.
    std::fs::write(unsaid.join("artifact.json"), "{}").expect("one that says nothing");
    desk.was_compacted(now() - 100 * HOUR);
    let state = desk.state();

    let hours: Vec<_> = tree(&desk.store().join("records"));
    let [gone, refusing, other] = &hours[..] else {
        panic!("three hours: {hours:?}");
    };
    let shut = [refusing.parent().expect("its day"), &desk.kept(6)];
    shut.iter().for_each(|directory| permit(directory, 0o555));
    let ended = desk.compaction().output().expect("the binary runs");
    shut.iter().for_each(|directory| permit(directory, 0o755));
    assert_eq!(ended.status.code(), Some(2));
    assert_eq!(ended.stdout, b"");
    let said = String::from_utf8_lossy(&ended.stderr);
    let named = format!("cannot compress {}", refusing.display());
    assert!(said.contains(&named), "{said}");
    assert!(!gone.exists() && !other.exists(), "the rest is done");
    assert!(refusing.exists());
    // One was emptied and could not be deleted, as if the compaction had ended there.
    assert!(!desk.kept(7).exists() && desk.kept(6).join("artifact.json").exists());
    assert!(tree(&desk.kept(6).join("records")).is_empty());
    assert_eq!(desk.state(), state, "and is not taken for a whole one");

    assert_eq!(
        desk.compacts(),
        "hours compressed: 1; days deleted: 0; CI artifacts deleted: 1\n"
    );
    assert!(!desk.kept(6).exists());
    assert_eq!(routes(&desk), routes_of(&all), "each record of a day kept");
    assert!(unsaid.exists(), "no artifact says it was let go");

    let (reader, closed) = std::io::pipe().expect("a pipe");
    drop(reader);
    let unheard = desk.compaction().stdout(closed).output();
    let unheard = unheard.expect("the binary runs");
    assert_eq!(unheard.status.code(), Some(2));
    let said = String::from_utf8_lossy(&unheard.stderr);
    assert!(
        said.contains("cannot write what the compaction did to standard output: "),
        "{said}"
    );
}

#[test]
fn compaction_s_retention_is_the_report_s_and_older_windows_are_answered_by_ci_alone() {
    let desk = Desk::new();
    let mine = pat("mine");
    desk.knows(mine, 1, "dana");
    let ended = |days: i64| now() - days * host::DAY;
    let window_of = |days: i64, n: usize, used: u32| {
        let reset = ended(days);
        climbing(
            mine,
            n,
            (reset - 3000, reset - 60),
            &core(used, reset),
            |_, _| {},
        )
    };
    // A window this machine ran out of, longer ago than it keeps, and a recent one.
    let mut spanned = std::collections::BTreeSet::new();
    for (days, used) in [(40, 5000), (20, 900)] {
        let recent = climbing(
            mine,
            10,
            (now() - HOUR - 3000, now() - HOUR - 60),
            &core(used, now() - HOUR),
            |_, _| {},
        );
        // Two days where its hour spans midnight, and whole days earlier as many.
        spanned.extend(
            recent
                .iter()
                .map(|call| hour_of(call.at.unix_timestamp()).0),
        );
        // As long before as puts its reset where `ended` says, an hour on.
        desk.keep_aged(days, &recent);
    }
    let (old, kept) = (ended(40) - HOUR, ended(20) - HOUR);
    let old_one = old.to_string();
    let of_ci = |days: i64| {
        let ci = job("acme/alpha", "build", "501");
        let mut records = window_of(days, 5, 300);
        for record in &mut records {
            record.at -= time::Duration::hours(1);
            let reading = record.rate_limit.as_mut().expect("a reading");
            reading.reset -= u32::try_from(HOUR).expect("an hour");
        }
        Artifact::of(7, &ci, records, ended(days) - HOUR)
    };

    let holds_none = "this machine's store keeps 30 days of records and holds none of";
    let said_of = |report: &Value| strings(&report["statements"]).join("\n");
    let says_nothing_of_it = |report: &Value| {
        let window = window(report);
        assert_eq!(
            window["sections"],
            json!([]),
            "no total, spend or remainder"
        );
        assert_eq!(window["other_windows"], json!([]));
        assert_eq!(window["nothing_recorded"]["total"], Value::Null);
        assert_eq!(window["nothing_recorded"]["remainder"], Value::Null);
        let because = window["nothing_recorded"]["because"].as_str().expect("why");
        assert!(
            because.contains("this machine's store holds no records of this window"),
            "{because}"
        );
        let said = said_of(report);
        assert!(
            said.contains(&format!("{holds_none} what was asked")),
            "{said}"
        );
        because.to_owned()
    };
    // The same before a compaction has deleted them and after.
    for is_compacted in [false, true] {
        if is_compacted {
            let deleted = format!("days deleted: {};", spanned.len());
            assert!(desk.compacts().contains(&deleted), "{deleted}");
            assert_eq!(desk.records().len(), 10);
        }
        says_nothing_of_it(&desk.report(&["--window", &old_one]));
        let report = desk.report(&["--window", "last-exhausted"]);
        assert_eq!(report["windows"], json!([]));

        // A range reaching back past them gives what is kept, and says what is not.
        let across = format!("{}..{}", old - HOUR, kept);
        let report = desk.report(&["--window", &across]);
        let section = account(window(&report), "dana");
        assert_eq!(figures(section), exact(900, 10, 890));
        let said = said_of(&report);
        assert!(said.contains(&format!("{holds_none} the part")), "{said}");
        // And one it keeps all of says nothing of it.
        let report = desk.report(&["--window", &kept.to_string()]);
        assert_eq!(
            figures(account(window(&report), "dana")),
            exact(900, 10, 890)
        );
        assert!(!said_of(&report).contains(holds_none));
    }

    desk.lists("acme/alpha", &[vec![of_ci(40)]]);
    let asked = [
        "--window",
        old_one.as_str(),
        "--ci",
        "acme/alpha",
        "--by",
        "ci",
    ];
    let report = desk.report(&asked);
    assert_eq!(list(&window(&report)["sections"]).len(), 1);
    let section = account(window(&report), "dana");
    assert_eq!(figures(section), exact(300, 5, 295), "the job's alone");
    let jobs = rows(&section["answered"], "ci");
    assert_eq!(jobs.len(), 1);
    assert_eq!((jobs[0].0["run_id"].as_str(), jobs[0].1), (Some("501"), 5));
    let said = said_of(&report);
    assert!(
        said.contains(&format!("{holds_none} what was asked")),
        "{said}"
    );

    desk.lists("acme/alpha", &[vec![of_ci(40).expired()]]);
    let listed_again: Vec<&str> = asked.iter().copied().chain(["--refresh"]).collect();
    let report = desk.report(&listed_again);
    let because = says_nothing_of_it(&report);
    assert!(
        because.contains("no unexpired artifact that was fetched has a call in it"),
        "{because}"
    );
    let said = said_of(&report);
    assert!(said.contains("no unexpired CI artifact found"), "{said}");
}

#[test]
fn compaction_s_cutoff_is_stated_where_a_window_spans_it_and_not_where_one_begins_after_it() {
    const MINUTE: i64 = 60;
    let mine = pat("mine");
    let warns = |report: &Value| {
        let said = strings(&report["statements"]).join("\n");
        said.contains(
            "holds none of the part of what was asked about that is older, so no figure of this \
             machine's is given for it",
        )
    };
    // As long after the cutoff as their days are kept short of it.
    let cutoff = now() - host::DAY;
    let desk_of = |reset: i64, spans: &[(i64, i64, usize, u32)]| {
        let desk = Desk::new();
        desk.knows(mine, 1, "dana");
        for (from, to, n, top) in spans {
            let span = (cutoff + from * MINUTE, cutoff + to * MINUTE);
            let its = climbing(mine, *n, span, &core(*top, cutoff + reset), |_, _| {});
            desk.keep_aged(29, &its);
        }
        desk
    };
    let cutoff_then = cutoff - 29 * host::DAY;
    let asks = |from: i64, to: i64| format!("{}..{}", cutoff_then + from, cutoff_then + to);

    // The range begins after the cutoff, and the window it overlaps half an hour before it.
    let desk = desk_of(30 * MINUTE, &[(-20, -5, 4, 394), (5, 25, 6, 400)]);
    let report = desk.report(&["--window", &asks(10 * MINUTE, 3 * HOUR)]);
    assert_eq!(
        figures(account(window(&report), "dana")),
        exact(400, 6, 394),
        "the calls kept alone"
    );
    assert!(warns(&report), "{report}");

    // Read from before the cutoff, for its neighbours' sake, with all it answers after it.
    let desk = desk_of(2 * HOUR, &[(65, 115, 6, 400)]);
    let report = desk.report(&["--window", &asks(70 * MINUTE, 3 * HOUR)]);
    assert_eq!(
        figures(account(window(&report), "dana")),
        exact(400, 6, 394)
    );
    assert!(!warns(&report), "{report}");
    assert_eq!(report["statements"], json!([]));
}

/// What a store of `records`, the oldest hours of it three days old, comes to where one thing
/// is done to it at a time: what each question reports, and the records it is left with.
#[cfg(target_os = "linux")]
struct Sequential {
    asked: [String; 2],
    reports: Vec<Value>,
    records: std::collections::BTreeMap<String, Vec<u8>>,
}

/// The records every overlap below is arranged over: three hours, three days old.
#[cfg(target_os = "linux")]
fn three_old_hours() -> Vec<Record> {
    [2, 3, 4]
        .iter()
        .flat_map(|hours| an_hour_of(pat("mine"), 6, *hours, 60))
        .collect()
}

#[cfg(target_os = "linux")]
fn record_files(desk: &Desk) -> std::collections::BTreeMap<String, Vec<u8>> {
    let files = files(&desk.store().join("records"));
    let named = contents(&files).into_iter();
    named
        .map(|(name, holds)| (name.display().to_string(), holds.to_vec()))
        .collect()
}

#[cfg(target_os = "linux")]
impl Sequential {
    /// A desk holding `records` three days on, and what it comes to with nothing beside it,
    /// `late` having been written to it first.
    fn of(records: &[Record], late: &[Record]) -> (Desk, Self) {
        let laid_out = || {
            let desk = Desk::new();
            desk.keep_aged(3, records);
            desk
        };
        let alone = laid_out();
        alone.keep(late);
        let middle = records[records.len() / 2].at.unix_timestamp() - 3 * host::DAY;
        let reset = (middle.div_euclid(HOUR) + 1) * HOUR;
        let asked = ["--window".to_owned(), reset.to_string()];
        let mut this = Self {
            asked,
            reports: Vec::new(),
            records: std::collections::BTreeMap::new(),
        };
        alone.compacts();
        this.reports.push(alone.report(&this.args()));
        this.records = record_files(&alone);
        (laid_out(), this)
    }

    fn args(&self) -> [&str; 2] {
        [&self.asked[0], &self.asked[1]]
    }

    /// Holds what `desk` reports and reads back to every record once.
    fn is_what(&self, desk: &Desk, records: &[Record]) {
        assert_eq!(routes(desk), routes_of(records), "each record once");
        assert_eq!(
            desk.report(&self.args()),
            self.reports[0],
            "every total as one thing after another gives it"
        );
    }
}

#[test]
#[cfg(target_os = "linux")]
fn compaction_held_as_it_replaces_an_hour_loses_no_record_written_to_it_meanwhile() {
    let mine = pat("mine");
    let records = three_old_hours();
    // One more of the hour the compaction is at, as a call answered days late is recorded.
    let mut late = call(
        mine,
        records[8].at - time::Duration::days(3) + time::Duration::seconds(1),
    );
    late.route = "/made/late".to_owned();
    let (desk, alone) = Sequential::of(&records, std::slice::from_ref(&late));
    let (_, hour) = hour_of(late.at.unix_timestamp());

    let mut compaction = desk.compaction();
    let held = Held::at(&mut compaction, "rename", &format!("/{hour}.jsonl.gz"));
    let mut compaction = compaction.spawn().expect("the binary runs");
    held.reached();
    desk.keep(std::slice::from_ref(&late));
    let all: Vec<Record> = records.iter().cloned().chain([late]).collect();
    alone.is_what(&desk, &all);
    assert!(
        compaction.try_wait().expect("its state").is_none(),
        "held yet"
    );
    held.let_go();
    assert!(compaction.wait().expect("it ends").success());
    alone.is_what(&desk, &all);
    desk.compacts();
    alone.is_what(&desk, &all);
}

#[test]
#[cfg(target_os = "linux")]
fn compaction_ended_part_way_leaves_a_store_that_reads_right_and_the_next_finishes_it() {
    let records = three_old_hours();
    let (_, hour) = hour_of(records[8].at.unix_timestamp());
    for (call, at, leaves) in [
        (
            "rename",
            format!("/{hour}.jsonl.gz"),
            format!(".{hour}.jsonl.gz.tmp"),
        ),
        (
            "unlink",
            format!("/{hour}.jsonl"),
            format!("{hour}.jsonl.gz"),
        ),
    ] {
        let (desk, alone) = Sequential::of(&records, &[]);
        let mut compaction = desk.compaction();
        let held = Held::at(&mut compaction, call, &at);
        let mut compaction = compaction.spawn().expect("the binary runs");
        held.reached();
        compaction.kill().expect("it is ended");
        compaction.wait().expect("it ends");
        let there = record_files(&desk);
        let has = |name: &str| there.keys().any(|path| path.ends_with(&format!("/{name}")));
        assert!(has(&leaves) && has(&format!("{hour}.jsonl")), "{there:?}");
        assert!(!desk.store().join("compaction.json").exists());

        alone.is_what(&desk, &records);
        desk.compacts();
        assert_eq!(
            record_files(&desk),
            alone.records,
            "as one compaction left it"
        );
        alone.is_what(&desk, &records);
    }
}

#[test]
#[cfg(target_os = "linux")]
fn compaction_refused_part_way_through_an_hour_says_so_and_the_next_finishes_it() {
    let records = three_old_hours();
    let (day, hour) = hour_of(records[8].at.unix_timestamp() - 3 * host::DAY);
    let (plain, compressed) = (
        format!("{day}/{hour}.jsonl"),
        format!("{day}/{hour}.jsonl.gz"),
    );
    let refuses = |desk: &Desk, refused: &std::process::Output, refusal: &str| {
        assert_eq!(refused.status.code(), Some(2));
        let said = String::from_utf8_lossy(&refused.stderr);
        let file = desk.store().join("records").join(&plain);
        let named = format!("cannot {refusal} {}", file.display());
        assert!(said.contains(&named), "{named}: {said}");
        assert!(!desk.store().join("compaction.json").exists());
    };
    let finishes = |desk: &Desk, alone: &Sequential| {
        alone.is_what(desk, &records);
        let there = record_files(desk);
        let is_left =
            |name: &&String| name.ends_with(".jsonl") && !there.contains_key(&format!("{name}.gz"));
        let left = there.keys().filter(is_left).count();
        assert_eq!(
            desk.compacts(),
            format!("hours compressed: {left}; days deleted: 0; CI artifacts deleted: 0\n")
        );
        assert_eq!(
            record_files(desk),
            alone.records,
            "as one compaction left it"
        );
        alone.is_what(desk, &records);
    };

    // The lines are packed, and cannot be put where they go: a directory is there.
    let (desk, alone) = Sequential::of(&records, &[]);
    let before = record_files(&desk);
    let taken = desk.store().join("records").join(&compressed);
    std::fs::create_dir(&taken).expect("something in its place");
    let refused = desk.compaction().output().expect("the binary runs");
    std::fs::remove_dir(&taken).expect("its place free again");
    refuses(&desk, &refused, "compress");
    let there = record_files(&desk);
    assert_eq!(there.len(), before.len(), "nothing half made: {there:?}");
    assert_eq!(there[&plain], before[&plain], "its records are whole");
    let others = there.keys().filter(|name| name.ends_with(".gz"));
    assert_eq!(others.count(), 2, "and the rest is done");
    finishes(&desk, &alone);

    // They are there, and the plain file they replace may no longer be deleted.
    let (desk, alone) = Sequential::of(&records, &[]);
    let mut compaction = desk.compaction();
    compaction.stderr(std::process::Stdio::piped());
    let held = Held::at(&mut compaction, "unlink", &format!("/{hour}.jsonl"));
    let compaction = compaction.spawn().expect("the binary runs");
    held.reached();
    let directory = desk.store().join("records").join(&day);
    permit(&directory, 0o555);
    held.let_go();
    let refused = compaction.wait_with_output().expect("it ends");
    permit(&directory, 0o755);
    refuses(&desk, &refused, "delete");
    let there = record_files(&desk);
    assert_eq!(there[&plain], before[&plain], "its records are whole");
    assert_eq!(gunzip(&there[&compressed]), before[&plain], "in both");
    finishes(&desk, &alone);
}

#[test]
#[cfg(target_os = "linux")]
fn compaction_started_by_hand_and_by_a_recording_process_compresses_each_hour_once() {
    for hand_first in [false, true] {
        let (desk, hour) = a_recording_desk();
        let name = hour.file_name().expect("a name").to_string_lossy();
        let at = format!("/{name}.gz");
        let recorded = desk.running(&["gh", "api", "repos/acme/alpha/pulls"]);
        let (mut first, mut second) = if hand_first {
            (desk.compaction(), recorded)
        } else {
            (recorded, desk.compaction())
        };
        let held = Held::at(&mut first, "rename", &at);
        // The second goes past the same point, and is written down there too.
        for (name, value) in first.get_envs() {
            if let Some(value) = value {
                second.env(name, value);
            }
        }
        let mut first = first.spawn().expect("the binary runs");
        let compacting = held.reached();
        assert_eq!(compacting == first.id(), hand_first);
        if !hand_first {
            let of = |pid: u32| {
                let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).expect("a process");
                let (_, after_name) = stat.rsplit_once(") ").expect("its name");
                after_name.split(' ').nth(2).expect("its group").to_owned()
            };
            let group = of(compacting);
            assert_eq!(
                group,
                compacting.to_string(),
                "what ends its starter's group spares it"
            );
        }
        let second = second.output().expect("the binary runs");
        assert!(second.status.success(), "{second:?}");
        if hand_first {
            // Whoever recorded has started one, and it finds the other at work.
            until("the one started beside it ends", || {
                working_in(&desk.store()).is_empty()
            });
        } else {
            until("whoever recorded ends, the one it started held yet", || {
                first.try_wait().expect("its state").is_some()
            });
            assert_eq!(
                String::from_utf8_lossy(&second.stdout),
                "another compaction of this store is running; nothing done\n"
            );
            // Another request meanwhile starts no second one.
            records_a_request(&desk);
            assert_eq!(working_in(&desk.store()), [compacting]);
        }
        assert!(hour.exists(), "held yet");
        held.let_go();
        assert!(first.wait().expect("it ends").success());
        until("the store is compacted", || {
            desk.state()["compacted_at"].is_string() && working_in(&desk.store()).is_empty()
        });
        assert!(!hour.exists());
        let compressed = held.renames_begun(".jsonl.gz");
        assert_eq!(compressed.len(), 1, "{compressed:?}");
        let made = routes(&desk);
        let old = made.iter().filter(|route| route.starts_with("/made/"));
        assert_eq!(old.count(), 4, "{made:?}");
        assert_eq!(made.len(), if hand_first { 5 } else { 6 });
    }
}

#[test]
#[cfg(target_os = "linux")]
fn compaction_held_between_an_hour_s_two_files_is_read_past_by_a_report() {
    let records = three_old_hours();
    let (_, hour) = hour_of(records[8].at.unix_timestamp());
    let (desk, alone) = Sequential::of(&records, &[]);
    let mut compaction = desk.compaction();
    let held = Held::at(&mut compaction, "unlink", &format!("/{hour}.jsonl"));
    let mut compaction = compaction.spawn().expect("the binary runs");
    held.reached();
    let there = record_files(&desk);
    for name in [format!("/{hour}.jsonl"), format!("/{hour}.jsonl.gz")] {
        assert!(there.keys().any(|path| path.ends_with(&name)), "{there:?}");
    }
    alone.is_what(&desk, &records);
    assert!(
        compaction.try_wait().expect("its state").is_none(),
        "held yet"
    );
    held.let_go();
    assert!(compaction.wait().expect("it ends").success());
    alone.is_what(&desk, &records);
    assert_eq!(record_files(&desk), alone.records);
}

#[test]
#[cfg(target_os = "linux")]
fn compaction_waits_for_a_report_filling_or_reading_the_ci_cache_and_so_does_a_second_one() {
    let (mine, theirs) = (pat("mine"), pat("theirs"));
    let reset = now() - 6 * HOUR;
    let span = (reset - 3000, reset - 60);
    let window_arg = reset.to_string();
    let asked = [
        "usage",
        "report",
        "--json",
        "--window",
        &window_arg,
        "--ci",
        "acme/alpha",
    ];
    let expected = exact(500, 15, 485);

    let desk = Desk::new();
    desk.keep(&climbing(mine, 10, span, &core(500, reset), |_, _| {}));
    desk.knows(mine, 1, "dana");
    desk.knows(theirs, 1, "dana");
    // An earlier job's artifact, kept for another window and let go since.
    let earlier = reset - 10 * HOUR;
    let jobs = [a_job_s(theirs, 7, reset), a_job_s(theirs, 6, earlier)];
    desk.lists("acme/alpha", &[jobs.to_vec()]);
    desk.json(&["--window", &earlier.to_string(), "--ci", "acme/alpha"]);
    desk.lets_go_of(6);
    desk.served();

    let start = |mut command: std::process::Command| {
        command
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("the binary runs")
    };
    let mut first = desk.running(&asked);
    let held = Held::at(&mut first, "rename", "/7");
    let first = start(first);
    held.reached();
    assert!(!desk.kept(7).exists(), "it is filling the cache yet");
    let second = start(desk.running(&asked));
    waits_for_a_lock(second.id());
    let compaction = start(desk.compaction());
    waits_for_a_lock(compaction.id());
    assert!(desk.kept(6).exists());
    held.let_go();

    let mut downloads = 0;
    for report in [first, second] {
        let ended = report.wait_with_output().expect("it ends");
        assert!(ended.status.success(), "{ended:?}");
        let report: Value = serde_json::from_slice(&ended.stdout).expect("a report");
        assert_eq!(figures(account(window(&report), "dana")), expected);
        let jobs = rows(&account(window(&report), "dana")["answered"], "ci");
        assert_eq!(jobs.iter().map(|(_, calls)| calls).sum::<u64>(), 15);
        assert_eq!(report["sources"]["unreadable"], 0);
        downloads += report["sources"]["requests"]["downloads"]
            .as_u64()
            .expect("a count");
    }
    assert_eq!(downloads, 1);
    assert_eq!(desk.served(), [zip_of("acme/alpha", 7)]);
    let said = compaction.wait_with_output().expect("it ends");
    let said = String::from_utf8_lossy(&said.stdout).into_owned();
    assert!(said.ends_with("CI artifacts deleted: 1\n"), "{said}");
    let cache = desk.store().join("ci-cache/acme/alpha");
    let mut there: Vec<String> = std::fs::read_dir(&cache)
        .expect("the cache")
        .map(|entry| entry.expect("an entry").file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    there.sort();
    assert_eq!(there, ["7", "listing.json", "listing.lock"]);
    let listing = read_json(&cache.join("listing.json"));
    assert_eq!(list(&listing["artifacts"]).len(), 2);
    of_the_documented_version(&listing, "listing");

    // Let go as a report is about to read what it kept, whose listing it still stands in.
    desk.lets_go_of(7);
    let hour = tree(&desk.kept(7).join("records")).pop().expect("an hour");
    let mut reading = desk.running(&asked);
    let held = Held::at(&mut reading, "open", &hour.display().to_string());
    let reading = start(reading);
    held.reached();
    let compaction = start(desk.compaction());
    waits_for_a_lock(compaction.id());
    assert!(hour.exists());
    held.let_go();
    let read = reading.wait_with_output().expect("it ends");
    let report: Value = serde_json::from_slice(&read.stdout).expect("a report");
    assert_eq!(figures(account(window(&report), "dana")), expected);
    assert!(compaction
        .wait_with_output()
        .expect("it ends")
        .status
        .success());
    assert!(!desk.kept(7).exists());
}

#[test]
fn compaction_leaves_alone_what_a_link_in_the_store_leads_to() {
    let mine = pat("mine");
    let elsewhere = Desk::new();
    let reset = now() - 2 * HOUR;
    elsewhere.keep_aged(3, &an_hour_of(mine, 2, 1, 40));
    elsewhere.lists("acme/alpha", &[vec![a_job_s(mine, 7, reset)]]);
    elsewhere.json(&["--window", &reset.to_string(), "--ci", "acme/alpha"]);
    elsewhere.lets_go_of(7);
    let before = files(elsewhere.path());

    let there = elsewhere.store();
    let hour = tree(&there.join("records")).remove(0);
    let hour = hour.strip_prefix(&there).expect("an hour of it").to_owned();
    let day = hour.parent().expect("its day").to_owned();
    let nothing = "hours compressed: 0; days deleted: 0; CI artifacts deleted: 0\n";
    for links in [
        vec![("records", "records"), ("ci-cache", "ci-cache")],
        vec![
            (day.to_str().expect("a day"), day.to_str().expect("a day")),
            ("ci-cache/linked", "ci-cache/acme"),
            ("ci-cache/acme/linked", "ci-cache/acme/alpha"),
            ("ci-cache/acme/beta/7", "ci-cache/acme/alpha/7"),
            ("ci-cache/acme/beta/.unpacking-x", "ci-cache/acme/alpha/7"),
        ],
        vec![(
            hour.to_str().expect("an hour"),
            hour.to_str().expect("an hour"),
        )],
    ] {
        let here = Desk::new();
        for (link, to) in links {
            let link = here.store().join(link);
            std::fs::create_dir_all(link.parent().expect("its place")).expect("a directory");
            std::os::unix::fs::symlink(there.join(to), link).expect("a link");
        }
        assert_eq!(here.compacts(), nothing);
        assert_eq!(files(elsewhere.path()), before);
    }

    // A lock that is a link is refused by whoever would take it, and creates and writes nothing.
    let file = elsewhere.path().join("somebody-s-file");
    std::fs::write(&file, "theirs").expect("a file");
    let missing = elsewhere.path().join("nothing-there");
    let before = files(elsewhere.path());
    for to in [&file, &missing] {
        for lock in [
            "compaction.lock",
            "compaction.json.lock",
            "ci-cache/acme/alpha/listing.lock",
        ] {
            let (desk, hour) = a_recording_desk();
            desk.lists("acme/alpha", &[vec![a_job_s(mine, 7, reset)]]);
            let asked = ["--window", &reset.to_string(), "--ci", "acme/alpha"];
            desk.set(onevcs_usage::DISABLE_ENV, "1");
            desk.json(&asked);
            desk.unset(onevcs_usage::DISABLE_ENV);
            desk.lets_go_of(7);
            let link = desk.store().join(lock);
            let _ = std::fs::remove_file(&link);
            std::os::unix::fs::symlink(to, &link).expect("a link");
            if lock == "compaction.json.lock" {
                records_a_request(&desk);
                assert!(!desk.store().join("compaction.json").exists());
                assert!(hour.exists(), "none is started");
            }
            let refused = desk.compaction().output().expect("the binary runs");
            assert_eq!(refused.status.code(), Some(2), "{lock}");
            let named = format!("cannot open the lock at {}: it is a link", link.display());
            let said = String::from_utf8_lossy(&refused.stderr);
            assert!(said.contains(&named), "{said}");
            if lock.starts_with("ci-cache") {
                desk.set(onevcs_usage::DISABLE_ENV, "1");
                let refreshed: Vec<&str> = asked.iter().copied().chain(["--refresh"]).collect();
                let report = desk.json(&refreshed);
                let not_listed = report["sources"]["ci"]["not_listed"].to_string();
                assert!(not_listed.contains(&named), "{report}");
            }
            assert_eq!(files(elsewhere.path()), before, "{lock}");
        }
    }

    // An hour of its own is compressed beside links by the names it is to take.
    let desk = Desk::new();
    desk.keep_aged(3, &an_hour_of(mine, 4, 1, 40));
    let own = tree(&desk.store().join("records")).remove(0);
    let named = own.file_name().expect("a name").to_string_lossy();
    for name in [format!(".{named}.gz.tmp"), format!("{named}.gz")] {
        std::os::unix::fs::symlink(there.join(&hour), own.with_file_name(name)).expect("a link");
    }
    let one = "hours compressed: 1; days deleted: 0; CI artifacts deleted: 0\n";
    assert_eq!(desk.compacts(), one);
    assert_eq!(files(elsewhere.path()), before);
    assert_eq!(desk.records().len(), 4);
}

#[test]
fn compaction_names_each_thing_it_may_not_touch_and_is_whole_once_it_may() {
    clear_of_the_hour_s_end();
    let mine = pat("mine");
    let reset = now() - 2 * HOUR;
    let day = |days: i64| format!("records/{}", hour_of(now() - HOUR - days * host::DAY).0);
    let hour = hour_of(now() - HOUR).1;
    let first = format!("{}/{hour}.jsonl", day(3));
    // What is shut, the refusal, and whether the hour after and the other repository's
    // artifact were still seen to.
    for (shut, mode, refusal, goes_on) in [
        ("compaction.lock".to_owned(), 0, "open the lock at", false),
        (
            "compaction.json.lock".to_owned(),
            0,
            "open the lock at",
            true,
        ),
        (String::new(), 0o555, "write", true),
        (day(40), 0o555, "delete", true),
        (first.clone(), 0, "read", true),
        (day(3), 0, "read", true),
        ("records".to_owned(), 0, "list", false),
        ("ci-cache/acme/alpha".to_owned(), 0, "list", true),
        (
            "ci-cache/acme/alpha/listing.lock".to_owned(),
            0,
            "open the lock at",
            true,
        ),
    ] {
        let desk = Desk::new();
        // Run once while there is nothing to do, so that its lock is there to be shut.
        desk.keep(&[call(mine, at(now() - HOUR))]);
        desk.compacts();
        desk.was_compacted(now() - 25 * HOUR);
        let state = desk.state();
        for days in [40, 3, 5] {
            desk.keep_aged(days, &an_hour_of(mine, 2, 1, 40));
        }
        for repository in ["acme/alpha", "acme/beta"] {
            desk.lists(repository, &[vec![a_job_s(mine, 7, reset)]]);
        }
        desk.json(&[
            "--window",
            &reset.to_string(),
            "--ci",
            "acme/alpha,acme/beta",
        ]);
        for repository in ["acme/alpha", "acme/beta"] {
            desk.lets_go_of_its(repository, 7);
        }

        let path = desk.store().join(&shut);
        let open = if path.is_dir() { 0o755 } else { 0o644 };
        permit(&path, mode);
        let refused = desk.compaction().output().expect("the binary runs");
        permit(&path, open);
        assert_eq!(refused.status.code(), Some(2), "{shut:?}");
        assert_eq!(refused.stdout, b"", "{shut:?}");
        let said = String::from_utf8_lossy(&refused.stderr);
        let named = format!("cannot {refusal} {}", path.display());
        assert!(said.contains(&named), "{named}: {said}");
        assert_eq!(desk.state(), state, "{shut:?} is not taken for a whole one");
        let store = desk.store();
        let other_hour = store.join(format!("{}/{hour}.jsonl", day(5)));
        assert_eq!(!other_hour.exists(), goes_on, "{shut:?}");
        if shut != "compaction.lock" {
            assert!(!store.join("ci-cache/acme/beta/7").exists(), "{shut:?}");
        }
        assert_eq!(
            store.join(&first).exists(),
            !goes_on || shut.starts_with(&day(3)),
            "{shut:?}"
        );

        desk.compacts();
        assert!(!store.join(&first).exists() && !other_hour.exists());
        assert!(!store.join(day(40)).exists());
        assert!(!desk.kept(7).exists());
        assert_eq!(desk.records().len(), 5, "{shut:?}: no record is lost");
    }
}

#[test]
#[cfg(target_os = "linux")]
fn compaction_clears_what_a_process_ended_part_way_left_under_no_name() {
    let (desk, hour) = a_recording_desk();
    let reset = now() - 2 * HOUR;
    desk.lists("acme/alpha", &[vec![a_job_s(pat("mine"), 7, reset)]]);
    let window = reset.to_string();
    let fetching = desk.running(&["usage", "report", "--window", &window, "--ci", "acme/alpha"]);
    let recording = desk.running(&["gh", "api", "repos/acme/alpha/pulls"]);
    let cache = desk.store().join("ci-cache/acme/alpha");
    let listing = desk.running(&["usage", "report", "--window", &window, "--ci", "acme/alpha"]);
    // Somebody's own, hidden as a file half written is, or holding what an artifact does.
    for own in [".keep", ".kept/artifact.json", "notes/artifact.json"] {
        let own = cache.join(own);
        std::fs::create_dir_all(own.parent().expect("its place")).expect("a directory");
        let says = json!({"schema_version": 1, "expires_at": stamp(now() - HOUR)});
        std::fs::write(own, says.to_string()).expect("a file of somebody's");
    }
    for (mut command, at, directory) in [
        (listing, "/listing.json", &cache),
        (fetching, "/7", &cache),
        (recording, "/compaction.json", &desk.store()),
    ] {
        let unnamed = || -> Vec<String> {
            let entries = std::fs::read_dir(directory).expect("a directory");
            entries
                .map(|entry| entry.expect("an entry").file_name())
                .map(|name| name.to_string_lossy().into_owned())
                .filter(|name| {
                    name.starts_with('.') && ![".keep", ".kept"].contains(&name.as_str())
                })
                .collect()
        };
        // A report records what it asks too, and would have a compaction started of its own.
        if directory == &cache {
            desk.was_compacted(now());
            command.env(onevcs_usage::DISABLE_ENV, "1");
        } else {
            desk.was_compacted(now() - 25 * HOUR);
        }
        let held = Held::at(&mut command, "rename", at);
        let mut ended = command.spawn().expect("the binary runs");
        held.reached();
        ended.kill().expect("it is ended");
        ended.wait().expect("it ends");
        let left = unnamed();
        assert_eq!(left.len(), 1, "what it had not named yet");
        // Its lock is there by the second, and what is beside that cannot be deleted.
        if directory != &cache {
            let state = desk.state();
            permit(directory, 0o555);
            let refused = desk.compaction().output().expect("the binary runs");
            permit(directory, 0o755);
            assert_eq!(refused.status.code(), Some(2));
            let said = String::from_utf8_lossy(&refused.stderr);
            let named = format!("cannot delete {}", directory.join(&left[0]).display());
            assert!(said.contains(&named), "{said}");
            assert_eq!(desk.state(), state);
        }
        desk.compacts();
        assert_eq!(unnamed(), [""; 0]);
    }
    for own in [".keep", ".kept/artifact.json", "notes/artifact.json"] {
        assert!(cache.join(own).exists(), "{own} is nobody's leftover");
    }
    assert!(!hour.exists());
    assert_eq!(routes(&desk).len(), 5);
}
