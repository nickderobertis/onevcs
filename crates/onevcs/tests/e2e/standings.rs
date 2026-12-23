//! Where a stack of review drafts stands, read and kept true to the host through the
//! binary: `onevcs change standings`, `change retarget`, `change reopen`, and a
//! publication that defers its checks.
//!
//! Every journey drives the real binary against the substituted `gh`, and asserts on
//! three things: what the command answered, the host's **call ledger** — every call it
//! answered, with the change requests it named and what GitHub charges for it — and the
//! events the call recorded. What a person does on the host — merging a change request,
//! deleting its branch, closing one, retargeting one — is done to the host directly, the
//! way a person does it there, and a merge is real git against the real bare origin.

// llmlint: ignore-file[e2e_not_mocked] the remote host's own decisioning — which change
// requests exist, where they stand, and what a person did to them — is the one boundary
// an offline gate cannot drive, and `world.rs`'s `gh` answers it with `review_host.rs`.
// Everything else is the real binary: its registry, its landing tiers, its event streams,
// and every push into a real bare origin.

#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::{json, Value};

use crate::boundary::{register, Boundary};
use crate::registry::configure_rules;
use crate::review_host::{ReviewHost, VIEWER};
use crate::world::{token_of, worktree_of, Check, Dependants, HeadAfter, PersonMerge, World};

const SLUG: &str = "acme-corp/stacked";
const IDENTITY: &str = "github.com/acme-corp/stacked";
/// When a person merged, on GitHub's clock.
const MERGED_AT: &str = "2026-10-11T09:30:00Z";
/// The same moment as a landing record spells it, at the envelope's precision.
const LANDED_AT: &str = "2026-10-11T09:30:00.000Z";
const HELD_FOR_REVIEW: &str = "{publication: change-open, approvals: required}";

/// One registered repository on a host that serves its change requests' standings.
struct Stack {
    world: World,
    origin: PathBuf,
    checkout: PathBuf,
    reviews: ReviewHost,
}

impl Stack {
    fn new(policy: &str) -> Self {
        let world = World::new();
        let origin = world.bare_origin("stacked");
        let checkout = world.clone_of(&origin, "stacked");
        world.install_fake_host(&origin);
        world.host_visibility(SLUG, "private");
        register(&world, &checkout, SLUG);
        configure_rules(
            &world,
            format!("version: 4\nrules: []\ndefault: {policy}\n"),
        );
        let reviews = world.serve_reviews(SLUG);
        Stack {
            world,
            origin,
            checkout,
            reviews,
        }
    }

    /// A branch cut from `from` as the origin has it, carrying one commit of its own,
    /// pushed to the origin and kept in the registered checkout; answers its tip.
    fn branch(&self, name: &str, from: &str, file: &str) -> String {
        let world = &self.world;
        world.git(&self.checkout, &["fetch", "-q", "origin"]);
        world.git(
            &self.checkout,
            &["checkout", "-q", "-b", name, &format!("origin/{from}")],
        );
        world.commit_file(
            &self.checkout,
            file,
            &format!("{name}\n"),
            &format!("feat: {name}"),
        );
        world.git(&self.checkout, &["push", "-q", "origin", name]);
        let tip = world.git(&self.checkout, &["rev-parse", "HEAD"]);
        world.git(&self.checkout, &["checkout", "-q", "main"]);
        tip
    }

    /// A person opens a change request from `head` into `base` on the host; answers its
    /// number.
    fn open(&self, head: &str, base: &str, draft: bool) -> usize {
        let number = (1..)
            .find(|n| !self.world.path(format!("gh-state/pr-{n}.env")).exists())
            .expect("a free number");
        let title = format!("feat: {head}");
        let body = format!("The {head} change.");
        let mut args = vec![
            "pr", "create", "--repo", SLUG, "--head", head, "--base", base, "--title", &title,
            "--body", &body,
        ];
        if draft {
            args.push("--draft");
        }
        self.world.on_the_host(&args);
        number
    }

    fn standings_output(&self, root: &str, changes: &[String], extra: &[&str]) -> Output {
        let mut command = self.world.onevcs();
        command.args(["change", "standings", IDENTITY, "--root", root, "--json"]);
        for change in changes {
            command.args(["--change", change]);
        }
        command.args(extra).output().expect("the binary runs")
    }

    fn standings(&self, root: &str, numbers: &[usize]) -> Value {
        let changes: Vec<String> = numbers.iter().map(|n| url(*n)).collect();
        succeeded(&self.standings_output(root, &changes, &[]))
    }

    fn retarget(&self, number: usize, base: &str, extra: &[&str]) -> Output {
        self.world
            .onevcs()
            .args(["change", "retarget", &url(number), "--base", base, "--json"])
            .args(extra)
            .output()
            .expect("the binary runs")
    }

    fn reopen(&self, number: usize, at: &str) -> Output {
        self.reopen_with(number, &["--restore-base-at", at, "--json"])
    }

    fn reopen_with(&self, number: usize, extra: &[&str]) -> Output {
        self.world
            .onevcs()
            .args(["change", "reopen", &url(number)])
            .args(extra)
            .output()
            .expect("the binary runs")
    }

    /// A file holding `body`, for `--body-file`.
    fn body_file(&self, name: &str, body: &str) -> PathBuf {
        let path = self.world.path(format!("{name}.md"));
        std::fs::write(&path, body).expect("a body file");
        path
    }

    /// Where the origin has every branch.
    fn origin_refs(&self) -> String {
        self.world.git(
            &self.origin,
            &["for-each-ref", "--format=%(refname) %(objectname)"],
        )
    }

    /// A session on `branch`, and its worktree.
    fn session(&self, branch: &str) -> (String, PathBuf) {
        let assert = self
            .world
            .onevcs()
            .args(["session", "open", "stacked", "--branch", branch])
            .assert()
            .success();
        let stdout = assert.get_output().stdout.clone();
        (token_of(&stdout), worktree_of(&stdout))
    }
}

fn url(number: usize) -> String {
    format!("https://github.com/{SLUG}/pull/{number}")
}

fn succeeded(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "the command failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("one JSON object")
}

fn refused(output: &Output, code: i32, says: &str) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(code), "{stderr}");
    assert!(stderr.contains(says), "the refusal says {says:?}: {stderr}");
}

/// The ledger entries written after `from`.
fn since(world: &World, from: usize) -> Vec<Value> {
    world.ledger().into_iter().skip(from).collect()
}

fn writes(entries: &[Value]) -> Vec<&Value> {
    entries
        .iter()
        .filter(|entry| {
            entry["method"].as_str().is_some_and(|method| {
                method.starts_with("api PATCH") || method.starts_with("api POST")
            })
        })
        .collect()
}

fn charged(entries: &[Value]) -> Value {
    json!({
        "graphql_points": entries.iter().map(|entry| entry["graphql_points"].as_u64().unwrap_or(0)).sum::<u64>(),
        "rest_requests": entries.iter().map(|entry| entry["rest_requests"].as_u64().unwrap_or(0)).sum::<u64>(),
    })
}

/// The first twelve hex characters of a value's SHA-256, which is how a stream named for
/// a change request or a repository is spelled.
fn short_digest(value: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(value.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>()[..12]
        .to_owned()
}

/// The events one stream carries, or none where it was never written.
fn stream_events(world: &World, token: &str) -> Vec<Value> {
    if !world
        .home()
        .join(format!("streams/{token}.ndjson"))
        .exists()
    {
        return Vec::new();
    }
    world.events(token)
}

fn kinds(events: &[Value], kind: &str) -> Vec<Value> {
    events
        .iter()
        .filter(|event| event["kind"] == kind)
        .cloned()
        .collect()
}

fn standings_events(world: &World) -> Vec<Value> {
    stream_events(world, &format!("standings-{}", short_digest(IDENTITY)))
}

fn change_events(world: &World, number: usize) -> Vec<Value> {
    stream_events(world, &format!("change-{}", short_digest(&url(number))))
}

/// `onevcs status <reference> --json`.
fn status(world: &World, reference: &str, home: Option<&Path>) -> Value {
    let mut command = world.onevcs();
    if let Some(home) = home {
        command.env("ONEVCS_HOME", home);
    }
    succeeded(
        &command
            .args(["status", reference, "--json"])
            .output()
            .expect("the binary runs"),
    )
}

fn standing(read: &Value, number: usize) -> &Value {
    read["standings"]
        .as_array()
        .expect("standings")
        .iter()
        .find(|standing| standing["url"] == url(number))
        .unwrap_or_else(|| panic!("change request {number} was read: {read}"))
}

#[test]
fn one_query_reads_four_change_requests_and_records_the_landing_a_person_made() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    world.git(&stack.checkout, &["push", "-q", "origin", "main:release"]);
    let open_tip = stack.branch("feature/open", "main", "open.txt");
    let squashed_tip = stack.branch("feature/squashed", "main", "squashed.txt");
    let elsewhere_tip = stack.branch("feature/elsewhere", "main", "elsewhere.txt");
    let closed_tip = stack.branch("feature/closed", "main", "closed.txt");
    let open = stack.open("feature/open", "main", true);
    let squashed = stack.open("feature/squashed", "main", false);
    let elsewhere = stack.open("feature/elsewhere", "release", false);
    let closed = stack.open("feature/closed", "main", false);
    // Nothing of this crate's armed either merge: a person made both on the host.
    let landed = world.person_merges(squashed, PersonMerge::Squash, MERGED_AT, HeadAfter::Kept);
    let merged_elsewhere = world.person_merges(
        elsewhere,
        PersonMerge::MergeCommit,
        MERGED_AT,
        HeadAfter::Kept,
    );
    world.close_change_request(closed);

    let before = world.ledger().len();
    let read = stack.standings("main", &[open, squashed, elsewhere, closed]);
    let calls = since(world, before);
    assert_eq!(calls.len(), 1, "one call and nothing else: {calls:#?}");
    assert_eq!(calls[0]["method"], "graphql standings");
    assert_eq!(calls[0]["rest_requests"], 0);
    assert_eq!(
        calls[0]["changes"],
        json!([url(open), url(squashed), url(elsewhere), url(closed)])
    );
    assert_eq!(read["cost"], charged(&calls));

    assert_eq!(
        standing(&read, open)["state"],
        json!({"state": "open"}),
        "{read}"
    );
    assert_eq!(standing(&read, open)["draft"], true);
    assert_eq!(standing(&read, open)["base"], "main");
    assert_eq!(standing(&read, open)["head_branch"], "feature/open");
    assert_eq!(standing(&read, open)["head"], open_tip);
    assert_eq!(standing(&read, open)["body"], "The feature/open change.");
    assert_eq!(
        standing(&read, squashed)["state"],
        json!({"state": "merged", "into": "main", "commit": landed, "landing": true, "merged_at": MERGED_AT})
    );
    assert_eq!(standing(&read, squashed)["draft"], false);
    assert_eq!(standing(&read, squashed)["head"], squashed_tip);
    assert_eq!(
        standing(&read, elsewhere)["state"],
        json!({"state": "merged", "into": "release", "commit": merged_elsewhere, "landing": false, "merged_at": MERGED_AT})
    );
    assert_eq!(standing(&read, elsewhere)["base"], "release");
    assert_eq!(standing(&read, elsewhere)["head"], elsewhere_tip);
    assert_eq!(
        standing(&read, closed)["state"],
        json!({"state": "closed", "base_deleted": false})
    );
    assert_eq!(standing(&read, closed)["head"], closed_tip);

    // The landing is recorded, and the landing tiers answer from that record.
    let report = status(world, "feature/squashed", None);
    assert_eq!(report["publication"]["landed"]["state"], "yes", "{report}");
    assert_eq!(
        report["publication"]["landed"]["evidence"]["tier"],
        "recorded-landing"
    );
    let report = status(world, "feature/elsewhere", None);
    assert_ne!(report["publication"]["landed"]["state"], "yes", "{report}");
    let recorded = kinds(&change_events(world, squashed), "change-merged");
    assert_eq!(recorded.len(), 1, "{recorded:#?}");
    assert_eq!(recorded[0]["payload"]["sha"], landed);
    assert_eq!(recorded[0]["payload"]["branch"], "feature/squashed");
    assert_eq!(recorded[0]["payload"]["landed_at"], LANDED_AT);
    assert_eq!(recorded[0]["labels"]["identity"], IDENTITY);
    assert!(kinds(&change_events(world, elsewhere), "change-merged").is_empty());
    let read_events = kinds(&standings_events(world), "change-standings-read");
    assert_eq!(read_events.len(), 1);
    assert_eq!(
        read_events[0]["payload"],
        json!({"repo": IDENTITY, "count": 4, "landed": [url(squashed)], "cost": read["cost"]})
    );
    assert_eq!(read_events[0]["phase"], "review");

    // A read naming a change request of another repository is refused before the host
    // is asked anything, and records nothing.
    let before = world.ledger().len();
    let output = stack.standings_output(
        "main",
        &[
            url(open),
            "https://github.com/acme-corp/other/pull/1".to_owned(),
        ],
        &[],
    );
    refused(
        &output,
        2,
        "is a change request of github.com/acme-corp/other",
    );
    assert!(since(world, before).is_empty());
    assert_eq!(
        kinds(&standings_events(world), "change-standings-read").len(),
        1
    );

    // A second read writes no second landing.
    let again = stack.standings("main", &[open, squashed, elsewhere, closed]);
    assert_eq!(again["standings"], read["standings"]);
    assert_eq!(
        kinds(&change_events(world, squashed), "change-merged").len(),
        1
    );
    let read_events = kinds(&standings_events(world), "change-standings-read");
    assert_eq!(read_events.len(), 2);
    assert_eq!(read_events[1]["payload"]["landed"], json!([]));

    // A host that has never seen any of it — a fresh state root, no session for any
    // branch — reads the same standings and records the landing itself.
    let fresh = world.path("fresh-home");
    world
        .onevcs()
        .env("ONEVCS_HOME", &fresh)
        .args([
            "register",
            &stack.checkout.to_string_lossy(),
            "--origin",
            &format!("https://github.com/{SLUG}.git"),
        ])
        .assert()
        .success();
    let changes: Vec<String> = [open, squashed, elsewhere, closed]
        .iter()
        .map(|n| url(*n))
        .collect();
    let mut command = world.onevcs();
    command.env("ONEVCS_HOME", &fresh).args([
        "change",
        "standings",
        IDENTITY,
        "--root",
        "main",
        "--json",
    ]);
    for change in &changes {
        command.args(["--change", change]);
    }
    let fresh_read = succeeded(&command.output().expect("the binary runs"));
    assert_eq!(fresh_read["standings"], read["standings"]);
    let report = status(world, "feature/squashed", Some(&fresh));
    assert_eq!(report["publication"]["landed"]["state"], "yes", "{report}");
    assert_eq!(
        report["publication"]["landed"]["evidence"]["tier"],
        "recorded-landing"
    );
}

#[test]
fn a_landing_of_a_branch_a_publication_here_opened_is_recorded_on_that_publications_stream() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    let (token, worktree) = stack.session("feature/published");
    world.commit_file(
        &worktree,
        "published.txt",
        "published\n",
        "feat: a published change",
    );
    let held = world
        .onevcs()
        .args(["publish", &token, "--draft"])
        .output()
        .expect("the binary runs");
    assert!(
        held.status.success(),
        "{}",
        String::from_utf8_lossy(&held.stderr)
    );
    let landed = world.person_merges(1, PersonMerge::Squash, MERGED_AT, HeadAfter::Kept);

    let read = stack.standings("main", &[1]);
    assert_eq!(standing(&read, 1)["state"]["landing"], true);
    let merged = world.events_of(&token, "change-merged");
    assert_eq!(merged.len(), 1, "on the session's own stream: {merged:#?}");
    assert_eq!(merged[0]["payload"]["sha"], landed);
    assert_eq!(merged[0]["payload"]["landed_at"], LANDED_AT);
    assert!(change_events(world, 1).is_empty(), "no stream of its own");
    stack.standings("main", &[1]);
    assert_eq!(world.events_of(&token, "change-merged").len(), 1);
}

#[test]
fn a_standing_read_by_a_credential_that_may_not_see_closed_issues_records_the_landing_with_none() {
    // GitHub refuses the whole query to a credential that may not see the issues a change
    // request closes. The standings are what the read is for, so it is asked again
    // without that selection: the landing is recorded, reporting no closures, and the
    // read says why.
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    let (token, worktree) = stack.session("feature/refused");
    world.commit_file(
        &worktree,
        "refused.txt",
        "refused\n",
        "feat: a refused change",
    );
    let held = world
        .onevcs()
        .args(["publish", &token, "--draft"])
        .output()
        .expect("the binary runs");
    assert!(
        held.status.success(),
        "{}",
        String::from_utf8_lossy(&held.stderr)
    );
    world.host_closes(1, &["acme-corp/stacked#12"]);
    world.refuse_closing_references("permission");
    let landed = world.person_merges(1, PersonMerge::Squash, MERGED_AT, HeadAfter::Kept);

    let before = world.host_calls().len();
    let output = stack.standings_output("main", &[url(1)], &[]);
    let read = succeeded(&output);
    assert_eq!(standing(&read, 1)["state"]["landing"], true, "{read}");
    // The refused query, and the same query without the closures: one request added.
    let queries: Vec<String> = world.host_calls()[before..]
        .iter()
        .filter(|call| call.starts_with("api graphql"))
        .cloned()
        .collect();
    assert_eq!(queries.len(), 2, "{queries:#?}");
    assert!(
        queries[0].contains("closingIssuesReferences("),
        "{queries:#?}"
    );
    assert!(
        !queries[1].contains("closingIssuesReferences("),
        "{queries:#?}"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains(
            "the host would not say which issues the change requests of acme-corp/stacked \
             close, so a landing this read records reports none: GraphQL: Resource not \
             accessible by personal access token (repository.c0.closingIssuesReferences)"
        ),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let merged = world.events_of(&token, "change-merged");
    assert_eq!(merged.len(), 1, "{merged:#?}");
    assert_eq!(merged[0]["payload"]["sha"], landed);
    assert_eq!(merged[0]["payload"]["closes"], json!([]), "{merged:#?}");
}

#[test]
fn a_standing_whose_closures_answer_nothing_can_be_read_out_of_records_the_landing_with_none() {
    // The query asked for the issues the change request closes and the host answered
    // the field with nothing a list of issues can be read out of. The standing is still
    // the answer; the landing reports no closures, and the read says why.
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    let (token, worktree) = stack.session("feature/unreadable");
    world.commit_file(
        &worktree,
        "unreadable.txt",
        "unreadable\n",
        "feat: an unreadable answer",
    );
    let held = world
        .onevcs()
        .args(["publish", &token, "--draft"])
        .output()
        .expect("the binary runs");
    assert!(
        held.status.success(),
        "{}",
        String::from_utf8_lossy(&held.stderr)
    );
    world.host_pull_answer(1, &json!({"closingIssuesReferences": null}));
    world.person_merges(1, PersonMerge::Squash, MERGED_AT, HeadAfter::Kept);

    let output = stack.standings_output("main", &[url(1)], &[]);
    let read = succeeded(&output);
    assert_eq!(standing(&read, 1)["state"]["landing"], true, "{read}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(&format!(
            "the host's answer about which issues {} closes could not be read",
            url(1)
        )),
        "{stderr}"
    );
    let merged = world.events_of(&token, "change-merged");
    assert_eq!(merged.len(), 1, "{merged:#?}");
    assert_eq!(merged[0]["payload"]["closes"], json!([]), "{merged:#?}");
}

/// One verdict's change request: its branch, what its head's rollup says, and the base.
struct Rollup {
    branch: &'static str,
    base: &'static str,
    checks: Vec<Check>,
}

fn check(name: &'static str, conclusion: &'static str, required: bool) -> Check {
    Check {
        name,
        status: "completed",
        conclusion: Some(conclusion),
        required,
    }
}

/// What a publication's check watch concluded about its head, in the shape a standing's
/// verdict is spelled: read off the `checks-settled` and `gate-run` it recorded where
/// the watch settled, and off the refusal where it did not.
fn watched(world: &World, token: &str, output: &Output) -> Value {
    let stderr = String::from_utf8_lossy(&output.stderr);
    if output.status.success() {
        let settled = world.events_of(token, "checks-settled");
        assert_eq!(settled.len(), 1, "{settled:#?}");
        let gate = world
            .events_of(token, "gate-run")
            .into_iter()
            .find(|run| run["payload"]["gate"] == "required-checks")
            .expect("the watch's gate run");
        let skipped = settled[0]["payload"]["skipped"].clone();
        return match settled[0]["payload"]["verdict"].as_str() {
            Some("passed-with-skipped") => {
                json!({"verdict": "passed-with-skipped", "skipped": skipped})
            }
            _ if gate["payload"]["checks"] == json!([]) => json!({"verdict": "none-required"}),
            _ => json!({"verdict": "passed"}),
        };
    }
    if stderr.contains("required check failed:") {
        return json!({"verdict": "failed", "failed": ["ci"]});
    }
    assert!(stderr.contains("checks unsettled:"), "{stderr}");
    assert!(
        stderr.contains("\"ci\" (no run yet)")
            || stderr.contains("completed with no verdict: \"ci\""),
        "{stderr}"
    );
    json!({"verdict": "pending", "waiting": ["ci"]})
}

#[test]
fn each_verdict_reads_as_the_publication_watch_reads_the_same_rollup() {
    let stack = Stack::new("{publication: change-open, approvals: none, drafts: {disabled: true}}");
    let world = &stack.world;
    world.git(&stack.checkout, &["push", "-q", "origin", "main:release"]);
    world.host_requires_on("main", &["ci"]);
    world.host_requires_on("release", &[]);
    let rollups = [
        Rollup {
            branch: "verdict/no-run-yet",
            base: "main",
            checks: vec![check("lint", "success", false)],
        },
        Rollup {
            branch: "verdict/green",
            base: "main",
            checks: vec![check("ci", "success", true)],
        },
        Rollup {
            branch: "verdict/skipped",
            base: "main",
            checks: vec![check("ci", "skipped", true)],
        },
        Rollup {
            branch: "verdict/failed",
            base: "main",
            checks: vec![check("ci", "failure", true)],
        },
        Rollup {
            branch: "verdict/cancelled",
            base: "main",
            checks: vec![check("ci", "cancelled", true)],
        },
        Rollup {
            branch: "verdict/none-required",
            base: "release",
            checks: vec![check("lint", "success", false)],
        },
    ];
    let mut through_the_watch = Vec::new();
    for (index, rollup) in rollups.iter().enumerate() {
        let opened = world
            .onevcs()
            .args([
                "session",
                "open",
                "stacked",
                "--branch",
                rollup.branch,
                "--base",
                rollup.base,
            ])
            .output()
            .expect("the binary runs");
        assert!(
            opened.status.success(),
            "{}",
            String::from_utf8_lossy(&opened.stderr)
        );
        let (token, worktree) = (token_of(&opened.stdout), worktree_of(&opened.stdout));
        world.commit_file(
            &worktree,
            &format!("verdict-{index}.txt"),
            "a change\n",
            "feat: one verdict",
        );
        let head = world.git(&worktree, &["rev-parse", "HEAD"]);
        world.host_checks_on(&head, &rollup.checks);
        let published = world
            .onevcs()
            .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1")
            .args(["publish", &token])
            .output()
            .expect("the binary runs");
        through_the_watch.push(watched(world, &token, &published));
    }

    let read = stack.standings("main", &[1, 2, 3, 4, 5, 6]);
    let verdicts: Vec<Value> = (1..=6)
        .map(|n| standing(&read, n)["checks"].clone())
        .collect();
    assert_eq!(
        verdicts,
        vec![
            json!({"verdict": "pending", "waiting": ["ci"]}),
            json!({"verdict": "passed"}),
            json!({"verdict": "passed-with-skipped", "skipped": ["ci"]}),
            json!({"verdict": "failed", "failed": ["ci"]}),
            json!({"verdict": "pending", "waiting": ["ci"]}),
            json!({"verdict": "none-required"}),
        ],
        "{read}"
    );
    assert_eq!(
        verdicts, through_the_watch,
        "the watch and the standings read agree"
    );

    // And a person reading them without --json reads each verdict in words.
    let mut command = world.onevcs();
    command.args(["change", "standings", IDENTITY, "--root", "main"]);
    for number in 1..=6 {
        command.args(["--change", &url(number)]);
    }
    let lines: Vec<String> = said(&command.output().expect("the binary runs"))
        .lines()
        .filter(|line| line.starts_with("https://"))
        .map(str::to_owned)
        .collect();
    let words = [
        "checks pending (\"ci\")",
        "checks passed",
        "checks passed with skipped (\"ci\")",
        "checks failed (\"ci\")",
        "checks pending (\"ci\")",
        "checks none required",
    ];
    assert_eq!(lines.len(), words.len(), "{lines:#?}");
    for (line, word) in lines.iter().zip(words) {
        assert!(line.ends_with(word), "{line:?} reads {word:?}");
    }

    // `onevcs-testing` mirrors the classifier for consumers' suites: the same six
    // rollups, read through its host, give the real classifier's answer for each.
    assert_eq!(
        mirrored(&rollups),
        verdicts,
        "onevcs-testing's verdicts drifted from onevcs's classifier"
    );
}

/// The verdict `onevcs-testing`'s host gives each rollup, its base declaring what the
/// world's base declares: `ci` for `main`, nothing for `release`.
fn mirrored(rollups: &[Rollup]) -> Vec<Value> {
    use onevcs::{ChangeSpec, Hosting, RequiredChecks, Sha};
    use onevcs_testing::MemoryHost;
    rollups
        .iter()
        .map(|rollup| {
            let required = match rollup.base {
                "main" => std::collections::BTreeSet::from(["ci".to_owned()]),
                _ => std::collections::BTreeSet::new(),
            };
            let host = MemoryHost::seeded(onevcs_testing::HostState {
                required_checks: Some(RequiredChecks {
                    checks: required,
                    unconsulted: std::collections::BTreeMap::new(),
                }),
                ..onevcs_testing::HostState::default()
            });
            let remote = host.for_repo(SLUG).expect("a host");
            let change = remote
                .open_change(ChangeSpec {
                    head: rollup.branch.to_owned(),
                    base: rollup.base.to_owned(),
                    title: format!("feat: {}", rollup.branch),
                    body: None,
                    draft: None,
                    draft_awaiting_checks: true,
                })
                .expect("the host opens it");
            let checks: Vec<onevcs::Check> = rollup
                .checks
                .iter()
                .map(|check| onevcs::Check {
                    name: check.name.to_owned(),
                    status: check.status.to_owned(),
                    conclusion: check.conclusion.map(str::to_owned),
                    required: check.required,
                    head: Some(change.head_sha.clone()),
                    url: None,
                    started_at: None,
                    completed_at: None,
                })
                .collect();
            host.set_head_checks(&Sha(change.head_sha.0.clone()), checks)
                .expect("the head's checks");
            let read = remote
                .change_standings(rollup.base, std::slice::from_ref(&change.id))
                .expect("the host reads");
            serde_json::to_value(&read.standings[0].checks).expect("a verdict serializes")
        })
        .collect()
}

#[test]
fn a_hundred_and_twenty_change_requests_are_three_queries_and_no_rest_request() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    stack.branch("feature/wide", "main", "wide.txt");
    let numbers: Vec<usize> = (0..120)
        .map(|_| stack.open("feature/wide", "main", true))
        .collect();

    let before = world.ledger().len();
    let read = stack.standings("main", &numbers);
    let calls = since(world, before);
    assert_eq!(read["standings"].as_array().map(Vec::len), Some(120));
    let methods: Vec<&str> = calls
        .iter()
        .filter_map(|call| call["method"].as_str())
        .collect();
    assert_eq!(methods, ["graphql standings"; 3], "{calls:#?}");
    assert_eq!(charged(&calls)["rest_requests"], 0);
    assert_eq!(read["cost"], charged(&calls));
    // Two points for each query of 50 — each alias's last-commit, rollup and closures
    // connections, 150 nodes with the declarations' 27 — and one for the query of 20.
    assert_eq!(read["cost"]["graphql_points"], 5);
    let named: Vec<usize> = calls
        .iter()
        .map(|call| call["changes"].as_array().map_or(0, Vec::len))
        .collect();
    assert_eq!(named, [50, 50, 20]);
}

#[test]
fn drafts_sharing_a_base_read_its_required_set_once_per_call_across_batches() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    world.git(&stack.checkout, &["push", "-q", "origin", "main:release"]);
    let on_main = stack.branch("feature/on-main", "main", "on-main.txt");
    let on_release = stack.branch("feature/on-release", "release", "on-release.txt");
    world.host_requires_on("main", &["ci"]);
    world.host_requires_on("release", &[]);
    world.host_checks_on(&on_main, &[check("ci", "success", true)]);
    world.host_checks_on(&on_release, &[check("lint", "success", false)]);
    // Alternating, so every batch — the third, of ten, included — carries both bases.
    let numbers: Vec<usize> = (0..110)
        .map(|at| match at % 2 {
            0 => stack.open("feature/on-main", "main", true),
            _ => stack.open("feature/on-release", "release", true),
        })
        .collect();

    let calls_before = world.host_calls().len();
    let before = world.ledger().len();
    let read = stack.standings("main", &numbers);
    let ledger = since(world, before);
    let methods: Vec<&str> = ledger
        .iter()
        .filter_map(|call| call["method"].as_str())
        .collect();
    assert_eq!(methods, ["graphql standings"; 3], "{ledger:#?}");
    assert_eq!(read["cost"], charged(&ledger));
    assert_eq!(
        read["cost"],
        json!({"graphql_points": 5, "rest_requests": 0})
    );

    // What the three queries asked: the repository's declarations once, in the first,
    // and never a base's rules under any alias.
    let queries: Vec<String> = world
        .host_calls()
        .into_iter()
        .skip(calls_before)
        .filter(|call| call.starts_with("api graphql") && call.contains("statusCheckRollup"))
        .collect();
    assert_eq!(queries.len(), 3);
    let counted = |needle: &str| -> Vec<usize> {
        queries
            .iter()
            .map(|query| query.matches(needle).count())
            .collect()
    };
    assert_eq!(counted("rulesets(first: "), [1, 0, 0]);
    assert_eq!(counted("branchProtectionRules(first: "), [1, 0, 0]);
    assert_eq!(
        counted("rules(first: "),
        [1, 0, 0],
        "a ruleset's rules, once"
    );
    assert_eq!(counted("branchProtectionRule {"), [0, 0, 0]);
    assert_eq!(counted("baseRef { name }"), [50, 50, 10]);

    // And every draft's verdict is its base's, the third batch's as much as the first's.
    for (at, number) in numbers.iter().enumerate() {
        let expected = match at % 2 {
            0 => json!({"verdict": "passed"}),
            _ => json!({"verdict": "none-required"}),
        };
        assert_eq!(
            standing(&read, *number)["checks"],
            expected,
            "draft {number}"
        );
    }
}

#[test]
fn a_classic_rule_naming_a_base_exactly_is_the_one_applied_over_an_older_wildcard() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    world.git(&stack.checkout, &["push", "-q", "origin", "main:dev"]);
    // An older wildcard rule requires `legacy`; a newer one naming `main` requires `ci`.
    // GitHub applies the exact one to `main`, so `main` never waits for `legacy` — and
    // `dev`, which only the wildcard names, does.
    world.host_classic_rules(&[("*", &["legacy"]), ("main", &["ci"])]);
    // A ruleset applies beside whichever classic rule does, and combines with it.
    world.host_requires_on("main", &["lint"]);
    world.host_requires_on("dev", &[]);
    let on_main = stack.branch("feature/on-main", "main", "on-main.txt");
    let on_dev = stack.branch("feature/on-dev", "dev", "on-dev.txt");
    world.host_checks_on(
        &on_main,
        &[
            check("ci", "success", false),
            check("lint", "success", false),
        ],
    );
    world.host_checks_on(&on_dev, &[check("ci", "success", false)]);
    let main_draft = stack.open("feature/on-main", "main", true);
    let dev_draft = stack.open("feature/on-dev", "dev", true);

    let before = world.ledger().len();
    let read = stack.standings("main", &[main_draft, dev_draft]);
    assert_eq!(since(world, before).len(), 1, "still one query");
    assert_eq!(
        standing(&read, main_draft)["checks"],
        json!({"verdict": "passed"}),
        "main requires its exact rule's ci and its ruleset's lint, and not the wildcard's legacy"
    );
    assert_eq!(
        standing(&read, dev_draft)["checks"],
        json!({"verdict": "pending", "waiting": ["legacy"]}),
        "dev is named only by the wildcard"
    );
}

#[test]
fn of_two_overlapping_classic_patterns_the_older_is_the_one_applied() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    world.git(&stack.checkout, &["push", "-q", "origin", "main:release-1"]);
    // Both patterns match `release-1`; neither names it exactly, so the one created
    // first is the one GitHub applies — whatever order the host lists them in.
    world.host_classic_rules(&[("release-*", &["older"]), ("rel*", &["newer"])]);
    world.host_requires_on("release-1", &[]);
    let head = stack.branch("feature/on-release", "release-1", "on-release.txt");
    world.host_checks_on(&head, &[check("older", "success", false)]);
    let draft = stack.open("feature/on-release", "release-1", true);

    let read = stack.standings("main", &[draft]);
    assert_eq!(
        standing(&read, draft)["checks"],
        json!({"verdict": "passed"}),
        "release-1 requires the older rule's check alone"
    );
}

#[test]
fn a_classic_pattern_applies_to_exactly_the_bases_githubs_fnmatch_matches() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    // Each rule's pattern, the check it requires, the base it matches and one it does not
    // — the one beside the other in each pair differing only where the wildcard decides.
    let cases: &[(&str, &str, &str, &str)] = &[
        ("release-[0-9]", "class", "release-1", "release-x"),
        ("hot[!a-c]", "negated", "hotd", "hota"),
        ("x?y", "one", "x1y", "x/y"),
        ("team/**", "deep", "team/a/b", "teams/a"),
        (
            "**/hotfix",
            "segments",
            "deploy/eu/hotfix",
            "deploy/hotfixes",
        ),
        ("v[12x]", "members", "vx", "v3"),
    ];
    let rules: Vec<(&str, &[&str])> = cases
        .iter()
        .map(|(pattern, check, _, _)| (*pattern, std::slice::from_ref(check)))
        .collect();
    world.host_classic_rules(&rules);
    let mut drafts = Vec::new();
    for (at, (_, check, matched, unmatched)) in cases.iter().enumerate() {
        for (side, base) in [("in", matched), ("out", unmatched)] {
            world.git(
                &stack.checkout,
                &["push", "-q", "origin", &format!("main:{base}")],
            );
            let head = format!("feature/{at}-{side}");
            stack.branch(&head, base, &format!("{at}-{side}.txt"));
            drafts.push((stack.open(&head, base, true), *check, *base, side == "in"));
        }
    }

    let numbers: Vec<usize> = drafts.iter().map(|(number, ..)| *number).collect();
    let read = stack.standings("main", &numbers);
    for (number, check, base, matched) in drafts {
        // No run of any check exists, so a base the rule applies to waits on its check
        // and one it does not apply to requires nothing at all.
        let expected = if matched {
            json!({"verdict": "pending", "waiting": [check]})
        } else {
            json!({"verdict": "none-required"})
        };
        assert_eq!(standing(&read, number)["checks"], expected, "{base}");
    }
}

#[test]
fn a_classic_pattern_this_build_cannot_evaluate_leaves_a_base_pending_never_none_required() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    world.git(&stack.checkout, &["push", "-q", "origin", "main:dev"]);
    world.git(&stack.checkout, &["push", "-q", "origin", "main:release-1"]);
    // `release-[0-9]` is older and evaluable, so it decides `release-1` before the brace
    // is reached; for `dev` nothing evaluable matches first, so which rule applies there
    // is not known — and a required check with no run must not read as nothing required.
    world.host_classic_rules(&[("release-[0-9]", &["class"]), ("{main,dev}", &["braced"])]);
    stack.branch("feature/on-dev", "dev", "on-dev.txt");
    stack.branch("feature/on-release", "release-1", "on-release.txt");
    let on_dev = stack.open("feature/on-dev", "dev", true);
    let on_release = stack.open("feature/on-release", "release-1", true);

    let read = stack.standings("main", &[on_dev, on_release]);
    assert_eq!(
        standing(&read, on_dev)["checks"],
        json!({"verdict": "pending", "waiting": []}),
        "a base whose rule cannot be told waits"
    );
    assert_eq!(
        standing(&read, on_release)["checks"],
        json!({"verdict": "pending", "waiting": ["class"]}),
        "an older evaluable match is applied whatever a newer rule spells"
    );

    // An escape, a class never closed and a class holding nothing are each a spelling
    // this build does not evaluate, so each leaves `dev` waiting rather than free.
    for spelled in ["de\\v", "dev[", "d[]ev"] {
        world.host_classic_rules(&[(spelled, &["odd"])]);
        let read = stack.standings("main", &[on_dev]);
        assert_eq!(
            standing(&read, on_dev)["checks"],
            json!({"verdict": "pending", "waiting": []}),
            "{spelled}"
        );
    }
}

#[test]
fn a_ruleset_pattern_this_build_cannot_evaluate_leaves_a_base_pending_never_none_required() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    world.git(&stack.checkout, &["push", "-q", "origin", "main:dev"]);
    // A ruleset whose ref condition holds a brace may or may not apply to `dev`.
    world.host_requires_on("odd{name}", &["braced"]);
    stack.branch("feature/on-dev", "dev", "on-dev.txt");
    let on_dev = stack.open("feature/on-dev", "dev", true);

    let read = stack.standings("main", &[on_dev]);
    assert_eq!(
        standing(&read, on_dev)["checks"],
        json!({"verdict": "pending", "waiting": []}),
    );
}

#[test]
fn a_declaration_whose_required_checks_or_patterns_are_not_names_is_refused_not_dropped() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    // Each answer below is one GitHub's schema would not give, on purpose.
    host_misbehaves(world, "departs-from-github");
    stack.branch("feature/a", "main", "a.txt");
    let draft = stack.open("feature/a", "main", true);
    let page = |nodes: Value| json!({"pageInfo": {"hasNextPage": false}, "nodes": nodes});
    let ruleset = |include: Value, checks: Value| {
        json!({
            "target": "BRANCH",
            "enforcement": "ACTIVE",
            "conditions": {"refName": {"include": include, "exclude": []}},
            "rules": page(json!([{
                "type": "REQUIRED_STATUS_CHECKS",
                "parameters": {"requiredStatusChecks": checks},
            }])),
        })
    };
    let malformed = [
        (
            json!({"rulesets": page(json!([ruleset(json!(["~ALL"]), json!([{"context": 7}]))]))}),
            "a ruleset requires a status check GitHub did not name",
        ),
        (
            json!({"rulesets": page(json!([ruleset(json!([7]), json!([{"context": "ci"}]))]))}),
            "a ruleset's include ref patterns with 7, which is not a name",
        ),
        (
            json!({"branchProtectionRules": page(json!([{
                "databaseId": 1, "pattern": "main", "requiredStatusCheckContexts": "ci",
            }]))}),
            "requires as \"ci\", which is not a list",
        ),
        (
            json!({"rulesets": {"pageInfo": {"hasNextPage": false}}}),
            "the repository's rulesets without its nodes",
        ),
        (
            json!({"rulesets": page(json!([{
                "target": "BRANCH",
                "enforcement": "ACTIVE",
                "conditions": {"refName": {"include": ["~ALL"], "exclude": []}},
                "rules": page(json!([{"type": "REQUIRED_STATUS_CHECKS", "parameters": {}}])),
            }]))}),
            "a ruleset requires status checks and does not say which",
        ),
        (
            json!({"branchProtectionRules": page(json!([{
                "pattern": "main", "requiredStatusCheckContexts": ["ci"],
            }]))}),
            "without its databaseId",
        ),
        (
            json!({"rulesets": null}),
            "without the repository's rulesets",
        ),
        (
            json!({"branchProtectionRules": null}),
            "without its branch protection rules",
        ),
    ];
    for (declarations, says) in malformed {
        world.host_declarations(&declarations);
        refused(&stack.standings_output("main", &[url(draft)], &[]), 2, says);
    }
    assert!(
        standings_events(world).is_empty(),
        "a refused read records nothing"
    );
}

#[test]
fn a_declaration_read_in_part_leaves_a_base_pending_and_one_that_requires_nothing_is_skipped() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    stack.branch("feature/a", "main", "a.txt");
    let draft = stack.open("feature/a", "main", true);
    let page =
        |more: bool, nodes: Value| json!({"pageInfo": {"hasNextPage": more}, "nodes": nodes});
    let ruleset = |enforcement: &str, rules: Value| {
        json!({
            "target": "BRANCH",
            "enforcement": enforcement,
            "conditions": {"refName": {"include": ["~ALL"], "exclude": []}},
            "rules": rules,
        })
    };
    let requires_ci = json!([{
        "type": "REQUIRED_STATUS_CHECKS",
        "parameters": {"requiredStatusChecks": [{"context": "ci"}]},
    }]);
    // More rulesets, or more rules in one, than one page of the read holds: what a merge
    // into `main` requires is not known whole, so nothing reads as nothing required.
    for declarations in [
        json!({"rulesets": page(true, json!([]))}),
        json!({"rulesets": page(false, json!([ruleset("ACTIVE", page(true, requires_ci.clone()))]))}),
    ] {
        world.host_declarations(&declarations);
        let read = stack.standings("main", &[draft]);
        assert_eq!(
            standing(&read, draft)["checks"],
            json!({"verdict": "pending", "waiting": []}),
            "{declarations}"
        );
    }
    // A ruleset only evaluated, and an active one whose rules require no status check,
    // require nothing of a merge — and that is the host's complete answer.
    world.host_declarations(&json!({"rulesets": page(false, json!([
        ruleset("EVALUATE", page(false, requires_ci)),
        ruleset("ACTIVE", page(false, json!([{"type": "DELETION", "parameters": null}]))),
    ])), "branchProtectionRules": page(false, json!([{
        "databaseId": 1, "pattern": "main", "requiredStatusCheckContexts": null,
    }]))}));
    let read = stack.standings("main", &[draft]);
    assert_eq!(
        standing(&read, draft)["checks"],
        json!({"verdict": "none-required"})
    );
}

/// A rollup holding the one context `context` describes.
fn rollup_of(context: Value) -> Value {
    last_commit(json!({"contexts": {"pageInfo": {"hasNextPage": false}, "nodes": [context]}}))
}

/// A change request's answer whose last commit carries `rollup`, as GitHub answers
/// `commits(last: 1) { nodes { commit { statusCheckRollup } } }`.
fn last_commit(rollup: Value) -> Value {
    json!({"commits": {"nodes": [{"commit": {"statusCheckRollup": rollup}}]}})
}

#[test]
fn a_status_context_reads_by_its_state_as_a_check_run_reads_by_its_conclusion() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    world.host_requires_on("main", &["legacy-ci"]);
    stack.branch("feature/a", "main", "a.txt");
    let draft = stack.open("feature/a", "main", true);
    for (state, verdict) in [
        ("SUCCESS", json!({"verdict": "passed"})),
        (
            "FAILURE",
            json!({"verdict": "failed", "failed": ["legacy-ci"]}),
        ),
        (
            "ERROR",
            json!({"verdict": "failed", "failed": ["legacy-ci"]}),
        ),
        (
            "PENDING",
            json!({"verdict": "pending", "waiting": ["legacy-ci"]}),
        ),
    ] {
        world.host_pull_answer(
            draft,
            &rollup_of(json!({
                "__typename": "StatusContext",
                "context": "legacy-ci",
                "state": state,
                "targetUrl": "https://ci.example/legacy/1",
                "createdAt": "2026-09-30T12:00:00Z",
                "isRequired": true,
            })),
        );
        let read = stack.standings("main", &[draft]);
        assert_eq!(standing(&read, draft)["checks"], verdict, "{state}");
    }
}

#[test]
fn a_change_request_the_host_describes_incompletely_is_refused_and_records_nothing() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    // Each answer below is one GitHub's schema would not give, on purpose.
    host_misbehaves(world, "departs-from-github");
    stack.branch("feature/a", "main", "a.txt");
    let draft = stack.open("feature/a", "main", true);
    let run = |without: &str| {
        let mut context = json!({
            "__typename": "CheckRun",
            "name": "ci",
            "status": "COMPLETED",
            "conclusion": "SUCCESS",
            "isRequired": true,
        });
        context.as_object_mut().expect("an object").remove(without);
        rollup_of(context)
    };
    let malformed = [
        (json!({"url": "not a url"}), "which is not one"),
        (json!({"url": null}), "without its url"),
        (
            json!({"url": url(9)}),
            "where 1 were asked about, or not in the order asked",
        ),
        (
            json!({"headRefOid": ""}),
            "without the commit its head is at",
        ),
        (
            json!({"isDraft": null}),
            "without saying whether it is a draft",
        ),
        (
            json!({"state": "QUEUED"}),
            "which is none of OPEN, MERGED or CLOSED",
        ),
        (
            json!({"state": "MERGED", "mergeCommit": null}),
            "merged without naming the commit it merged as",
        ),
        (run("isRequired"), "without its isRequired"),
        (run("name"), "without its name"),
        (run("status"), "without its status"),
        (
            rollup_of(
                json!({"__typename": "StatusContext", "state": "SUCCESS", "isRequired": true}),
            ),
            "without its context",
        ),
        (
            rollup_of(json!({"__typename": "StatusContext", "context": "ci", "isRequired": true})),
            "without its state",
        ),
    ];
    for (answer, says) in malformed {
        world.host_pull_answer(draft, &answer);
        refused(&stack.standings_output("main", &[url(draft)], &[]), 2, says);
    }
    assert!(
        standings_events(world).is_empty(),
        "a refused read records nothing"
    );
}

#[test]
fn ten_drafts_review_feedback_is_one_query_and_each_read_is_the_per_draft_reads() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    let reviews = &stack.reviews;
    let mut numbers = Vec::new();
    for draft in 0..10 {
        let branch = format!("draft/{draft}");
        stack.branch(&branch, "main", &format!("draft-{draft}.txt"));
        let number = stack.open(&branch, "main", true);
        reviews.pull(number as u64);
        let thread = reviews.thread(
            number as u64,
            "src/lib.rs",
            Some(3),
            VIEWER,
            "Say why here.",
        );
        reviews.thread_reply(number as u64, &thread.thread, VIEWER, "And cite the plan.");
        reviews.review(
            number as u64,
            "CHANGES_REQUESTED",
            VIEWER,
            "The change needs a rationale.",
        );
        reviews.conversation(number as u64, VIEWER, "Mention the synthetic base.");
        if draft == 3 {
            // A reply this crate posted, read as ours by its marker and nothing else.
            reviews.conversation(
                number as u64,
                VIEWER,
                &format!(
                    "Done.\n\n<!-- onevcs:reply in-reply-to={} key=k1 -->",
                    thread.comment
                ),
            );
        }
        numbers.push(number);
    }
    let changes: Vec<String> = numbers.iter().map(|n| url(*n)).collect();

    let before = world.ledger().len();
    let read = succeeded(&stack.standings_output("main", &changes, &["--review"]));
    let calls = since(world, before);
    assert_eq!(calls.len(), 1, "{calls:#?}");
    assert_eq!(calls[0]["method"], "graphql review-standings");
    assert_eq!(
        calls[0]["graphql_points"], 6,
        "the measured charge over ten drafts"
    );
    assert_eq!(calls[0]["rest_requests"], 0);
    assert_eq!(
        read["cost"],
        json!({"graphql_points": 6, "rest_requests": 0})
    );
    // One `review-comments-read` per draft, as a read of it by URL records one, beside
    // the one `change-standings-read`.
    let recorded = kinds(&change_events(world, numbers[0]), "review-comments-read");
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0]["phase"], "review");
    assert_eq!(recorded[0]["payload"]["change_url"], url(numbers[0]));
    assert_eq!(
        recorded[0]["payload"]["count"], 4,
        "a thread of two, a review, a comment"
    );
    assert_eq!(recorded[0]["payload"]["unchanged"], false);
    assert_eq!(
        recorded[0]["payload"]["cost"],
        json!({"graphql_points": 0, "rest_requests": 0})
    );
    let read_events = kinds(&standings_events(world), "change-standings-read");
    assert_eq!(read_events.len(), 1);
    assert_eq!(
        read_events[0]["payload"],
        json!({"repo": IDENTITY, "count": 10, "landed": [], "cost": read["cost"]})
    );

    let without_cost = |value: &Value| {
        let mut value = value.clone();
        value.as_object_mut().expect("a read").remove("cost");
        value
    };
    let reads = read["reads"].as_array().expect("reads").clone();
    for (at, number) in numbers.iter().enumerate() {
        let one = succeeded(
            &world
                .onevcs()
                .args(["change", "comments", &url(*number), "--json"])
                .output()
                .expect("the binary runs"),
        );
        assert_eq!(
            without_cost(&reads[at]),
            without_cost(&one),
            "draft {number}"
        );
        assert_eq!(
            read["standings"][at]["url"],
            url(*number),
            "beside its standing"
        );
        assert_eq!(read["standings"][at]["draft"], true);
    }
    assert!(reads[3]["comments"]
        .as_array()
        .expect("comments")
        .iter()
        .any(|comment| comment["ours"] == true));

    // From the markers it answered, with something new on one draft only: the same read
    // either way, from the same marker.
    reviews.conversation(numbers[5] as u64, VIEWER, "One more thing.");
    let marked: Vec<String> = numbers
        .iter()
        .zip(&reads)
        .map(|(number, read)| {
            format!(
                "{}={}",
                url(*number),
                read["marker"].as_str().expect("a marker")
            )
        })
        .collect();
    let next = succeeded(&stack.standings_output("main", &marked, &["--review"]));
    let next_reads = next["reads"].as_array().expect("reads").clone();
    for (at, number) in numbers.iter().enumerate() {
        let one = succeeded(
            &world
                .onevcs()
                .args([
                    "change",
                    "comments",
                    &url(*number),
                    "--since",
                    reads[at]["marker"].as_str().expect("a marker"),
                    "--json",
                ])
                .output()
                .expect("the binary runs"),
        );
        assert_eq!(
            without_cost(&next_reads[at]),
            without_cost(&one),
            "draft {number}"
        );
        assert_eq!(next_reads[at]["unchanged"], at != 5);
    }

    // And from those markers, with nothing new anywhere, every draft is unchanged.
    let marked: Vec<String> = numbers
        .iter()
        .zip(&next_reads)
        .map(|(number, read)| {
            format!(
                "{}={}",
                url(*number),
                read["marker"].as_str().expect("a marker")
            )
        })
        .collect();
    let quiet = succeeded(&stack.standings_output("main", &marked, &["--review"]));
    assert!(quiet["reads"]
        .as_array()
        .expect("reads")
        .iter()
        .all(|read| read["unchanged"] == true && read["comments"] == json!([])));
    assert_eq!(
        kinds(&change_events(world, numbers[0]), "review-comments-read").len(),
        5,
        "one per read of it: three batched, two per-draft"
    );
    assert_eq!(
        kinds(&standings_events(world), "change-standings-read").len(),
        3
    );
}

#[test]
fn a_draft_whose_feedback_runs_past_one_page_is_read_whole_rather_than_answered_from_a_part() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    let reviews = &stack.reviews;
    stack.branch("draft/short", "main", "short.txt");
    stack.branch("draft/long", "main", "long.txt");
    let short = stack.open("draft/short", "main", true);
    let long = stack.open("draft/long", "main", true);
    reviews.pull(short as u64);
    reviews.pull(long as u64);
    reviews.conversation(short as u64, VIEWER, "One thing.");
    // More conversation comments than one page of the query holds.
    for at in 0..105 {
        reviews.conversation(long as u64, VIEWER, &format!("Point {at}."));
    }

    let before = world.ledger().len();
    let read = succeeded(&stack.standings_output("main", &[url(short), url(long)], &["--review"]));
    let calls = since(world, before);
    let methods: Vec<&str> = calls
        .iter()
        .filter_map(|call| call["method"].as_str())
        .collect();
    assert_eq!(
        methods,
        [
            "graphql review-standings",
            "graphql review",
            "graphql review"
        ],
        "the batch, then the long draft read whole over its two pages: {calls:#?}"
    );
    assert_eq!(read["cost"], charged(&calls));
    assert_eq!(
        read["reads"][1]["comments"].as_array().map(Vec::len),
        Some(105),
        "every comment, not the first page's"
    );
    let one = succeeded(
        &world
            .onevcs()
            .args(["change", "comments", &url(long), "--json"])
            .output()
            .expect("the binary runs"),
    );
    assert_eq!(read["reads"][1]["comments"], one["comments"]);
    assert_eq!(read["reads"][1]["marker"], one["marker"]);
}

#[test]
fn a_draft_on_its_parents_branch_moves_to_the_root_with_its_body_in_one_write() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    stack.branch("feature/a", "main", "a.txt");
    stack.branch("feature/b", "feature/a", "b.txt");
    let parent = stack.open("feature/a", "main", true);
    let child = stack.open("feature/b", "feature/a", true);
    let body = stack.body_file("body", "The b change, now on the root.\n\nIt stands alone.");

    let before = world.ledger().len();
    let moved =
        succeeded(&stack.retarget(child, "main", &["--body-file", &body.to_string_lossy()]));
    let calls = since(world, before);
    assert_eq!(writes(&calls).len(), 1, "one write: {calls:#?}");
    assert!(writes(&calls)[0]["method"]
        .as_str()
        .is_some_and(|method| method.ends_with(&format!("/pulls/{child}"))));
    assert_eq!(moved["outcome"], "retargeted");
    assert_eq!(
        (moved["from"].as_str(), moved["to"].as_str()),
        (Some("feature/a"), Some("main"))
    );
    // The boundary check's own read of the repository's visibility is the boundary's;
    // the reads of the change request and the write are what the call charges.
    let ours: Vec<Value> = calls
        .iter()
        .filter(|call| call["method"] != format!("api repos/{SLUG}"))
        .cloned()
        .collect();
    assert_eq!(moved["cost"], charged(&ours));
    let held = world.change_request(child);
    assert_eq!(held["PR_BASE"], "main");
    assert_eq!(held["DRAFT"], "true", "still a draft");
    assert_eq!(
        world.change_request_body(child),
        "The b change, now on the root.\n\nIt stands alone."
    );
    let read = stack.standings("main", &[child]);
    assert_eq!(standing(&read, child)["base"], "main");
    assert_eq!(
        standing(&read, child)["body"],
        "The b change, now on the root.\n\nIt stands alone."
    );
    let recorded = kinds(&change_events(world, child), "change-retargeted");
    assert_eq!(recorded.len(), 1);
    assert_eq!(
        recorded[0]["payload"],
        json!({"change_url": url(child), "from": "feature/a", "to": "main", "outcome": "retargeted", "body_written": true})
    );
    assert_eq!(recorded[0]["phase"], "review");

    // Again, with no body: nothing to write, and nothing written.
    let before = world.ledger().len();
    let unchanged = succeeded(&stack.retarget(child, "main", &[]));
    assert_eq!(unchanged["outcome"], "unchanged");
    assert!(writes(&since(world, before)).is_empty());
    let recorded = kinds(&change_events(world, child), "change-retargeted");
    assert_eq!(recorded.len(), 2);
    assert_eq!(recorded[1]["payload"]["outcome"], "unchanged");
    assert_eq!(recorded[1]["payload"]["body_written"], false);
    assert_eq!(world.change_request(parent)["PR_BASE"], "main");

    // A person moving it back on the host is what the next read reports.
    world.person_retargets(child, "feature/a");
    let read = stack.standings("main", &[child]);
    assert_eq!(standing(&read, child)["base"], "feature/a");
}

#[test]
fn a_draft_the_host_already_retargeted_off_a_deleted_parent_is_unchanged() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    stack.branch("feature/c", "main", "c.txt");
    stack.branch("feature/d", "feature/c", "d.txt");
    let parent = stack.open("feature/c", "main", true);
    let child = stack.open("feature/d", "feature/c", true);
    world.person_merges(
        parent,
        PersonMerge::Squash,
        MERGED_AT,
        HeadAfter::Deleted(Dependants::Retargeted),
    );
    let before = world.ledger().len();
    let moved = succeeded(&stack.retarget(child, "main", &[]));
    assert_eq!(moved["outcome"], "unchanged");
    assert_eq!(moved["from"], "main");
    assert!(writes(&since(world, before)).is_empty());
}

#[test]
fn a_retarget_of_a_merged_or_closed_change_request_or_onto_a_missing_base_writes_nothing() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    stack.branch("feature/a", "main", "a.txt");
    stack.branch("feature/b", "feature/a", "b.txt");
    stack.branch("feature/merged", "main", "merged.txt");
    stack.branch("feature/closed", "main", "closed.txt");
    let parent = stack.open("feature/a", "main", true);
    let child = stack.open("feature/b", "feature/a", true);
    let merged = stack.open("feature/merged", "main", false);
    let closed = stack.open("feature/closed", "main", false);
    world.person_merges(merged, PersonMerge::Squash, MERGED_AT, HeadAfter::Kept);
    world.close_change_request(closed);
    world.git(&stack.checkout, &["push", "-q", "origin", "main:release"]);
    let refs = stack.origin_refs();

    let before = world.ledger().len();
    refused(
        &stack.retarget(merged, "release", &[]),
        2,
        "has merged into \"main\"",
    );
    refused(&stack.retarget(closed, "release", &[]), 2, "is closed");
    refused(
        &stack.retarget(parent, "feature/nowhere", &[]),
        2,
        "holds no branch \"feature/nowhere\"",
    );
    refused(
        &stack.retarget(
            child,
            "main",
            &["--remove-restored-base", "--repo", IDENTITY],
        ),
        2,
        "is not a base `onevcs change reopen` restored",
    );
    refused(
        &world
            .onevcs()
            .args(["change", "retarget", "pull/2", "--base", "main"])
            .output()
            .expect("the binary runs"),
        2,
        "\"pull/2\" is not a change request's URL",
    );
    assert!(
        writes(&since(world, before)).is_empty(),
        "{:#?}",
        since(world, before)
    );
    assert_eq!(stack.origin_refs(), refs, "nothing was deleted or pushed");
    assert_eq!(world.change_request(child)["PR_BASE"], "feature/a");
    let read = said(
        &world
            .onevcs()
            .args(["change", "standings", IDENTITY, "--root", "release"])
            .args(["--change", &url(merged), "--change", &url(closed)])
            .output()
            .expect("the binary runs"),
    );
    assert!(
        read.contains(&format!("{} — merged into main at ", url(merged))),
        "{read}"
    );
    assert!(
        !read.contains("(a landing)"),
        "main is not the root asked about: {read}"
    );
    assert!(
        read.contains(&format!("{} — closed; base main", url(closed))),
        "{read}"
    );
    for number in [parent, child, merged, closed] {
        assert!(
            kinds(&change_events(world, number), "change-retargeted").is_empty(),
            "a call that fails records nothing"
        );
    }
}

#[test]
fn a_body_for_a_change_request_already_on_its_base_is_written_alone() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    stack.branch("feature/a", "main", "a.txt");
    let draft = stack.open("feature/a", "main", true);
    let body = stack.body_file("body", "The a change, described again.");

    // Nothing is left behind by a move that does not move, so nothing is deleted.
    let refs = stack.origin_refs();
    let before = world.ledger().len();
    refused(
        &stack.retarget(draft, "main", &["--remove-restored-base"]),
        2,
        "already targets \"main\", so no base is left behind",
    );
    assert!(writes(&since(world, before)).is_empty());
    assert_eq!(stack.origin_refs(), refs);

    let before = world.ledger().len();
    let written =
        succeeded(&stack.retarget(draft, "main", &["--body-file", &body.to_string_lossy()]));
    assert_eq!(written["outcome"], "unchanged");
    assert_eq!(
        (written["from"].as_str(), written["to"].as_str()),
        (Some("main"), Some("main"))
    );
    assert_eq!(writes(&since(world, before)).len(), 1, "the body, alone");
    assert_eq!(
        world.change_request_body(draft),
        "The a change, described again."
    );
    assert_eq!(world.change_request(draft)["DRAFT"], "true");
    let recorded = kinds(&change_events(world, draft), "change-retargeted");
    assert_eq!(recorded.len(), 1);
    assert_eq!(
        recorded[0]["payload"],
        json!({"change_url": url(draft), "from": "main", "to": "main", "outcome": "unchanged", "body_written": true})
    );
}

#[test]
fn a_restored_base_someone_else_deleted_first_is_reported_after_the_move() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    let parent_head = stack.branch("feature/a", "main", "a.txt");
    stack.branch("feature/b", "feature/a", "b.txt");
    let parent = stack.open("feature/a", "main", true);
    let child = stack.open("feature/b", "feature/a", true);
    world.person_merges(
        parent,
        PersonMerge::Squash,
        MERGED_AT,
        HeadAfter::Deleted(Dependants::Closed),
    );
    succeeded(&stack.reopen(child, &parent_head));
    // Somebody deletes the restored branch before this host retargets away from it.
    world.git(&stack.origin, &["update-ref", "-d", "refs/heads/feature/a"]);

    refused(
        &stack.retarget(child, "main", &["--remove-restored-base"]),
        2,
        "the restored base \"feature/a\" is already gone from the origin",
    );
    assert_eq!(
        world.change_request(child)["PR_BASE"],
        "main",
        "the move itself was made"
    );
}

#[test]
fn a_reopen_of_a_change_request_that_is_not_closed_or_at_a_commit_nobody_has_writes_nothing() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    let parent_head = stack.branch("feature/a", "main", "a.txt");
    stack.branch("feature/b", "feature/a", "b.txt");
    stack.branch("feature/open", "main", "open.txt");
    let parent = stack.open("feature/a", "main", true);
    let child = stack.open("feature/b", "feature/a", true);
    let open = stack.open("feature/open", "main", true);
    world.person_merges(
        parent,
        PersonMerge::Squash,
        MERGED_AT,
        HeadAfter::Deleted(Dependants::Closed),
    );
    let refs = stack.origin_refs();

    let before = world.ledger().len();
    refused(
        &stack.reopen(child, "not-a-commit"),
        2,
        "\"not-a-commit\" is not a commit id",
    );
    refused(&stack.reopen(open, &parent_head), 2, "is open, not closed");
    refused(
        &stack.reopen(parent, &parent_head),
        2,
        "is merged, not closed",
    );
    refused(
        &stack.reopen(child, &"0123456789abcdef".repeat(3)[..40]),
        2,
        "is not a commit",
    );
    assert!(writes(&since(world, before)).is_empty());
    assert_eq!(stack.origin_refs(), refs, "nothing was restored");
    assert_eq!(world.change_request(child)["CLOSED"], "true");
    for number in [parent, child, open] {
        assert!(kinds(&change_events(world, number), "change-reopened").is_empty());
    }
}

/// Make the substituted host misbehave in the way `flag` names (`standings_host.rs`).
fn host_misbehaves(world: &World, flag: &str) {
    std::fs::write(world.path(format!("gh-state/{flag}")), "").expect("a host flag");
}

fn host_behaves(world: &World, flag: &str) {
    std::fs::remove_file(world.path(format!("gh-state/{flag}"))).expect("a host flag");
}

#[test]
fn a_host_that_answers_a_move_or_a_reopen_other_than_as_asked_is_refused() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    stack.branch("feature/a", "main", "a.txt");
    stack.branch("feature/b", "feature/a", "b.txt");
    stack.open("feature/a", "main", true);
    let child = stack.open("feature/b", "feature/a", true);

    // A move the host answers by marking the draft ready is refused: this crate never
    // changes a change request's draft state.
    host_misbehaves(world, "patch-readies");
    refused(
        &stack.retarget(child, "main", &[]),
        2,
        "answered it ready for review where it was a draft",
    );
    host_behaves(world, "patch-readies");
    std::fs::remove_file(world.path(format!("gh-state/ready-{child}"))).expect("the ready mark");
    // A move the host answers with some other base is refused as it is answered.
    host_misbehaves(world, "patch-misreports-base");
    refused(
        &stack.retarget(child, "feature/a", &[]),
        2,
        "and answered its base as Some(\"elsewhere\")",
    );
    host_behaves(world, "patch-misreports-base");
    assert!(
        kinds(&change_events(world, child), "change-retargeted").is_empty(),
        "a call that fails records nothing"
    );

    // A draft its parent's deletion closed, reopened by a host that says it did not, says
    // it did and did not, and does but marks it ready: each is refused.
    let parent_head = stack.branch("feature/c", "main", "c.txt");
    stack.branch("feature/d", "feature/c", "d.txt");
    let parent = stack.open("feature/c", "main", true);
    let closed = stack.open("feature/d", "feature/c", true);
    world.person_merges(
        parent,
        PersonMerge::Squash,
        MERGED_AT,
        HeadAfter::Deleted(Dependants::Closed),
    );
    for (flag, says) in [
        (
            "reopen-ignored",
            "and answered its state as Some(\"closed\")",
        ),
        ("reopen-misreported", "and still reports it closed"),
        ("patch-readies", "ready for review where it was a draft"),
    ] {
        host_misbehaves(world, flag);
        refused(&stack.reopen(closed, &parent_head), 2, says);
        host_behaves(world, flag);
        // The restored base stays restored, as the refusal says; take it away again.
        world.git(&stack.origin, &["update-ref", "-d", "refs/heads/feature/c"]);
    }
    assert!(kinds(&change_events(world, closed), "change-reopened").is_empty());

    // A plain reopen — head and base both present — the host answers the same ways is
    // refused the same ways, claiming no restored base and moving no ref.
    let (plain, _) = closed_by_its_heads_deletion_and_restored(&stack);
    let refs = stack.origin_refs();
    for (flag, says) in [
        (
            "reopen-ignored",
            "and answered its state as Some(\"closed\")",
        ),
        ("reopen-misreported", "and still reports it closed"),
        ("patch-readies", "ready for review where it was a draft"),
    ] {
        host_misbehaves(world, flag);
        let output = stack.reopen_with(plain, &["--json"]);
        refused(&output, 2, says);
        assert!(
            !String::from_utf8_lossy(&output.stderr).contains("stays restored"),
            "a plain reopen restored nothing: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        host_behaves(world, flag);
        world.close_change_request(plain);
        assert_eq!(stack.origin_refs(), refs, "no ref moved");
    }
    // …and one the host answers as reopened, then reports merged, is refused naming that.
    host_misbehaves(world, "reopen-merges");
    let output = stack.reopen_with(plain, &["--json"]);
    host_behaves(world, "reopen-merges");
    refused(
        &output,
        2,
        &format!(
            "the host accepted reopening {} and still reports it merged",
            url(plain)
        ),
    );
    assert!(
        !String::from_utf8_lossy(&output.stderr).contains("stays restored"),
        "a plain reopen restored nothing: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(stack.origin_refs(), refs, "no ref moved");
    assert!(kinds(&change_events(world, plain), "change-reopened").is_empty());
}

#[test]
fn an_origin_that_declines_a_restore_or_a_deletion_is_reported_as_declined() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    let parent_head = stack.branch("feature/a", "main", "a.txt");
    stack.branch("feature/b", "feature/a", "b.txt");
    let parent = stack.open("feature/a", "main", true);
    let child = stack.open("feature/b", "feature/a", true);
    world.person_merges(
        parent,
        PersonMerge::Squash,
        MERGED_AT,
        HeadAfter::Deleted(Dependants::Closed),
    );
    // The origin declines every push while a file beside it says so.
    let declining = stack.origin.join("declining");
    let hook = stack.origin.join("hooks/pre-receive");
    std::fs::write(
        &hook,
        format!(
            "#!/bin/sh\nif [ -e '{}' ]; then echo 'declined by policy' >&2; exit 1; fi\n",
            declining.display()
        ),
    )
    .expect("a pre-receive hook");
    std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .expect("an executable hook");

    std::fs::write(&declining, "").expect("the origin declines");
    let before = world.ledger().len();
    refused(
        &stack.reopen(child, &parent_head),
        1,
        "declined restoring \"feature/a\"",
    );
    assert!(
        writes(&since(world, before)).is_empty(),
        "nothing was reopened"
    );
    assert_eq!(world.change_request(child)["CLOSED"], "true");

    std::fs::remove_file(&declining).expect("the origin accepts");
    succeeded(&stack.reopen(child, &parent_head));
    std::fs::write(&declining, "").expect("the origin declines");
    refused(
        &stack.retarget(child, "main", &["--remove-restored-base"]),
        1,
        "the origin declined to delete the restored base \"feature/a\"",
    );
    assert!(
        stack.origin_refs().contains("refs/heads/feature/a "),
        "the restored base stays"
    );
}

#[test]
fn an_origin_that_will_not_list_its_branches_stops_a_retarget_before_it_writes() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    stack.branch("feature/a", "main", "a.txt");
    let draft = stack.open("feature/a", "main", true);
    let away = stack.origin.with_extension("away");
    std::fs::rename(&stack.origin, &away).expect("the origin moves away");
    let before = world.ledger().len();
    let output = stack.retarget(draft, "release", &[]);
    std::fs::rename(&away, &stack.origin).expect("the origin comes back");
    refused(&output, 2, "would not list its branches");
    assert!(writes(&since(world, before)).is_empty());
}

#[test]
fn a_standings_answer_without_its_data_or_its_charge_is_refused() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    // Each answer below is one GitHub's schema would not give, on purpose.
    host_misbehaves(world, "departs-from-github");
    stack.branch("feature/a", "main", "a.txt");
    let draft = stack.open("feature/a", "main", true);
    for (answer, says) in [
        (json!({}), "answered the standings read with no data"),
        (
            json!({"data": {"repository": {}}}),
            "without what it charged for it",
        ),
    ] {
        std::fs::write(
            world.path("gh-state/standings-answer.json"),
            answer.to_string(),
        )
        .expect("the host's answer");
        refused(&stack.standings_output("main", &[url(draft)], &[]), 2, says);
    }
    assert!(standings_events(world).is_empty());
}

/// The public boundary fixture's repository, with a private one registered beside it,
/// and draft 2 (`feature/b`) based on draft 1 (`feature/a`).
fn boundary_stack() -> (Boundary, ReviewHost) {
    let host = Boundary::new(HELD_FOR_REVIEW);
    host.private("hiddenco/quietharbor", &[]);
    let world = &host.world;
    let reviews = world.serve_reviews("sample-owner/openwidget");
    for (name, from) in [("feature/a", "main"), ("feature/b", "feature/a")] {
        world.git(&host.public, &["fetch", "-q", "origin"]);
        world.git(
            &host.public,
            &["checkout", "-q", "-b", name, &format!("origin/{from}")],
        );
        world.commit_file(
            &host.public,
            &format!("{}.txt", name.replace('/', "-")),
            "x\n",
            "feat: x",
        );
        world.git(&host.public, &["push", "-q", "origin", name]);
        world.git(&host.public, &["checkout", "-q", "main"]);
    }
    world.on_the_host(&[
        "pr",
        "create",
        "--repo",
        "sample-owner/openwidget",
        "--head",
        "feature/a",
        "--base",
        "main",
        "--title",
        "feat: a",
        "--body",
        "a",
        "--draft",
    ]);
    world.on_the_host(&[
        "pr",
        "create",
        "--repo",
        "sample-owner/openwidget",
        "--head",
        "feature/b",
        "--base",
        "feature/a",
        "--title",
        "feat: b",
        "--body",
        "b",
        "--draft",
    ]);
    (host, reviews)
}

#[test]
fn a_retarget_whose_body_the_public_boundary_refuses_writes_nothing() {
    let (host, _reviews) = boundary_stack();
    let world = &host.world;
    let body = world.path("body.md");
    std::fs::write(&body, "Ported from quietharbor.").expect("a body file");
    let change = "https://github.com/sample-owner/openwidget/pull/2";

    let before = world.ledger().len();
    let output = world
        .onevcs()
        .args([
            "change",
            "retarget",
            change,
            "--base",
            "main",
            "--body-file",
            &body.to_string_lossy(),
        ])
        .output()
        .expect("the binary runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("public output carries a term of a private repository in its body"),
        "{stderr}"
    );
    crate::boundary::assert_neutral(&stderr);
    assert!(writes(&since(world, before)).is_empty());
    assert_eq!(world.change_request(2)["PR_BASE"], "feature/a");
    assert_eq!(world.change_request_body(2), "b");
}

#[test]
fn a_base_only_retarget_the_public_boundary_refuses_writes_nothing() {
    let (host, _reviews) = boundary_stack();
    let world = &host.world;
    // A branch the origin holds whose name carries the private repository's term.
    world.git(
        &host.public,
        &["push", "-q", "origin", "main:port/quietharbor"],
    );
    let change = "https://github.com/sample-owner/openwidget/pull/2";

    let before = world.ledger().len();
    let output = world
        .onevcs()
        .args(["change", "retarget", change, "--base", "port/quietharbor"])
        .output()
        .expect("the binary runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("public output carries a term of a private repository in its branch name"),
        "{stderr}"
    );
    crate::boundary::assert_neutral(&stderr);
    assert!(
        writes(&since(world, before)).is_empty(),
        "{:#?}",
        since(world, before)
    );
    assert_eq!(world.change_request(2)["PR_BASE"], "feature/a");
    assert_eq!(world.change_request_body(2), "b");
    assert!(
        kinds(
            &stream_events(world, &format!("change-{}", short_digest(change))),
            "change-retargeted"
        )
        .is_empty(),
        "a refused call records nothing"
    );

    // A neutral base passes the same check and is written.
    let moved = world
        .onevcs()
        .args(["change", "retarget", change, "--base", "main", "--json"])
        .output()
        .expect("the binary runs");
    assert_eq!(succeeded(&moved)["outcome"], "retargeted");
    assert_eq!(world.change_request(2)["PR_BASE"], "main");
}

/// What a verb printed for a person, having succeeded.
fn said(output: &Output) -> String {
    assert!(
        output.status.success(),
        "the command failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout.clone()).expect("UTF-8")
}

#[test]
fn each_verb_without_json_tells_a_person_what_it_read_or_moved() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    let parent_head = stack.branch("feature/a", "main", "a.txt");
    let child_head = stack.branch("feature/b", "feature/a", "b.txt");
    let parent = stack.open("feature/a", "main", true);
    let child = stack.open("feature/b", "feature/a", true);
    let standings = |changes: &[usize], extra: &[&str]| {
        let mut command = world.onevcs();
        command.args(["change", "standings", IDENTITY, "--root", "main"]);
        for change in changes {
            command.args(["--change", &url(*change)]);
        }
        said(&command.args(extra).output().expect("the binary runs"))
    };

    let read = standings(&[child], &[]);
    assert!(
        read.contains(&format!(
            "{} — open; base feature/a, head feature/b at {child_head}",
            url(child)
        )),
        "{read}"
    );
    assert!(
        read.contains("cost: 1 graphql point(s), 0 REST request(s)"),
        "{read}"
    );
    let reviewed = standings(&[child], &["--review"]);
    assert!(
        reviewed.contains(&format!("{} — open; base feature/a", url(child))),
        "{reviewed}"
    );
    assert!(reviewed.contains("  review: 0 comment(s)"), "{reviewed}");
    assert!(reviewed.contains("; marker "), "{reviewed}");

    world.person_merges(
        parent,
        PersonMerge::Squash,
        MERGED_AT,
        HeadAfter::Deleted(Dependants::Closed),
    );
    let closed = standings(&[parent, child], &[]);
    assert!(closed.contains(" (a landing)"), "{closed}");
    assert!(closed.contains("closed, its base deleted"), "{closed}");
    let reopened = said(
        &world
            .onevcs()
            .args([
                "change",
                "reopen",
                &url(child),
                "--restore-base-at",
                &parent_head,
            ])
            .output()
            .expect("the binary runs"),
    );
    assert!(
        reopened.contains(&format!(
            "{} reopened over feature/a, restored on the origin",
            url(child)
        )),
        "{reopened}"
    );

    let retarget = || {
        world
            .onevcs()
            .args(["change", "retarget", &url(child), "--base", "main"])
            .output()
            .expect("the binary runs")
    };
    let moved = said(&retarget());
    assert!(
        moved.contains(&format!("{} moved from feature/a onto main", url(child))),
        "{moved}"
    );
    assert!(moved.contains("cost: "), "{moved}");
    let unchanged = said(&retarget());
    assert!(
        unchanged.contains(&format!("{} already targets main", url(child))),
        "{unchanged}"
    );
}

#[test]
fn a_draft_closed_by_its_parents_deletion_is_reopened_and_moved_off_the_restored_base() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    let parent_head = stack.branch("feature/a", "main", "a.txt");
    stack.branch("feature/b", "feature/a", "b.txt");
    let parent = stack.open("feature/a", "main", true);
    let child = stack.open("feature/b", "feature/a", true);
    world.person_merges(
        parent,
        PersonMerge::Squash,
        MERGED_AT,
        HeadAfter::Deleted(Dependants::Closed),
    );
    let read = stack.standings("main", &[child]);
    assert_eq!(
        standing(&read, child)["state"],
        json!({"state": "closed", "base_deleted": true}),
        "{read}"
    );

    let before = world.ledger().len();
    let reopened = succeeded(&stack.reopen(child, &parent_head));
    assert_eq!(reopened["restored_base"], "feature/a");
    assert_eq!(
        writes(&since(world, before)).len(),
        1,
        "one write to the host"
    );
    assert!(stack
        .origin_refs()
        .contains(&format!("refs/heads/feature/a {parent_head}")));
    let held = world.change_request(child);
    assert_eq!(held["CLOSED"], "false");
    assert_eq!(held["DRAFT"], "true");
    let recorded = kinds(&change_events(world, child), "change-reopened");
    assert_eq!(recorded.len(), 1);
    assert_eq!(
        recorded[0]["payload"],
        json!({"change_url": url(child), "restored_base": "feature/a", "at": parent_head})
    );
    assert_eq!(recorded[0]["phase"], "review");
    assert_eq!(recorded[0]["labels"]["identity"], IDENTITY);

    // The root carries the parent now: merge it in, push, and move off the restored base.
    let checkout = &stack.checkout;
    world.git(checkout, &["fetch", "-q", "origin"]);
    world.git(checkout, &["checkout", "-q", "feature/b"]);
    world.git(checkout, &["merge", "-q", "--no-edit", "origin/main"]);
    world.git(checkout, &["push", "-q", "origin", "feature/b"]);
    world.git(checkout, &["checkout", "-q", "main"]);
    let body = stack.body_file("body", "The b change alone.");
    let moved = succeeded(&stack.retarget(
        child,
        "main",
        &[
            "--body-file",
            &body.to_string_lossy(),
            "--remove-restored-base",
        ],
    ));
    assert_eq!(moved["outcome"], "retargeted");
    assert!(
        !stack.origin_refs().contains("refs/heads/feature/a "),
        "{}",
        stack.origin_refs()
    );
    let held = world.change_request(child);
    assert_eq!(
        (held["PR_BASE"].as_str(), held["DRAFT"].as_str()),
        ("main", "true")
    );
    assert_eq!(world.change_request_body(child), "The b change alone.");
    let read = stack.standings("main", &[child]);
    assert_eq!(standing(&read, child)["state"], json!({"state": "open"}));
    let diff = world.git(&stack.origin, &["diff", "--name-only", "main...feature/b"]);
    assert_eq!(diff, "b.txt", "its diff is only its own change");

    // A base the origin still holds is no deleted base to restore.
    stack.branch("feature/keep", "main", "keep.txt");
    stack.branch("feature/e", "feature/keep", "e.txt");
    let kept = stack.open("feature/e", "feature/keep", true);
    world.close_change_request(kept);
    let refs = stack.origin_refs();
    let before = world.ledger().len();
    refused(
        &stack.reopen(kept, &parent_head),
        2,
        "still holds \"feature/keep\", the base of",
    );
    assert!(writes(&since(world, before)).is_empty());
    assert_eq!(stack.origin_refs(), refs);
    assert!(kinds(&change_events(world, kept), "change-reopened").is_empty());
}

/// A draft on `feature/x` into `main` whose head a person deleted — which closes it on
/// the host — and then pushed back at the same commit; answers its number and that tip.
fn closed_by_its_heads_deletion_and_restored(stack: &Stack) -> (usize, String) {
    let world = &stack.world;
    let tip = stack.branch("feature/x", "main", "x.txt");
    let number = stack.open("feature/x", "main", true);
    world.git(&stack.origin, &["update-ref", "-d", "refs/heads/feature/x"]);
    world.close_change_request(number);
    world.git(
        &stack.checkout,
        &[
            "push",
            "-q",
            "origin",
            &format!("{tip}:refs/heads/feature/x"),
        ],
    );
    (number, tip)
}

#[test]
fn a_draft_whose_head_was_restored_reopens_over_its_base_with_neither_branch_written() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    let (draft, tip) = closed_by_its_heads_deletion_and_restored(&stack);
    let refs = stack.origin_refs();
    assert!(
        refs.contains(&format!("refs/heads/feature/x {tip}")),
        "{refs}"
    );

    let before = world.ledger().len();
    let output = stack.reopen_with(draft, &["--json"]);
    let reopened = succeeded(&output);
    assert_eq!(reopened["change"], url(draft));
    assert_eq!(
        reopened.get("restored_base"),
        Some(&Value::Null),
        "a plain reopen restored no base, and says so: {reopened}"
    );
    assert_eq!(
        writes(&since(world, before)).len(),
        1,
        "one write to the host, the reopen"
    );
    assert_eq!(stack.origin_refs(), refs, "neither branch was written");
    let held = world.change_request(draft);
    assert_eq!(
        (held["CLOSED"].as_str(), held["DRAFT"].as_str()),
        ("false", "true"),
        "open again, and still a draft"
    );
    let recorded = kinds(&change_events(world, draft), "change-reopened");
    assert_eq!(recorded.len(), 1);
    assert_eq!(
        recorded[0]["payload"],
        json!({"change_url": url(draft), "restored_base": null, "at": null})
    );

    // The text rendering says no base was restored.
    world.close_change_request(draft);
    let text = stack.reopen_with(draft, &[]);
    assert!(
        text.status.success(),
        "{}",
        String::from_utf8_lossy(&text.stderr)
    );
    assert!(
        String::from_utf8_lossy(&text.stdout)
            .contains(&format!("{} reopened over its existing base", url(draft))),
        "{}",
        String::from_utf8_lossy(&text.stdout)
    );

    // A plain reopen restored nothing, so a later move removes no base.
    refused(
        &stack.retarget(draft, "feature/other", &["--remove-restored-base"]),
        2,
        "\"main\" is not a base `onevcs change reopen` restored",
    );
    assert_eq!(stack.origin_refs(), refs, "no base was removed");
}

#[test]
fn a_reopen_is_refused_before_any_write_where_the_base_or_head_says_it_cannot_be_made() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;

    // The base is present: a commit to restore it at is refused.
    let (present, tip) = closed_by_its_heads_deletion_and_restored(&stack);
    let refs = stack.origin_refs();
    let before = world.ledger().len();
    refused(
        &stack.reopen(present, &tip),
        2,
        "still holds \"main\", the base of",
    );
    assert!(writes(&since(world, before)).is_empty(), "no change moved");
    assert_eq!(stack.origin_refs(), refs, "no ref moved");
    assert_eq!(world.change_request(present)["CLOSED"], "true");

    // The head is absent: refused, naming it and how to restore it, whether or not the
    // base is.
    world.git(&stack.origin, &["update-ref", "-d", "refs/heads/feature/x"]);
    let refs = stack.origin_refs();
    let before = world.ledger().len();
    for extra in [&[][..], &["--restore-base-at", tip.as_str()][..]] {
        refused(
            &stack.reopen_with(present, extra),
            2,
            &format!(
                "holds no \"feature/x\", the head of {}, and a change request whose head is \
                 gone cannot reopen: restore the head first — push its last commit back, \
                 `git push origin <COMMIT>:refs/heads/feature/x`",
                url(present)
            ),
        );
    }
    assert!(writes(&since(world, before)).is_empty(), "no change moved");
    assert_eq!(stack.origin_refs(), refs, "no ref moved");
    assert_eq!(world.change_request(present)["CLOSED"], "true");

    // The head is not a name git would accept: refused naming it, before any write.
    world.git(
        &stack.checkout,
        &[
            "push",
            "-q",
            "origin",
            &format!("{tip}:refs/heads/feature/x"),
        ],
    );
    std::fs::write(
        world.path(format!("gh-state/pull-{present}.json")),
        json!({"headRefName": "feature/x..y"}).to_string(),
    )
    .expect("a malformed head");
    let refs = stack.origin_refs();
    let before = world.ledger().len();
    refused(
        &stack.reopen_with(present, &["--json"]),
        2,
        "the change request's head is \"feature/x..y\" is a name git would not accept",
    );
    std::fs::remove_file(world.path(format!("gh-state/pull-{present}.json")))
        .expect("the malformed head");
    assert!(writes(&since(world, before)).is_empty(), "no change moved");
    assert_eq!(stack.origin_refs(), refs, "no ref moved");

    // The base is absent: reopening without a commit to restore it at is refused.
    let parent_head = stack.branch("feature/a", "main", "a.txt");
    let child_head = stack.branch("feature/b", "feature/a", "b.txt");
    let parent = stack.open("feature/a", "main", true);
    let child = stack.open("feature/b", "feature/a", true);
    world.person_merges(
        parent,
        PersonMerge::Squash,
        MERGED_AT,
        HeadAfter::Deleted(Dependants::Closed),
    );
    let refs = stack.origin_refs();
    let before = world.ledger().len();
    refused(
        &stack.reopen_with(child, &["--json"]),
        2,
        "holds no \"feature/a\", the base of",
    );
    refused(
        &stack.reopen_with(child, &[]),
        2,
        "pass --restore-base-at <COMMIT>",
    );
    assert!(writes(&since(world, before)).is_empty(), "no change moved");
    assert_eq!(stack.origin_refs(), refs, "no ref moved");

    // Head and base both absent: the head is named first, with or without a commit to
    // restore the base at, and the base is not restored.
    world.git(&stack.origin, &["update-ref", "-d", "refs/heads/feature/b"]);
    let gone = stack.origin_refs();
    let before = world.ledger().len();
    for extra in [&[][..], &["--restore-base-at", parent_head.as_str()][..]] {
        refused(
            &stack.reopen_with(child, extra),
            2,
            &format!(
                "holds no \"feature/b\", the head of {}, and a change request whose head is \
                 gone cannot reopen: restore the head first",
                url(child)
            ),
        );
    }
    assert!(writes(&since(world, before)).is_empty(), "no change moved");
    assert_eq!(stack.origin_refs(), gone, "the base was not restored");
    world.git(
        &stack.checkout,
        &[
            "push",
            "-q",
            "origin",
            &format!("{child_head}:refs/heads/feature/b"),
        ],
    );
    assert_eq!(stack.origin_refs(), refs);
    for number in [present, child] {
        assert!(kinds(&change_events(world, number), "change-reopened").is_empty());
    }

    // …and with one, the base is restored and the draft reopens, as before.
    let reopened = succeeded(&stack.reopen(child, &parent_head));
    assert_eq!(reopened["restored_base"], "feature/a");
    assert!(stack
        .origin_refs()
        .contains(&format!("refs/heads/feature/a {parent_head}")));
    assert_eq!(world.change_request(child)["CLOSED"], "false");
}

/// A deferred publication's world: a session on `branch` whose draft is open, a new
/// commit in its worktree, and the draft's number.
fn drafted(stack: &Stack, branch: &str) -> (String, PathBuf, usize) {
    let world = &stack.world;
    let (token, worktree) = stack.session(branch);
    world.commit_file(&worktree, "first.txt", "first\n", "feat: the first part");
    let held = world
        .onevcs()
        .args(["publish", &token, "--draft"])
        .output()
        .expect("the binary runs");
    assert!(
        held.status.success(),
        "{}",
        String::from_utf8_lossy(&held.stderr)
    );
    let number = (1..)
        .take_while(|n| world.path(format!("gh-state/pr-{n}.env")).exists())
        .last()
        .expect("the draft");
    world.commit_file(&worktree, "second.txt", "second\n", "feat: the second part");
    (token, worktree, number)
}

fn origin_tip(stack: &Stack, branch: &str) -> String {
    stack.world.git(
        &stack.origin,
        &["rev-parse", &format!("refs/heads/{branch}")],
    )
}

#[test]
fn a_deferred_publication_pushes_into_the_open_draft_and_asks_the_host_nothing() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    let (token, worktree, number) = drafted(&stack, "feature/deferred");
    let head = world.git(&worktree, &["rev-parse", "HEAD"]);

    let before = world.ledger().len();
    let published = world
        .onevcs()
        .args(["publish", &token, "--defer-checks", "--adopt", &url(number)])
        .output()
        .expect("the binary runs");
    assert!(
        published.status.success(),
        "{}",
        String::from_utf8_lossy(&published.stderr)
    );
    assert!(
        String::from_utf8_lossy(&published.stdout)
            .contains(&format!("pushed into the draft at {}", url(number))),
        "{}",
        String::from_utf8_lossy(&published.stdout)
    );
    assert_eq!(
        since(world, before),
        Vec::<Value>::new(),
        "no host call of any kind"
    );
    assert_eq!(
        origin_tip(&stack, "feature/deferred"),
        head,
        "the push landed"
    );
    assert_eq!(world.change_request(number)["DRAFT"], "true");
    let for_the_branch = (1..)
        .take_while(|n| world.path(format!("gh-state/pr-{n}.env")).exists())
        .filter(|n| world.change_request(*n)["PR_HEAD"] == "feature/deferred")
        .count();
    assert_eq!(for_the_branch, 1, "the only change request for its branch");
    assert!(world.events_of(&token, "change-check").is_empty());
    assert!(world.events_of(&token, "checks-settled").is_empty());
    assert!(!world.events_of(&token, "push").is_empty());
}

#[test]
fn a_deferred_publication_knows_a_draft_by_this_hosts_newest_record_of_its_head_or_refuses() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    // A draft a person opened: nothing on this host records which branch it carries.
    stack.branch("feature/person", "main", "person.txt");
    let personal = stack.open("feature/person", "main", true);
    let (token, worktree) = stack.session("feature/person");
    world.commit_file(&worktree, "more.txt", "more\n", "feat: more of it");
    let before_tip = origin_tip(&stack, "feature/person");

    let before = world.ledger().len();
    let output = world
        .onevcs()
        .args([
            "publish",
            &token,
            "--defer-checks",
            "--adopt",
            &url(personal),
        ])
        .output()
        .expect("the binary runs");
    refused(&output, 2, "this host holds no record of which branch");
    assert_eq!(since(world, before), Vec::<Value>::new());
    assert_eq!(
        origin_tip(&stack, "feature/person"),
        before_tip,
        "nothing pushed"
    );

    // A standings read saw its head: that record admits the publication, with no call.
    stack.standings("main", &[personal]);
    let before = world.ledger().len();
    let output = world
        .onevcs()
        .args([
            "publish",
            &token,
            "--defer-checks",
            "--adopt",
            &url(personal),
        ])
        .output()
        .expect("the binary runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(since(world, before), Vec::<Value>::new());
    assert_eq!(
        origin_tip(&stack, "feature/person"),
        world.git(&worktree, &["rev-parse", "HEAD"])
    );

    // A head record this build did not write is refused by name, never read as absent.
    let record = world.home().join(format!(
        "change-heads/{}.json",
        short_digest(&url(personal))
    ));
    let kept = std::fs::read_to_string(&record).expect("the standings read's record");
    std::fs::write(&record, "not a head record").expect("a damaged record");
    let damaged_tip = origin_tip(&stack, "feature/person");
    world.commit_file(&worktree, "after.txt", "after\n", "feat: after the damage");
    let output = world
        .onevcs()
        .args([
            "publish",
            &token,
            "--defer-checks",
            "--adopt",
            &url(personal),
        ])
        .output()
        .expect("the binary runs");
    refused(&output, 2, "is not one this build writes");
    assert_eq!(
        origin_tip(&stack, "feature/person"),
        damaged_tip,
        "nothing pushed"
    );
    // A record that cannot be read at all is refused too, never read as absent.
    std::fs::remove_file(&record).expect("the damaged record removed");
    std::fs::create_dir(&record).expect("something unreadable in its place");
    let output = world
        .onevcs()
        .args([
            "publish",
            &token,
            "--defer-checks",
            "--adopt",
            &url(personal),
        ])
        .output()
        .expect("the binary runs");
    refused(&output, 2, "could not be read");
    assert_eq!(
        origin_tip(&stack, "feature/person"),
        damaged_tip,
        "nothing pushed"
    );
    std::fs::remove_dir(&record).expect("the unreadable record removed");
    std::fs::write(&record, kept).expect("the record restored");

    // A record naming another branch refuses, with nothing pushed.
    stack.branch("feature/other", "main", "other.txt");
    let other = stack.open("feature/other", "main", true);
    stack.standings("main", &[other]);
    let (token, worktree, _) = drafted(&stack, "feature/mine");
    let before_tip = origin_tip(&stack, "feature/mine");
    let output = world
        .onevcs()
        .args(["publish", &token, "--defer-checks", "--adopt", &url(other)])
        .output()
        .expect("the binary runs");
    refused(
        &output,
        2,
        "carries \"feature/other\" by this host's newest record",
    );
    assert_eq!(origin_tip(&stack, "feature/mine"), before_tip);
    assert_ne!(world.git(&worktree, &["rev-parse", "HEAD"]), before_tip);

    // Without --adopt, nothing is pushed either.
    let output = world
        .onevcs()
        .args(["publish", &token, "--defer-checks"])
        .output()
        .expect("the binary runs");
    refused(&output, 2, "name it with --adopt <URL>");
    assert_eq!(origin_tip(&stack, "feature/mine"), before_tip);

    // --adopt without --defer-checks defers nothing, and a draft reason asks for another
    // draft than the one adopted: each is refused with nothing pushed or asked.
    let other_url = url(other);
    for (extra, says) in [
        (
            vec!["--adopt", other_url.as_str()],
            "this publication does not defer its checks",
        ),
        (
            vec!["--defer-checks", "--adopt", other_url.as_str(), "--draft"],
            "a draft reason asks for a different draft",
        ),
    ] {
        let before = world.ledger().len();
        let output = world
            .onevcs()
            .args(["publish", &token])
            .args(&extra)
            .output()
            .expect("the binary runs");
        refused(&output, 2, says);
        assert_eq!(since(world, before), Vec::<Value>::new(), "{extra:?}");
        assert_eq!(origin_tip(&stack, "feature/mine"), before_tip, "{extra:?}");
    }
}

#[test]
fn a_head_this_host_cannot_record_is_said_and_the_read_still_answers() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    stack.branch("feature/a", "main", "a.txt");
    let draft = stack.open("feature/a", "main", true);
    // Something that is not a directory where the head records go.
    std::fs::create_dir_all(world.home()).expect("the state root");
    std::fs::write(world.home().join("change-heads"), "not a directory").expect("a file");
    let output = stack.standings_output("main", &[url(draft)], &[]);
    let read = succeeded(&output);
    assert_eq!(standing(&read, draft)["head_branch"], "feature/a");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(&format!(
            "the head branch read for {} is not recorded",
            url(draft)
        )),
        "{stderr}"
    );
    assert_eq!(
        kinds(&standings_events(world), "change-standings-read").len(),
        1,
        "the read itself is recorded"
    );
}

#[test]
fn a_review_marker_without_review_is_refused_before_the_host_is_asked() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    stack.branch("feature/a", "main", "a.txt");
    let draft = stack.open("feature/a", "main", true);
    let before = world.ledger().len();
    let output = stack.standings_output("main", &[format!("{}=m1", url(draft))], &[]);
    refused(&output, 2, "names a review marker");
    assert!(since(world, before).is_empty());
    assert!(standings_events(world).is_empty());
}

#[test]
fn a_deferred_publication_is_held_to_the_public_boundary_and_still_asks_the_host_nothing() {
    let host = Boundary::new(HELD_FOR_REVIEW);
    host.private("hiddenco/quietharbor", &[]);
    let world = &host.world;
    let _reviews = world.serve_reviews("sample-owner/openwidget");
    let opened = world
        .onevcs()
        .args([
            "session",
            "open",
            "openwidget",
            "--branch",
            "feature/deferred",
        ])
        .output()
        .expect("the binary runs");
    assert!(
        opened.status.success(),
        "{}",
        String::from_utf8_lossy(&opened.stderr)
    );
    let (token, worktree) = (token_of(&opened.stdout), worktree_of(&opened.stdout));
    world.commit_file(
        &worktree,
        "generic.md",
        "a generic example\n",
        "docs: a generic example",
    );
    // The held draft's publication asks the host, and records the repository public.
    let held = world
        .onevcs()
        .args(["publish", &token, "--draft"])
        .output()
        .expect("the binary runs");
    assert!(
        held.status.success(),
        "{}",
        String::from_utf8_lossy(&held.stderr)
    );
    let change = "https://github.com/sample-owner/openwidget/pull/1";
    world.commit_file(
        &worktree,
        "port.md",
        "Ported from quietharbor.\n",
        "docs: the port",
    );
    let tip = world.git(&host.origin, &["rev-parse", "refs/heads/feature/deferred"]);

    let before = world.ledger().len();
    let output = world
        .onevcs()
        .args(["publish", &token, "--defer-checks", "--adopt", change])
        .output()
        .expect("the binary runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("public output carries a term of a private repository"),
        "{stderr}"
    );
    crate::boundary::assert_neutral(&stderr);
    assert_eq!(
        since(world, before),
        Vec::<Value>::new(),
        "the check read the visibility this host recorded, and asked the host nothing"
    );
    assert_eq!(
        world.git(&host.origin, &["rev-parse", "refs/heads/feature/deferred"]),
        tip,
        "nothing was pushed"
    );
}

#[test]
fn deferring_checks_under_a_policy_that_does_not_hold_the_change_for_review_pushes_nothing() {
    let stack = Stack::new("{publication: change-auto, approvals: none}");
    let world = &stack.world;
    let (token, worktree) = stack.session("feature/auto");
    world.commit_file(&worktree, "auto.txt", "auto\n", "feat: an automated change");
    stack.branch("feature/elsewhere", "main", "elsewhere.txt");
    let number = stack.open("feature/auto-draft", "main", true);
    let refs = stack.origin_refs();
    let output = world
        .onevcs()
        .args(["publish", &token, "--defer-checks", "--adopt", &url(number)])
        .output()
        .expect("the binary runs");
    refused(&output, 2, "publishes change-auto here");
    assert_eq!(stack.origin_refs(), refs, "nothing pushed");
}

#[test]
fn a_change_request_a_person_merged_that_nothing_here_opened_is_a_landing_through_the_real_host() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    std::fs::write(
        world.home().join("releases.yml"),
        format!(
            "version: 1\ndefault:\n  adoption: fast\nrepositories:\n  - match: {{origin: \
             {IDENTITY}}}\n    adoption: published\n    targets:\n      - name: container\n        \
             style: human-step\n        action: \"Push the image.\"\n"
        ),
    )
    .expect("a release-targets file");
    // The branch is pushed and then gone from here, and the change request is opened
    // and merged on the host by a person: nothing of this host's opened or watched it.
    stack.branch("feature/elsewhere", "main", "elsewhere.txt");
    world.git(
        &stack.checkout,
        &["branch", "-q", "-D", "feature/elsewhere"],
    );
    let number = stack.open("feature/elsewhere", "main", false);
    let landed = world.person_merges(number, PersonMerge::Squash, MERGED_AT, HeadAfter::Kept);

    // The library's own entry point, which answers through the real host implementation
    // over the substituted `gh` — asked first, before anything here has read it.
    crate::honesty::inhabit(world);
    let container = onevcs::TargetName::try_from("container".to_owned()).expect("a target name");
    let acknowledged = onevcs::acknowledge_release(&url(number), &container, "1.0.0", false)
        .expect("a landing the host attests can be acknowledged");
    assert_eq!(acknowledged.landing_commit, landed);

    // …and the binary, through the same.
    let report = succeeded(
        &world
            .onevcs()
            .args(["status", &url(number), "--json"])
            .output()
            .expect("the binary runs"),
    );
    assert_eq!(report["branch"]["name"], "feature/elsewhere", "{report}");
    assert_eq!(report["publication"]["landed"]["state"], "yes", "{report}");
    assert_eq!(
        report["publication"]["landed"]["evidence"]["commit"], landed,
        "{report}"
    );
}

/// `onevcs change follow-checks` over `changes`, each `<URL>=<SHA>`.
fn follow_output(stack: &Stack, changes: &[String], json: bool) -> Output {
    let mut command = stack.world.onevcs();
    command.args(["change", "follow-checks", IDENTITY, "--root", "main"]);
    for change in changes {
        command.args(["--change", change]);
    }
    if json {
        command.arg("--json");
    }
    command.output().expect("the binary runs")
}

#[test]
fn following_51_change_requests_sends_two_standings_queries_and_no_rest_request() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    let tip = stack.branch("feature/followed", "main", "followed.txt");
    world.host_requires_on("main", &["ci"]);
    world.host_checks_on(
        &tip,
        &[
            check("ci", "success", true),
            check("lint", "failure", false),
            Check {
                name: "late",
                status: "in_progress",
                conclusion: None,
                required: false,
            },
        ],
    );
    let numbers: Vec<usize> = (0..51)
        .map(|_| stack.open("feature/followed", "main", true))
        .collect();
    let changes: Vec<String> = numbers
        .iter()
        .map(|number| format!("{}={tip}", url(*number)))
        .collect();

    let calls_before = world.host_calls().len();
    let before = world.ledger().len();
    let read = succeeded(&follow_output(&stack, &changes, true));
    let ledger = since(world, before);
    let methods: Vec<&str> = ledger
        .iter()
        .filter_map(|call| call["method"].as_str())
        .collect();
    assert_eq!(methods, ["graphql standings"; 2], "{ledger:#?}");
    assert_eq!(
        read["cost"],
        charged(&ledger),
        "the cost is the responses' own"
    );
    // What GitHub charged the same two queries over the recorded repository's 51
    // (`graphql_replay.rs`): two for the 50, one for the last.
    assert_eq!(
        read["cost"],
        json!({"graphql_points": 3, "rest_requests": 0})
    );
    let calls: Vec<String> = world.host_calls().into_iter().skip(calls_before).collect();
    assert_eq!(
        calls.len(),
        2,
        "two GraphQL requests and nothing else: {calls:#?}"
    );
    assert!(calls.iter().all(|call| call.starts_with("api graphql")));
    assert!(
        calls.iter().all(|call| !call.contains("/logs")),
        "no check log is fetched"
    );

    let followed = read["changes"]
        .as_array()
        .expect("one answer per change request");
    assert_eq!(followed.len(), 51);
    let human = follow_output(&stack, &changes[..1], false);
    assert!(
        String::from_utf8_lossy(&human.stdout).contains(&format!(
            "{} at {tip}: checks still running; 0 record(s) appended",
            url(numbers[0])
        )),
        "{human:?}"
    );
    for (answer, number) in followed.iter().zip(&numbers) {
        assert_eq!(answer["change"], url(*number));
        assert_eq!(answer["head"], tip);
        assert_eq!(answer["superseded"], false);
        assert_eq!(answer["outstanding"], true, "`late` is still running");
        assert_eq!(answer["recorded"], 0, "no session here opened it");
        let checks: Vec<(&str, bool, &str)> = answer["checks"]
            .as_array()
            .expect("its checks")
            .iter()
            .map(|check| {
                (
                    check["name"].as_str().expect("a name"),
                    check["required"].as_bool().expect("required"),
                    check["url"].as_str().expect("an address"),
                )
            })
            .collect();
        let address = "https://github.com/acme-corp/stacked/actions/runs/1/job";
        assert_eq!(
            checks,
            [
                ("ci", true, format!("{address}/1").as_str()),
                ("lint", false, format!("{address}/2").as_str()),
                ("late", false, format!("{address}/3").as_str())
            ],
            "required as the base declares it"
        );
    }
}

#[test]
fn a_followed_head_the_change_request_moved_off_is_superseded_and_the_human_form_says_so() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    let tip = stack.branch("feature/followed", "main", "followed.txt");
    world.host_requires_on("main", &["ci"]);
    world.host_checks_on(
        &tip,
        &[
            check("ci", "success", true),
            check("lint", "failure", false),
        ],
    );
    let current = stack.open("feature/followed", "main", true);
    let moved = stack.open("feature/followed", "main", true);
    let earlier = world.git(&stack.checkout, &["rev-parse", "main"]);

    let read = succeeded(&follow_output(
        &stack,
        &[
            format!("{}={tip}", url(current)),
            format!("{}={earlier}", url(moved)),
        ],
        true,
    ));
    assert_eq!(read["changes"][0]["superseded"], false);
    assert_eq!(read["changes"][0]["outstanding"], false);
    assert_eq!(read["changes"][1]["superseded"], true);
    assert_eq!(read["changes"][1]["checks"], json!([]));
    assert_eq!(read["changes"][1]["head"], earlier);

    let human = follow_output(
        &stack,
        &[
            format!("{}={tip}", url(current)),
            format!("{}={earlier}", url(moved)),
        ],
        false,
    );
    assert!(human.status.success(), "{human:?}");
    let stdout = String::from_utf8_lossy(&human.stdout);
    assert!(
        stdout.contains(&format!(
            "{} at {tip}: every check settled; 0 record(s) appended",
            url(current)
        )),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!(
            "{} at {earlier}: superseded: its head has moved on; 0 record(s) appended",
            url(moved)
        )),
        "{stdout}"
    );
    assert!(stdout.contains("  ci (required): passed"), "{stdout}");
    assert!(stdout.contains("  lint (not required): failed"), "{stdout}");
    assert!(
        stdout.contains("cost: 1 graphql point(s), 0 REST request(s)"),
        "{stdout}"
    );

    // A head that is not a commit id, and a change request named with no head, are
    // refused before the host is asked anything.
    let before = world.ledger().len();
    refused(
        &follow_output(&stack, &[format!("{}=main", url(current))], true),
        2,
        "is not a commit id",
    );
    refused(
        &follow_output(&stack, &[url(current)], true),
        2,
        "names no head commit",
    );
    assert_eq!(
        world.ledger().len(),
        before,
        "nothing was asked of the host"
    );
}

/// Write this host's release-targets file, giving the stacked repository's rule
/// `extra` — a `release_change` key, or nothing.
fn release_rule(world: &World, extra: &str) {
    std::fs::write(
        world.home().join("releases.yml"),
        format!(
            "version: 1\ndefault:\n  adoption: fast\nrepositories:\n  - match: {{host: \
             github.com, owner: acme-corp, name: stacked}}\n    adoption: published\n{extra}"
        ),
    )
    .expect("a release-targets file");
}

fn holdup_output(world: &World, json: bool) -> Output {
    let mut command = world.onevcs();
    command.args(["release", "holdup", IDENTITY]);
    if json {
        command.arg("--json");
    }
    command.output().expect("the binary runs")
}

/// One context of a check rollup as GitHub answers it, for a change request's own answer.
fn context(name: &str, conclusion: &str, address: Option<&str>) -> Value {
    json!({
        "__typename": "CheckRun",
        "name": name,
        "status": "COMPLETED",
        "conclusion": conclusion,
        "startedAt": "2026-09-30T12:00:00Z",
        "completedAt": "2026-09-30T12:00:30Z",
        // GitHub answers `null` for a check run that reports no address.
        "detailsUrl": address,
        "isRequired": false,
    })
}

#[test]
fn a_release_holdup_names_the_open_release_change_requests_into_the_base_with_every_check() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    world.git(&stack.checkout, &["push", "-q", "origin", "main:release"]);
    // The glob takes `plz` with its `*` and one digit with its `?`, so a name matches
    // only once the matcher backtracks past the first `-`.
    let older = stack.branch("release-plz-2026-10-01", "main", "older.txt");
    let newer = stack.branch("release-plz-2026-10-02", "main", "newer.txt");
    stack.branch("release-plz-2026-10-03", "main", "closed.txt");
    stack.branch("release-plz-2026-10-04", "release", "elsewhere.txt");
    stack.branch("release-plz-2026-10-10", "main", "two-digits.txt");
    stack.branch("feature/not-a-release", "main", "feature.txt");
    world.host_requires_on("main", &["ci"]);
    world.host_checks_on(
        &newer,
        &[
            check("ci", "success", true),
            check("lint", "success", false),
        ],
    );
    let first = stack.open("release-plz-2026-10-01", "main", false);
    // Into another base, closed, a second digit, and no release at all: none is held.
    stack.open("release-plz-2026-10-04", "release", false);
    let gone = stack.open("release-plz-2026-10-03", "main", false);
    world.close_change_request(gone);
    let second = stack.open("release-plz-2026-10-02", "main", true);
    stack.open("release-plz-2026-10-10", "main", false);
    stack.open("feature/not-a-release", "main", false);
    // The older one's rollup as GitHub answers it: a required check that failed, one
    // nothing requires that failed and reports no address, and one that was cancelled.
    let address = "https://github.com/acme-corp/stacked/actions/runs/7";
    std::fs::write(
        world.path(format!("gh-state/pull-{first}.json")),
        last_commit(
            json!({"contexts": {"pageInfo": {"hasNextPage": false}, "nodes": [
                context("ci", "FAILURE", Some(address)),
                context("lint", "FAILURE", None),
                context("stale", "CANCELLED", Some(address)),
            ]}}),
        )
        .to_string(),
    )
    .expect("the older change request's rollup");
    release_rule(
        world,
        "    release_change:\n      head: \"release-*-2026-10-0?\"\n",
    );

    let before = world.ledger().len();
    let calls_before = world.host_calls().len();
    let holdup = succeeded(&holdup_output(world, true));
    let ledger = since(world, before);
    let methods: Vec<&str> = ledger
        .iter()
        .filter_map(|call| call["method"].as_str())
        .collect();
    assert_eq!(
        methods,
        ["graphql open-changes", "graphql standings"],
        "{ledger:#?}"
    );
    assert_eq!(world.host_calls().len() - calls_before, 2);
    assert_eq!(holdup["cost"], charged(&ledger));
    assert_eq!(holdup["identity"], IDENTITY);
    assert_eq!(holdup["declared"], true);
    let changes = holdup["changes"].as_array().expect("the release changes");
    let named: Vec<&Value> = changes.iter().map(|change| &change["url"]).collect();
    assert_eq!(
        named,
        [&json!(url(first)), &json!(url(second))],
        "the two open matching change requests into the base, oldest first: {holdup:#}"
    );
    let older_change = &changes[0];
    assert_eq!(older_change["head_branch"], "release-plz-2026-10-01");
    assert_eq!(older_change["head"], older);
    assert_eq!(older_change["draft"], false);
    assert_eq!(
        older_change["verdict"],
        json!({"verdict": "failed", "failed": ["ci"]})
    );
    let checks: Vec<(&str, bool, &str, Option<&str>)> = older_change["checks"]
        .as_array()
        .expect("its checks")
        .iter()
        .map(|check| {
            (
                check["name"].as_str().expect("a name"),
                check["required"].as_bool().expect("required"),
                check["conclusion"].as_str().expect("a conclusion"),
                check["url"].as_str(),
            )
        })
        .collect();
    assert_eq!(
        checks,
        [
            ("ci", true, "failure", Some(address)),
            ("lint", false, "failure", None),
            ("stale", false, "cancelled", Some(address)),
        ],
        "required as the base declares it, whatever the rollup marked"
    );
    assert_eq!(changes[1]["draft"], true);
    assert_eq!(changes[1]["head"], newer);
    assert_eq!(changes[1]["verdict"], json!({"verdict": "passed"}));

    let human = holdup_output(world, false);
    assert!(human.status.success(), "{human:?}");
    let stdout = String::from_utf8_lossy(&human.stdout);
    for line in [
        format!("{} (release-plz-2026-10-01, at {older})", url(first)),
        format!("  ci (required — blocks the merge) failed: {address}"),
        "  lint (not required — does not block) failed: no address reported".to_owned(),
        format!("  stale (not required — does not block) no-verdict: {address}"),
        format!(
            "{} (release-plz-2026-10-02, draft, at {newer})",
            url(second)
        ),
        "  no check failed".to_owned(),
    ] {
        assert!(stdout.contains(&line), "{line:?} in:\n{stdout}");
    }
    for absent in [
        "release-plz-2026-10-03",
        "release-plz-2026-10-04",
        "release-plz-2026-10-10",
        "feature/not-a-release",
    ] {
        assert!(!stdout.contains(absent), "{absent} in:\n{stdout}");
    }
    assert_eq!(
        world.ledger().len(),
        before + 4,
        "the human form makes the same two reads"
    );
}

#[test]
fn a_release_holdup_with_no_match_reads_once_and_one_with_no_release_change_asks_nothing() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    stack.branch("feature/not-a-release", "main", "feature.txt");
    let feature = stack.open("feature/not-a-release", "main", false);

    release_rule(
        world,
        "    release_change:\n      head: \"release-plz-*\"\n",
    );
    let before = world.ledger().len();
    let holdup = succeeded(&holdup_output(world, true));
    let ledger = since(world, before);
    assert_eq!(ledger.len(), 1, "the listing alone: {ledger:#?}");
    assert_eq!(holdup["declared"], true);
    assert_eq!(holdup["changes"], json!([]));
    let human = holdup_output(world, false);
    assert!(String::from_utf8_lossy(&human.stdout)
        .contains("no open change request of its release tool is holding a release"));

    // A glob with no wildcard is the one name exactly.
    release_rule(
        world,
        "    release_change:\n      head: \"feature/not-a-release\"\n",
    );
    let exact = succeeded(&holdup_output(world, true));
    assert_eq!(exact["changes"][0]["url"], url(feature));
    release_rule(
        world,
        "    release_change:\n      head: \"feature/not-a\"\n",
    );
    assert_eq!(succeeded(&holdup_output(world, true))["changes"], json!([]));

    // A rule with no `release_change` declares nothing, and `gh` is never started.
    release_rule(world, "");
    let calls_before = world.host_calls().len();
    let holdup = succeeded(&holdup_output(world, true));
    assert_eq!(
        holdup,
        json!({
            "identity": IDENTITY,
            "declared": false,
            "changes": [],
            "cost": {"graphql_points": 0, "rest_requests": 0},
        })
    );
    let human = holdup_output(world, false);
    assert!(
        String::from_utf8_lossy(&human.stdout).contains("no release_change is declared"),
        "{human:?}"
    );
    assert_eq!(
        world.host_calls().len(),
        calls_before,
        "gh was never invoked"
    );

    // A glob that could match no branch name is refused, naming the file and the problem.
    for unusable in ["\"\"", "\"release *\""] {
        release_rule(
            world,
            &format!("    release_change:\n      head: {unusable}\n"),
        );
        refused(&holdup_output(world, true), 2, "matches no branch name");
    }
}

#[test]
fn a_release_holdup_that_cannot_read_the_whole_answer_refuses_rather_than_answer_part() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    stack.branch("release-plz-many", "main", "many.txt");
    for _ in 0..51 {
        stack.open("release-plz-many", "main", false);
    }
    release_rule(
        world,
        "    release_change:\n      head: \"release-plz-*\"\n",
    );

    // More matches than one read answers: refused after the listing, before any rollup.
    let before = world.ledger().len();
    refused(
        &holdup_output(world, true),
        2,
        "more than the 50 one read answers",
    );
    let methods: Vec<Value> = since(world, before)
        .iter()
        .map(|call| call["method"].clone())
        .collect();
    assert_eq!(methods, [json!("graphql open-changes")]);

    // A listing with a further page is not the whole of what is open.
    std::fs::write(world.path("gh-state/open-listing-has-more"), "")
        .expect("a host with more than one page of open change requests");
    refused(
        &holdup_output(world, true),
        2,
        "more open change requests than one page of the listing",
    );
}

/// Each check a follow read answered for its one change request: its name, whether it is
/// required, and its conclusion.
fn followed_checks(read: &Value) -> Vec<(String, bool, Value)> {
    read["changes"][0]["checks"]
        .as_array()
        .expect("its checks")
        .iter()
        .map(|check| {
            (
                check["name"].as_str().expect("a name").to_owned(),
                check["required"].as_bool().expect("required"),
                check["conclusion"].clone(),
            )
        })
        .collect()
}

#[test]
fn a_change_request_whose_head_branch_was_deleted_reports_its_last_commits_checks() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    let tip = stack.branch("feature/deleted", "main", "deleted.txt");
    world.host_requires_on("main", &["ci"]);
    world.host_checks_on(
        &tip,
        &[
            check("ci", "success", true),
            check("lint", "failure", false),
        ],
    );
    let number = stack.open("feature/deleted", "main", true);
    world.git(
        &stack.checkout,
        &["push", "-q", "origin", "--delete", "feature/deleted"],
    );

    let change = [format!("{}={tip}", url(number))];
    let read = succeeded(&follow_output(&stack, &change, true));
    assert_eq!(read["changes"][0]["head"], tip.as_str());
    assert_eq!(
        followed_checks(&read),
        [
            ("ci".to_owned(), true, json!("success")),
            ("lint".to_owned(), false, json!("failure")),
        ],
        "the pull request's own last commit is read, whatever became of its branch"
    );
    // With no checks read, the required one would be waited on.
    let read = stack.standings("main", &[number]);
    assert_eq!(
        standing(&read, number)["checks"],
        json!({"verdict": "passed"})
    );
}

#[test]
fn a_change_request_with_no_last_commit_reads_as_no_checks_rather_than_refused() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    let tip = stack.branch("feature/empty", "main", "empty.txt");
    world.host_requires_on("main", &["ci"]);
    world.host_checks_on(&tip, &[check("ci", "success", true)]);
    let number = stack.open("feature/empty", "main", true);
    std::fs::write(
        world.path(format!("gh-state/pull-{number}.json")),
        json!({"commits": {"nodes": []}}).to_string(),
    )
    .expect("the host's answer for the change request");

    let change = [format!("{}={tip}", url(number))];
    let read = succeeded(&follow_output(&stack, &change, true));
    assert_eq!(followed_checks(&read), []);
    let read = stack.standings("main", &[number]);
    assert_eq!(
        standing(&read, number)["checks"],
        json!({"verdict": "pending", "waiting": ["ci"]}),
        "a required check with no run on a change with no commit is still waited on"
    );
}

#[test]
fn a_follow_read_whose_declarations_cannot_be_read_takes_requiredness_from_the_hosts_marking() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    let tip = stack.branch("feature/followed", "main", "followed.txt");
    world.host_requires_on("main", &["ci"]);
    let number = stack.open("feature/followed", "main", true);
    // The rollup marks the opposite of what the base declares, so which of the two
    // decided is visible in the answer.
    let marked = |name: &str, required: bool| {
        json!({
            "__typename": "CheckRun",
            "name": name,
            "status": "COMPLETED",
            "conclusion": "FAILURE",
            "startedAt": "2026-09-30T12:00:00Z",
            "completedAt": "2026-09-30T12:00:30Z",
            "detailsUrl": "https://github.com/acme-corp/stacked/actions/runs/1",
            "isRequired": required,
        })
    };
    std::fs::write(
        world.path(format!("gh-state/pull-{number}.json")),
        last_commit(
            json!({"contexts": {"pageInfo": {"hasNextPage": false}, "nodes": [
                marked("ci", false),
                marked("lint", true),
            ]}}),
        )
        .to_string(),
    )
    .expect("the change request's rollup");
    let change = [format!("{}={tip}", url(number))];
    let required = |read: &Value| -> Vec<(String, bool)> {
        read["changes"][0]["checks"]
            .as_array()
            .expect("its checks")
            .iter()
            .map(|check| {
                (
                    check["name"].as_str().expect("a name").to_owned(),
                    check["required"].as_bool().expect("required"),
                )
            })
            .collect()
    };

    let declared = succeeded(&follow_output(&stack, &change, true));
    assert_eq!(
        required(&declared),
        [("ci".to_owned(), true), ("lint".to_owned(), false)],
        "the base's declaration decides where it can be read"
    );

    // Rulesets past one page: what a merge into the base requires cannot be read whole.
    std::fs::write(
        world.path("gh-state/declarations.json"),
        json!({"rulesets": {"pageInfo": {"hasNextPage": true}, "nodes": []}}).to_string(),
    )
    .expect("a declaration read past one page");
    let unreadable = succeeded(&follow_output(&stack, &change, true));
    assert_eq!(
        required(&unreadable),
        [("ci".to_owned(), false), ("lint".to_owned(), true)],
        "the host's own marking decides where the declaration cannot be read"
    );
}

#[test]
fn a_release_change_request_that_moved_between_the_two_reads_is_not_reported_as_holding_it() {
    // The listing names four open matching change requests; by the time their rollups
    // are read, one has closed, one has been moved onto another base and one onto another
    // branch. Only the fourth, which stayed as it was, holds the release.
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    let numbers: Vec<usize> = ["a", "b", "c", "d"]
        .iter()
        .map(|suffix| {
            let branch = format!("release-plz-{suffix}");
            stack.branch(&branch, "main", &format!("{suffix}.txt"));
            stack.open(&branch, "main", false)
        })
        .collect();
    for (number, moved) in numbers.iter().zip([
        json!({"state": "CLOSED"}),
        json!({"baseRefName": "release"}),
        json!({"headRefName": "feature/renamed"}),
    ]) {
        std::fs::write(
            world.path(format!("gh-state/pull-{number}.json")),
            moved.to_string(),
        )
        .expect("what the second read answers");
    }
    release_rule(
        world,
        "    release_change:\n      head: \"release-plz-*\"\n",
    );

    let holdup = succeeded(&holdup_output(world, true));

    let named: Vec<&Value> = holdup["changes"]
        .as_array()
        .expect("the release changes")
        .iter()
        .map(|change| &change["url"])
        .collect();
    assert_eq!(named, [&json!(url(numbers[3]))], "{holdup:#}");
}

#[test]
fn a_follow_read_refuses_a_change_request_the_host_answers_without_a_usable_url_or_head() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    // Each answer below is one GitHub's schema would not give, on purpose.
    host_misbehaves(world, "departs-from-github");
    let tip = stack.branch("feature/followed", "main", "followed.txt");
    world.host_checks_on(&tip, &[check("ci", "success", true)]);
    let number = stack.open("feature/followed", "main", true);
    let change = [format!("{}={tip}", url(number))];
    for (answer, says) in [
        (json!({"url": null}), "without its url"),
        (json!({"url": "not a url"}), "which is not one"),
        (
            json!({"headRefOid": null}),
            "without the commit its head is at",
        ),
        (json!({"headRefOid": "zz"}), "which is not a commit id"),
        // The rollup, answered without what says it is every check on the head.
        (json!({"commits": null}), "check rollup without its commits"),
        (json!({"commits": {}}), "check rollup without its commits"),
        (
            json!({"commits": {"nodes": [{}]}}),
            "check rollup without its commit",
        ),
        (
            json!({"commits": {"nodes": [{"commit": {}}]}}),
            "check rollup without its statusCheckRollup",
        ),
        (
            last_commit(json!({"contexts": {"pageInfo": {"hasNextPage": false}}})),
            "check rollup without its contexts",
        ),
        (
            last_commit(json!({"contexts": {
                "pageInfo": {"hasNextPage": false},
                "nodes": {},
            }})),
            "check rollup without its contexts",
        ),
        (
            last_commit(json!({"contexts": {"nodes": []}})),
            "without saying whether it holds every check",
        ),
    ] {
        std::fs::write(
            world.path(format!("gh-state/pull-{number}.json")),
            answer.to_string(),
        )
        .expect("the host's answer for the change request");
        refused(&follow_output(&stack, &change, true), 2, says);
    }
}

#[test]
fn a_release_holdup_refuses_an_answer_it_cannot_read_rather_than_report_part_of_it() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    // Each answer below is one GitHub's schema would not give, on purpose.
    host_misbehaves(world, "departs-from-github");
    stack.branch("release-plz-a", "main", "a.txt");
    let number = stack.open("release-plz-a", "main", false);
    release_rule(
        world,
        "    release_change:\n      head: \"release-plz-*\"\n",
    );
    let node = json!({
        "number": number,
        "state": "OPEN",
        "baseRefName": "main",
        "headRefName": "release-plz-a",
    });
    let listing =
        |repository: Value| json!({"data": {"rateLimit": {"cost": 1}, "repository": repository}});
    let whole = |nodes: Value| {
        listing(json!({
            "defaultBranchRef": {"name": "main"},
            "pullRequests": {"pageInfo": {"hasNextPage": false}, "nodes": nodes},
        }))
    };
    let without = |field: &str| {
        let mut stripped = node.clone();
        stripped.as_object_mut().expect("a node").remove(field);
        whole(json!([stripped]))
    };
    // The listing, malformed each way it can be.
    for (answer, says) in [
        (json!({"errors": []}), "with no data"),
        (
            json!({"data": {"repository": {}}}),
            "without what it charged for it",
        ),
        (
            json!({"data": {"rateLimit": {"cost": 1}}}),
            "without its repository",
        ),
        (
            listing(json!({"pullRequests": {"pageInfo": {"hasNextPage": false}, "nodes": []}})),
            "which branch is",
        ),
        (
            listing(json!({"defaultBranchRef": {"name": "main"}})),
            "listing of acme-corp/stacked's open change requests without them",
        ),
        (
            listing(json!({
                "defaultBranchRef": {"name": "main"},
                "pullRequests": {"nodes": []},
            })),
            "more open change requests than one page",
        ),
        (
            listing(json!({
                "defaultBranchRef": {"name": "main"},
                "pullRequests": {"pageInfo": {"hasNextPage": false}},
            })),
            "without its nodes",
        ),
        (without("number"), "without its number"),
        (without("state"), "without its state"),
        (without("baseRefName"), "without its baseRefName"),
        (without("headRefName"), "without its headRefName"),
    ] {
        std::fs::write(
            world.path("gh-state/open-listing-answer.json"),
            answer.to_string(),
        )
        .expect("the listing's answer");
        refused(&holdup_output(world, true), 2, says);
    }
    std::fs::remove_file(world.path("gh-state/open-listing-answer.json"))
        .expect("the listing answers as the host holds it again");

    // The rollup read, malformed each way the holdup reads it.
    for (answer, says) in [
        (json!({"state": null}), "without its state"),
        (json!({"baseRefName": null}), "without its baseRefName"),
        (json!({"headRefName": null}), "without its headRefName"),
        (
            json!({"isDraft": "no"}),
            "without saying whether it is a draft",
        ),
        (json!({"headRefOid": "zz"}), "which is not a commit id"),
        (json!({"url": "not a url"}), "which is not one"),
        (
            last_commit(json!({"contexts": {"pageInfo": {"hasNextPage": false}}})),
            "check rollup without its contexts",
        ),
    ] {
        std::fs::write(
            world.path(format!("gh-state/pull-{number}.json")),
            answer.to_string(),
        )
        .expect("the rollup read's answer for the change request");
        refused(&holdup_output(world, true), 2, says);
    }
}

/// `count` passing checks nothing requires, named `check-000` onwards.
fn many_checks(count: usize) -> Vec<Check> {
    (0..count)
        .map(|at| {
            check(
                Box::leak(format!("check-{at:03}").into_boxed_str()),
                "success",
                false,
            )
        })
        .collect()
}

#[test]
fn a_head_carrying_more_checks_than_one_read_returns_is_refused_rather_than_read_as_fewer() {
    // GitHub answers a rollup 100 contexts at a time. A follow read and a holdup read
    // each promise every check on the head, so a head with more is refused by both —
    // the check past the page is the one nobody would be told is running or failed —
    // while a head with exactly a page of them reads whole.
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    release_rule(
        world,
        "    release_change:\n      head: \"release-plz-*\"\n",
    );
    let tip = stack.branch("release-plz-a", "main", "a.txt");
    let number = stack.open("release-plz-a", "main", false);
    let change = [format!("{}={tip}", url(number))];

    world.host_checks_on(&tip, &many_checks(100));
    let followed = follow_output(&stack, &change, true);
    assert!(followed.status.success(), "{followed:?}");
    let read: Value = serde_json::from_slice(&followed.stdout).expect("the follow read's JSON");
    assert_eq!(
        read["changes"][0]["checks"].as_array().map(Vec::len),
        Some(100),
        "{read:#}"
    );
    let held = holdup_output(world, true);
    assert!(held.status.success(), "{held:?}");
    let holdup: Value = serde_json::from_slice(&held.stdout).expect("the holdup's JSON");
    assert_eq!(
        holdup["changes"][0]["checks"].as_array().map(Vec::len),
        Some(100),
        "{holdup:#}"
    );

    let mut over = many_checks(100);
    over.push(check("late-failure", "failure", false));
    world.host_checks_on(&tip, &over);
    let says = &format!("pull request {number}'s head carries more checks than the 100");
    refused(&follow_output(&stack, &change, true), 2, says);
    refused(&holdup_output(world, true), 2, says);
}

/// `onevcs change close <URL> --reason <TEXT> --json`.
fn close(world: &World, number: usize, reason: &str) -> Output {
    world
        .onevcs()
        .args([
            "change",
            "close",
            &url(number),
            "--reason",
            reason,
            "--json",
        ])
        .output()
        .expect("the binary runs")
}

/// Whether `repo` holds a local branch `name`.
fn holds_branch(world: &World, repo: &Path, name: &str) -> bool {
    world
        .git_raw(
            repo,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/{name}"),
            ],
        )
        .status
        .success()
}

/// The `branch-retired` records this host wrote for `branch`, from every stream.
fn retirements_of(world: &World, branch: &str) -> Vec<Value> {
    let Ok(entries) = std::fs::read_dir(world.home().join("streams")) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.strip_suffix(".ndjson").map(str::to_owned)
        })
        .flat_map(|token| world.events(&token))
        .filter(|event| event["kind"] == "branch-retired" && event["payload"]["branch"] == branch)
        .collect()
}

#[test]
fn a_withdrawn_draft_is_closed_saying_why_and_its_branch_deleted_everywhere_this_host_holds_it() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    const BRANCH: &str = "feature/withdrawn";
    stack.branch(BRANCH, "main", "withdrawn.txt");
    let number = stack.open(BRANCH, "main", true);
    stack
        .reviews
        .pull(u64::try_from(number).expect("a small number"));
    // A second registered checkout of the identity, holding its own copy.
    let second = world.clone_of(&stack.origin, "second");
    register(world, &second, SLUG);
    world.git(&second, &["branch", BRANCH, &format!("origin/{BRANCH}")]);
    // And an idle pool slot holding a copy the hand-back could not give the checkout,
    // because the checkout's own copy moved on meanwhile.
    crate::pool::configure_workspaces(world, crate::pool::sized(1, "0"));
    let (token, slot_tree) = stack.session(BRANCH);
    world.commit_file(&slot_tree, "slot.txt", "slot\n", "feat: work in the slot");
    world.git(&stack.checkout, &["checkout", "-q", BRANCH]);
    world.commit_file(&stack.checkout, "checkout.txt", "here\n", "feat: work here");
    world.git(&stack.checkout, &["checkout", "-q", "main"]);
    let closed_session = world
        .onevcs()
        .args(["session", "close", &token])
        .assert()
        .success();
    let _ = closed_session;
    let slot_clone = slot_tree.parent().expect("the slot").join("clone");
    assert!(
        holds_branch(world, &slot_clone, BRANCH),
        "the slot retains it"
    );
    assert!(holds_branch(world, &stack.checkout, BRANCH));
    assert!(holds_branch(world, &second, BRANCH));
    assert!(stack
        .origin_refs()
        .contains(&format!("refs/heads/{BRANCH} ")));

    let before = world.ledger().len();
    let reason = "The plan withdrew this node; its work is not wanted.";
    let answered = succeeded(&close(world, number, reason));
    assert_eq!(answered["change"], url(number));
    assert_eq!(answered["outcome"], "closed");
    assert_eq!(answered["branch"], BRANCH);
    assert_eq!(answered["branch_removal"], "deleted");
    assert_eq!(world.change_request(number)["CLOSED"], "true");
    assert_eq!(
        stack
            .reviews
            .conversation_bodies(u64::try_from(number).expect("a small number")),
        vec![reason.to_owned()],
        "one comment carrying the reason"
    );
    let calls = since(world, before);
    let written: Vec<&str> = writes(&calls)
        .iter()
        .map(|entry| entry["method"].as_str().expect("a method"))
        .collect();
    assert_eq!(
        written,
        vec![
            format!("api POST repos/{SLUG}/issues/{number}/comments"),
            format!("api PATCH repos/{SLUG}/pulls/{number}"),
        ],
        "one comment, then one state PATCH"
    );
    assert!(!stack
        .origin_refs()
        .contains(&format!("refs/heads/{BRANCH} ")));
    assert!(!holds_branch(world, &stack.checkout, BRANCH));
    assert!(!holds_branch(world, &second, BRANCH));
    assert!(!holds_branch(world, &slot_clone, BRANCH));
    let pool = succeeded(
        &world
            .onevcs()
            .args(["pool", "status", "stacked", "--json"])
            .output()
            .expect("the binary runs"),
    );
    assert_eq!(pool["slots"][0]["state"]["state"], "idle", "{pool}");
    let recorded = kinds(&change_events(world, number), "change-closed");
    assert_eq!(recorded.len(), 1);
    assert_eq!(
        recorded[0]["payload"],
        json!({"change_url": url(number), "branch": BRANCH, "reason": reason})
    );
    let retired = retirements_of(world, BRANCH);
    assert_eq!(retired.len(), 1, "the discard's own record: {retired:?}");
    assert_eq!(retired[0]["payload"]["mode"], "discard", "{retired:?}");

    // Again: already closed, already gone, and nothing written — read as JSON and as
    // the line a person reads.
    let events = change_events(world, number).len();
    let again_from = world.ledger().len();
    let again = succeeded(&close(world, number, reason));
    assert_eq!(again["outcome"], "already-closed");
    assert_eq!(again["branch_removal"], "already-gone");
    let said = world
        .onevcs()
        .args(["change", "close", &url(number), "--reason", reason])
        .output()
        .expect("the binary runs");
    assert!(said.status.success());
    let said = String::from_utf8_lossy(&said.stdout);
    assert!(
        said.contains(&format!(
            "{} was already closed; its branch {BRANCH} was already gone",
            url(number)
        )),
        "{said}"
    );
    assert!(said.contains("cost: "), "{said}");
    assert!(writes(&since(world, again_from)).is_empty(), "no write");
    assert_eq!(change_events(world, number).len(), events, "no event");
    assert_eq!(
        stack
            .reviews
            .conversation_bodies(u64::try_from(number).expect("a small number"))
            .len(),
        1
    );
}

#[test]
fn a_close_of_a_change_request_already_closed_finishes_by_deleting_the_branch_this_host_holds() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    const BRANCH: &str = "feature/half-closed";
    stack.branch(BRANCH, "main", "half.txt");
    let number = stack.open(BRANCH, "main", true);
    stack
        .reviews
        .pull(u64::try_from(number).expect("a small number"));
    // Closed on the host, as an interrupted close or a person leaves it.
    world.close_change_request(number);
    let before = world.ledger().len();
    let answered = succeeded(&close(world, number, "withdrawn"));
    assert_eq!(answered["outcome"], "already-closed");
    assert_eq!(answered["branch_removal"], "deleted");
    assert!(writes(&since(world, before)).is_empty(), "nothing posted");
    assert!(stack
        .reviews
        .conversation_bodies(u64::try_from(number).expect("a small number"))
        .is_empty());
    assert!(!stack
        .origin_refs()
        .contains(&format!("refs/heads/{BRANCH} ")));
    assert!(!holds_branch(world, &stack.checkout, BRANCH));
    assert!(kinds(&change_events(world, number), "change-closed").is_empty());
}

#[test]
fn a_close_of_a_merged_change_request_with_a_blank_reason_or_over_a_held_branch_writes_nothing() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    let nothing_written = |number: usize, branch: &str, from: usize| {
        assert!(
            writes(&since(world, from)).is_empty(),
            "no write to the host"
        );
        assert!(stack
            .origin_refs()
            .contains(&format!("refs/heads/{branch} ")));
        assert!(holds_branch(world, &stack.checkout, branch));
        assert!(kinds(&change_events(world, number), "change-closed").is_empty());
        assert!(retirements_of(world, branch).is_empty());
    };

    stack.branch("feature/merged", "main", "merged.txt");
    let merged = stack.open("feature/merged", "main", false);
    world.person_merges(merged, PersonMerge::Squash, MERGED_AT, HeadAfter::Kept);
    let from = world.ledger().len();
    refused(&close(world, merged, "withdrawn"), 2, "has merged");
    nothing_written(merged, "feature/merged", from);

    stack.branch("feature/blank", "main", "blank.txt");
    let blank = stack.open("feature/blank", "main", true);
    let from = world.ledger().len();
    refused(&close(world, blank, "   "), 2, "is blank");
    nothing_written(blank, "feature/blank", from);
    assert_eq!(world.change_request(blank)["CLOSED"], "false");

    stack.branch("feature/held", "main", "held.txt");
    let held = stack.open("feature/held", "main", true);
    let (token, _) = stack.session("feature/held");
    let from = world.ledger().len();
    refused(
        &close(world, held, "withdrawn"),
        2,
        &format!("held by the open session {token}"),
    );
    nothing_written(held, "feature/held", from);
    assert_eq!(world.change_request(held)["CLOSED"], "false");
    world
        .onevcs()
        .args(["session", "close", &token])
        .assert()
        .success();

    // Checked out in a registered checkout: the deletion keeps it for that, so the
    // close refuses before writing anything.
    stack.branch("feature/checked-out", "main", "out.txt");
    let out = stack.open("feature/checked-out", "main", true);
    world.git(&stack.checkout, &["checkout", "-q", "feature/checked-out"]);
    let from = world.ledger().len();
    refused(&close(world, out, "withdrawn"), 2, "checked-out");
    nothing_written(out, "feature/checked-out", from);
    world.git(&stack.checkout, &["checkout", "-q", "main"]);
}

#[test]
fn a_draft_this_hosts_publication_opened_is_closed_and_its_branch_deleted() {
    // The draft the engine withdraws is one its own session published, so the deletion
    // asks the host about that change request — open before the close, closed after
    // it — and neither answer keeps the branch from a close.
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    const BRANCH: &str = "feature/published";
    let (token, tree) = stack.session(BRANCH);
    world.commit_file(
        &tree,
        "published.txt",
        "published\n",
        "feat: a published draft",
    );
    world
        .onevcs()
        .args(["publish", &token, "--draft"])
        .assert()
        .success();
    world
        .onevcs()
        .args(["session", "close", &token])
        .assert()
        .success();
    let number = 1;
    stack.reviews.pull(1);
    assert_eq!(world.change_request(number)["PR_HEAD"], BRANCH);
    assert!(stack
        .origin_refs()
        .contains(&format!("refs/heads/{BRANCH} ")));

    let answered = succeeded(&close(world, number, "withdrawn by the plan"));
    assert_eq!(answered["outcome"], "closed");
    assert_eq!(answered["branch_removal"], "deleted");
    assert_eq!(world.change_request(number)["CLOSED"], "true");
    assert!(!stack
        .origin_refs()
        .contains(&format!("refs/heads/{BRANCH} ")));
    assert!(!holds_branch(world, &stack.checkout, BRANCH));
    let retired = retirements_of(world, BRANCH);
    assert_eq!(retired.len(), 1, "{retired:?}");
    assert_eq!(retired[0]["payload"]["mode"], "discard");
}

#[test]
fn a_host_that_answers_a_comment_or_a_close_other_than_as_asked_is_refused() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    stack.branch("feature/odd", "main", "odd.txt");
    let number = stack.open("feature/odd", "main", true);
    stack.reviews.pull(1);
    let still_held = || {
        assert!(stack.origin_refs().contains("refs/heads/feature/odd "));
        assert!(holds_branch(world, &stack.checkout, "feature/odd"));
    };

    // A comment answered without the body it was given: nothing is closed.
    stack.reviews.strip_next_post("body");
    let before = world.ledger().len();
    refused(&close(world, number, "withdrawn"), 2, "without the body");
    let written: Vec<String> = writes(&since(world, before))
        .iter()
        .map(|entry| entry["method"].as_str().expect("a method").to_owned())
        .collect();
    assert_eq!(
        written,
        vec![format!("api POST repos/{SLUG}/issues/{number}/comments")],
        "the close was withheld"
    );
    assert_eq!(world.change_request(number)["CLOSED"], "false");
    still_held();

    // A close the host answers as still open.
    host_misbehaves(world, "close-ignored");
    refused(&close(world, number, "withdrawn"), 2, "answered its state");
    assert_eq!(world.change_request(number)["CLOSED"], "false");
    still_held();
    host_behaves(world, "close-ignored");

    // A close the host answers as closed and still reports open when read again.
    host_misbehaves(world, "close-misreported");
    refused(
        &close(world, number, "withdrawn"),
        2,
        "still reports it open",
    );
    still_held();
    assert!(kinds(&change_events(world, number), "change-closed").is_empty());
    host_behaves(world, "close-misreported");

    let answered = succeeded(&close(world, number, "withdrawn"));
    assert_eq!(answered["outcome"], "closed");
    assert_eq!(answered["branch_removal"], "deleted");
}

#[test]
fn a_deletion_the_origin_declines_is_reported_and_the_next_close_finishes_it() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    stack.branch("feature/stuck", "main", "stuck.txt");
    let number = stack.open("feature/stuck", "main", true);
    stack.reviews.pull(1);
    // The origin declines every push while a file beside it says so.
    let declining = stack.origin.join("declining");
    let hook = stack.origin.join("hooks/pre-receive");
    std::fs::write(
        &hook,
        format!(
            "#!/bin/sh\nif [ -e '{}' ]; then echo 'declined by policy' >&2; exit 1; fi\n",
            declining.display()
        ),
    )
    .expect("a pre-receive hook");
    std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .expect("an executable hook");
    std::fs::write(&declining, "").expect("the origin declines");

    refused(
        &close(world, number, "withdrawn"),
        2,
        "was not deleted everywhere",
    );
    assert_eq!(
        world.change_request(number)["CLOSED"],
        "true",
        "the close itself happened"
    );
    assert!(stack.origin_refs().contains("refs/heads/feature/stuck "));

    std::fs::remove_file(&declining).expect("the origin accepts");
    let before = world.ledger().len();
    let finished = world
        .onevcs()
        .args(["change", "close", &url(number), "--reason", "withdrawn"])
        .output()
        .expect("the binary runs");
    let said = String::from_utf8_lossy(&finished.stdout);
    assert!(finished.status.success(), "{said}");
    assert!(
        said.contains(&format!(
            "{} was already closed; its branch feature/stuck deleted from the origin and \
             this host",
            url(number)
        )),
        "{said}"
    );
    assert!(
        writes(&since(world, before)).is_empty(),
        "nothing posted again"
    );
    assert!(!stack.origin_refs().contains("refs/heads/feature/stuck "));
    assert!(!holds_branch(world, &stack.checkout, "feature/stuck"));
}

#[test]
fn a_close_whose_reason_the_public_boundary_refuses_writes_nothing() {
    let (host, reviews) = boundary_stack();
    let world = &host.world;
    reviews.pull(1);
    let change = "https://github.com/sample-owner/openwidget/pull/1";
    let before = world.ledger().len();
    let output = world
        .onevcs()
        .args([
            "change",
            "close",
            change,
            "--reason",
            "Superseded by the quietharbor port.",
        ])
        .output()
        .expect("the binary runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("public output carries a term of a private repository in its body"),
        "{stderr}"
    );
    crate::boundary::assert_neutral(&stderr);
    assert!(writes(&since(world, before)).is_empty());
    assert_eq!(world.change_request(1)["CLOSED"], "false");
    assert!(reviews.conversation_bodies(1).is_empty());
}

#[test]
fn an_open_change_request_whose_branch_is_already_gone_is_closed_saying_why() {
    let stack = Stack::new(HELD_FOR_REVIEW);
    let world = &stack.world;
    stack.branch("feature/gone", "main", "gone.txt");
    let number = stack.open("feature/gone", "main", true);
    stack.reviews.pull(1);
    // Somebody deleted the branch everywhere already; the change request stays open.
    world.git(
        &stack.checkout,
        &["push", "-q", "origin", "--delete", "feature/gone"],
    );
    world.git(&stack.checkout, &["branch", "-q", "-D", "feature/gone"]);
    let answered = succeeded(&close(world, number, "withdrawn by the plan"));
    assert_eq!(answered["outcome"], "closed");
    assert_eq!(answered["branch_removal"], "already-gone");
    assert_eq!(world.change_request(number)["CLOSED"], "true");
    assert_eq!(
        stack.reviews.conversation_bodies(1),
        vec!["withdrawn by the plan".to_owned()]
    );
    assert_eq!(
        kinds(&change_events(world, number), "change-closed").len(),
        1
    );
    assert!(
        retirements_of(world, "feature/gone").is_empty(),
        "nothing deleted"
    );
}
