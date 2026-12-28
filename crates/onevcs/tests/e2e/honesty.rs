//! The honesty gate: the providers next door produce the stream the real
//! implementations produce, or they are a fiction that reports success.
//!
//! A test provider that drifts from the implementation it stands in for is worse
//! than the scripted double it replaces, because every consumer's suite then
//! proves an event stream nobody emits. So one journey runs **twice** — once on
//! `Git` + `GitHub`, once on the providers — and the two event streams are held to
//! each other, modulo the values that cannot match by nature: ids, timestamps,
//! URLs, hashes, and the paths two backends keep their state at.
//!
//! Both runs go through [`onevcs::run_with`], which is the entry point the binary
//! itself takes, so the two differ in nothing but what is behind the seam.
//!
//! This is the **offline** leg: it is fast, needs no credential, and runs in every
//! ordinary gate. `tests/smoke/honesty.rs` runs the same comparison with real
//! `Git` + real `GitHub` on the real side, and the two hold their streams to the
//! same terms because both take them from `comparison.rs`.
//!
//! Unix only, and in-process — the two exceptions this module makes to how the
//! rest of the suite works, both for the same reason: it is the *library* seam
//! under test, the binary has no way to select a backend (deliberately, so that
//! nothing invests in the CLI-invocation path), and the substituted `gh` the real
//! backend is driven against is POSIX shell. Every other journey still spawns the
//! compiled binary.

#![cfg(unix)]

// llmlint: ignore-file[e2e_not_mocked] the point of this file is to compare the real
// backend against the test backend, so one of the two runs is by construction driven
// against implementations that are not git and GitHub — that is the thing being
// verified, not a shortcut around it. The *real* run substitutes only what every other
// journey in this suite substitutes: the program that answers as `gh`. Its origin is a
// real bare repository, its checkout a real clone, and its publishing push a real
// `git push`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use clap::Parser;
use serde_json::json;

use onevcs::cli::Cli;
use onevcs::{ChangeId, Check, Git, Hosting, Provenance, Providers, Scope, SessionRequest, Vcs};
use onevcs_testing::{FileHost, HostState, MemoryVcs, VcsState};

use crate::answered::AnsweredChecks;
use crate::comparison::{compared, evidence, normalize};
use crate::registry::configure_rules;
use crate::world::World;

#[path = "../../../onevcs-testing/tests/journeys/workflows.rs"]
mod workflows;
use workflows::{reporting, run_of, KnowsWorkflows, NOT_ON_READY, UNREADABLE};

/// The policy the compared journey publishes under: a change request the host
/// lands once its required checks are green, which is the path that touches every
/// one of the six host methods.
const AUTOMATED: &str = "{publication: change-auto, approvals: required}";

/// Who the host says is calling. The substituted `gh` answers `tester`, so the
/// provider is seeded to answer the same — an authenticated user is a fact about
/// the host, and a journey that wants two backends compared states it once.
const AUTHOR: &str = "tester";

pub use crate::world::inhabit;

/// One command line, run against these implementations.
pub fn run(args: &[&str], providers: Providers<'_>) -> u8 {
    onevcs::run_with(&Cli::parse_from(args), providers)
}

/// What the substituted host reports, and what the provider is seeded with.
///
/// It names no commit, which is a host that does not say which head its checks are
/// about — read exactly as it was before checks carried one.
fn green_gate() -> Check {
    Check {
        name: "gate".to_owned(),
        status: "completed".to_owned(),
        conclusion: Some("success".to_owned()),
        required: true,
        head: None,
        // Where the check is, which the substituted `gh` reports for every check and a
        // `change-check` record carries: that the host gave an address is compared, and
        // the address itself is scrubbed.
        url: onevcs::Url::parse("https://github.com/acme-corp/hosted/actions/runs/1").ok(),
        // The run's times, which the substituted `gh` reports for every completed
        // check: what a host said is compared, and when is a clock.
        started_at: Some("2026-09-30T12:00:00Z".to_owned()),
        completed_at: Some("2026-09-30T12:00:30Z".to_owned()),
    }
}

/// A registered hosted repository with one commit ready to publish, and the token
/// that publishes it.
fn ready_to_publish(world: &World, vcs: &dyn Vcs) -> (PathBuf, String) {
    let origin = world.bare_origin("hosted");
    let checkout = world.clone_of(&origin, "hosted");
    // `register` reaches neither interface, so which implementations it is handed
    // cannot matter — and saying so here is what keeps the two runs comparable.
    assert_eq!(
        run(
            &[
                "onevcs",
                "register",
                &checkout.to_string_lossy(),
                "--origin",
                "https://github.com/acme-corp/hosted.git",
            ],
            Providers::real(),
        ),
        0,
        "the repository registers"
    );
    configure_rules(
        world,
        format!("version: 1\nrules: []\ndefault: {AUTOMATED}\n"),
    );

    // Through the interface, which is how a caller embedding this crate opens one.
    let session = vcs
        .open_session(SessionRequest {
            placement: onevcs::Placement::Shared,
            resume_bundle: None,
            worktree_of: None,
            repo: "hosted".to_owned(),
            branch: Some("feature/dual".to_owned()),
            branch_name: None,
            branch_prefix: None,
            base: None,
            execution_checkout: None,
            pool: None,
            overflow: None,
            labels: Default::default(),
            refuse_conflicts: false,
            caller_merges_base: false,
        })
        .expect("a session over the registered repository");
    world.commit_file(
        &session.worktree,
        "one.txt",
        "one\n",
        "feat: add the compared thing",
    );
    (origin, session.token.0)
}

#[test]
fn publication_events_match_across_backends() {
    // The real backend: Git, and GitHub driven through the substituted `gh` — the
    // one boundary an offline gate cannot cross.
    let real = World::new();
    inhabit(&real);
    let (origin, real_token) = ready_to_publish(&real, &Git);
    real.install_fake_host(&origin);
    real.host_checks(&[crate::world::Check {
        name: "gate",
        status: "completed",
        conclusion: Some("success"),
        required: true,
    }]);
    assert_eq!(
        run(&["onevcs", "publish", &real_token], Providers::real()),
        0,
        "the real backend publishes"
    );
    let real_events = real.events(&real_token);

    // The provided backend: the same Git, and the host from the crate next door,
    // seeded with what the substituted `gh` was scripted to say.
    let provided = World::new();
    inhabit(&provided);
    let (_origin, provided_token) = ready_to_publish(&provided, &Git);
    let mut checks = BTreeMap::new();
    checks.insert(ChangeId("1".to_owned()), vec![green_gate()]);
    let host = FileHost::seeded(
        provided.path("host.json"),
        HostState {
            authenticated_user: AUTHOR.to_owned(),
            checks,
            ..HostState::default()
        },
    )
    .expect("a file-backed host");
    assert_eq!(
        run(
            &["onevcs", "publish", &provided_token],
            Providers {
                vcs: &Git,
                hosting: &host,
            },
        ),
        0,
        "the provided backend publishes"
    );
    let provided_events = provided.events(&provided_token);

    assert_eq!(
        normalize(&real_events, real.path("").as_path(), &real_token),
        normalize(
            &provided_events,
            provided.path("").as_path(),
            &provided_token
        ),
        "the providers must emit the stream the real implementations emit"
    );
    // An event's artifact reference is only worth the evidence behind it, and the
    // id it is stored under is the one thing that cannot match — so the contents
    // are compared where the ids cannot be.
    assert_eq!(
        evidence(&real_events, &real.home()),
        evidence(&provided_events, &provided.home()),
        "the log a check's artifact holds must read the same either way"
    );
    // Not vacuously equal: the journey really did open a change, watch its checks,
    // and land it.
    let kinds: Vec<&str> = real_events
        .iter()
        .map(|event| event["kind"].as_str().expect("every event names a kind"))
        .collect();
    for expected in [
        "session-opened",
        "push",
        "change-opened",
        "change-check",
        "gate-run",
        "merge-queued",
        "change-merged",
        "merge-completed",
    ] {
        assert!(
            kinds.contains(&expected),
            "the compared journey must reach {expected}, not just {kinds:?}"
        );
    }
    // And the change request really was opened by the host, on both backends.
    assert_eq!(
        host.state().expect("readable").changes.len(),
        1,
        "the provided host holds the change the publication opened"
    );
}

#[test]
fn the_real_commands_read_what_a_provider_wrote() {
    // The providers keep a copy of one thing this crate owns: where a stream and an
    // artifact live under the state root, and which identifiers may name one. A copy
    // with no gate drifts, and this is the gate — the *real binary* is asked to read
    // what a provider wrote, which is the only reconciliation that means anything.
    let world = World::new();
    inhabit(&world);
    let identity = onevcs::Identity::new("github.com/acme-corp/hosted", "just check");
    let vcs = MemoryVcs::seeded(VcsState {
        identities: vec![identity.clone()],
        ..VcsState::default()
    });
    let session = vcs
        .open_session(SessionRequest {
            placement: onevcs::Placement::Shared,
            resume_bundle: None,
            worktree_of: None,
            repo: "hosted".to_owned(),
            branch: Some("feature/written".to_owned()),
            branch_name: None,
            branch_prefix: None,
            base: None,
            execution_checkout: None,
            pool: None,
            overflow: None,
            labels: Default::default(),
            refuse_conflicts: false,
            caller_merges_base: false,
        })
        .expect("a session");

    let factory = onevcs_testing::MemoryHost::new();
    let host = factory.for_repo("acme-corp/hosted").expect("a host");
    let change = host
        .open_change(onevcs::ChangeSpec {
            head: "feature/written".to_owned(),
            base: "main".to_owned(),
            title: "feat: the written thing".to_owned(),
            body: None,
            draft: None,
            draft_awaiting_checks: false,
        })
        .expect("opened");
    let artifact = host
        .check_log(&change, &green_gate())
        .expect("a stored log");

    // `onevcs events` reads the stream…
    let events = world.events(&session.token.0);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["kind"], "session-opened");
    assert_eq!(events[0]["payload"]["branch"], "feature/written");

    // …and `onevcs artifact cat` reads the artifact, by the id the provider handed
    // back, which is what proves both the layout and the id's shape.
    world
        .onevcs()
        .args(["artifact", "cat", &artifact.0])
        .assert()
        .success()
        .stdout("the host log for check gate\n");

    // And an identifier that is not a plain name is refused by the command too, so
    // the parser the providers carry cannot become the looser of the two.
    world
        .onevcs()
        .args(["artifact", "cat", "../escaped"])
        .assert()
        .code(2);
}

#[test]
fn session_events_match_across_backends() {
    // The real backend, over a real clone of a real bare origin.
    let real = World::new();
    inhabit(&real);
    let origin = real.bare_origin("local");
    let checkout = real.clone_of(&origin, "local");
    assert_eq!(
        run(
            &["onevcs", "register", &checkout.to_string_lossy()],
            Providers::real()
        ),
        0,
        "the repository registers"
    );
    // The identity the registry derived, which is what the provider is seeded with
    // — a scenario a journey writes down is one the real backend agreed to.
    let identity = Git
        .resolve_identity(&checkout.to_string_lossy())
        .expect("the registered identity");
    let real_token = session_journey(&Git, &identity.origin);
    let real_events = real.events(&real_token);
    // A second branch, preserved as finished work: the verb a row is offered under
    // is decided by provenance, and a mapping only one backend is held to is one
    // that drifts.
    preserved_journey(
        &Git,
        &identity.origin,
        "feature/finished",
        Provenance::Complete,
    );
    // Asked before this process is pointed at the other world: the real backend
    // answers out of the state root it was working in.
    let real_rows = Git.recoverable(Scope::All).expect("the real answer");

    // The provided backend, knowing that identity and nothing else.
    let provided = World::new();
    inhabit(&provided);
    let vcs = MemoryVcs::seeded(VcsState {
        identities: vec![identity.clone()],
        ..VcsState::default()
    });
    let provided_token = session_journey(&vcs, &identity.origin);
    let provided_events = provided.events(&provided_token);
    preserved_journey(
        &vcs,
        &identity.origin,
        "feature/finished",
        Provenance::Complete,
    );

    assert_eq!(
        normalize(&real_events, real.path("").as_path(), &real_token),
        normalize(
            &provided_events,
            provided.path("").as_path(),
            &provided_token
        ),
        "opening a session and preserving its work must read the same either way"
    );
    assert_eq!(
        compared(&real_events)
            .iter()
            .map(|event| event["kind"].clone())
            .collect::<Vec<_>>(),
        vec!["session-opened", "commit-preserved"],
        "the compared journey opens a session and preserves its work"
    );

    // The answer, not only the stream: both backends report the branch as work
    // that has not been published, and say why it may not be published as it is.
    for (backend, rows) in [
        ("Git", real_rows),
        (
            "MemoryVcs",
            vcs.recoverable(Scope::All).expect("the answer"),
        ),
    ] {
        let mut rows = rows;
        // By name, because the report's own order is by when each branch was last
        // committed to and the two backends are not asked to agree about a clock.
        rows.sort_by(|a, b| a.branch.branch.cmp(&b.branch.branch));
        let branches: Vec<&str> = rows.iter().map(|row| row.branch.branch.as_str()).collect();
        assert_eq!(
            branches,
            vec!["feature/finished", "feature/preserved"],
            "{backend} must report both preserved branches"
        );
        assert_eq!(rows[0].branch.provenance, Provenance::Complete);
        assert_eq!(rows[1].branch.provenance, Provenance::IncompleteStep);
        // The mapping itself, held across the two implementations of it: the
        // provenance decides the verb, and both spellings name the repository by
        // path so the command runs wherever the row is read.
        assert_eq!(
            rows[0].recover_command[..3],
            ["onevcs", "publish-branch", "feature/finished"],
            "{backend} offers finished work the verb that lands one branch"
        );
        assert_eq!(
            rows[1].recover_command[..3],
            ["onevcs", "recover", "feature/preserved"],
            "{backend} offers interrupted work the verb that attests it"
        );
        for row in &rows {
            assert_eq!(row.recover_command[3], "--repo", "{backend}: {row:?}");
            assert!(
                std::path::Path::new(&row.recover_command[4]).is_absolute(),
                "{backend} names the repository by a path that does not depend on a \
                 working directory: {row:?}"
            );
        }
    }
}

/// The journey the two event streams are compared over.
fn session_journey(vcs: &dyn Vcs, identity: &str) -> String {
    preserved_journey(
        vcs,
        identity,
        "feature/preserved",
        Provenance::IncompleteStep,
    )
}

/// Open a session over `identity`, leave work in it, and preserve that work.
fn preserved_journey(
    vcs: &dyn Vcs,
    identity: &str,
    branch: &str,
    provenance: Provenance,
) -> String {
    let session = vcs
        .open_session(SessionRequest {
            placement: onevcs::Placement::Shared,
            resume_bundle: None,
            worktree_of: None,
            repo: identity.to_owned(),
            branch: Some(branch.to_owned()),
            branch_name: None,
            branch_prefix: None,
            // Named, because a repository with no origin has no default branch to
            // ask for — which is the same answer both backends give.
            base: Some("main".to_owned()),
            execution_checkout: None,
            pool: None,
            overflow: None,
            labels: Default::default(),
            refuse_conflicts: false,
            caller_merges_base: false,
        })
        .expect("a session");
    // The in-memory provider names a tree it does not create, which is the one
    // thing it says about itself; the real one has a tree to leave work in.
    if session.worktree.is_dir() {
        std::fs::write(session.worktree.join("work.txt"), "work\n").expect("work in the tree");
    }
    vcs.preserve(&session, provenance)
        .expect("the work is preserved");
    session.token.0
}

/// The policy the smoke tier's honesty journey publishes under: open a change request
/// and merge it, with nothing required.
const DIRECT: &str =
    "version: 3\nrules: []\ndefault:\n  publication: change-direct\n  approvals: none\n";

/// The `kind` of every event in `events`, in order.
fn kinds_in(events: &[serde_json::Value]) -> Vec<&str> {
    events
        .iter()
        .map(|event| event["kind"].as_str().expect("every event names a kind"))
        .collect()
}

/// The one `change-check` in `events`, and the kinds either side of it.
fn the_check_between(events: &[serde_json::Value]) -> (&str, &serde_json::Value, &str) {
    let kinds = kinds_in(events);
    let at: Vec<usize> = (0..kinds.len())
        .filter(|&i| kinds[i] == "change-check")
        .collect();
    assert_eq!(at.len(), 1, "one change-check: {kinds:?}");
    let at = at[0];
    (kinds[at - 1], &events[at]["payload"], kinds[at + 1])
}

#[test]
fn a_check_the_host_queues_only_after_the_draft_lifts_is_replayed_where_the_real_stream_read_it() {
    // What the smoke tier's honesty journey lost a race to: nothing on the head while
    // the watch reads it, then the scratch repository's own workflow queued — a check
    // nothing requires — by the time the merge re-verifies under its turn. The real
    // GitHub implementation, over the substituted `gh`, reads it there.
    let real = World::new();
    inhabit(&real);
    let (origin, real_token) = ready_to_publish(&real, &Git);
    configure_rules(&real, DIRECT);
    real.install_fake_host(&origin);
    real.host_checks(&[]);
    real.host_checks_after_ready(&[crate::world::Check {
        name: "check",
        status: "queued",
        conclusion: None,
        required: false,
    }]);
    assert_eq!(
        run(&["onevcs", "publish", &real_token], Providers::real()),
        0,
        "the real backend publishes"
    );
    let real_events = real.events(&real_token);
    let (before, payload, after) = the_check_between(&real_events);
    assert_eq!(
        (before, after),
        ("lock-acquired", "merge-queued"),
        "{:?}",
        kinds_in(&real_events)
    );
    assert_eq!(
        (
            &payload["name"],
            &payload["required"],
            &payload["status"],
            &payload["state"]
        ),
        (
            &json!("check"),
            &json!(false),
            &json!("queued"),
            &json!("pending")
        ),
        "{payload}"
    );

    // The providers, seeded with what the real stream says each reading answered.
    let answered = AnsweredChecks::of(&real_events, &real.home()).expect("a replayable stream");
    let provided = World::new();
    inhabit(&provided);
    let (_origin, provided_token) = ready_to_publish(&provided, &Git);
    configure_rules(&provided, DIRECT);
    let host = FileHost::seeded(
        provided.path("host.json"),
        answered.seed(HostState {
            authenticated_user: AUTHOR.to_owned(),
            ..HostState::default()
        }),
    )
    .expect("a file-backed host");
    assert_eq!(
        run(
            &["onevcs", "publish", &provided_token],
            Providers {
                vcs: &Git,
                hosting: &host,
            },
        ),
        0,
        "the provided backend publishes"
    );
    let provided_events = provided.events(&provided_token);
    let (before, replayed, after) = the_check_between(&provided_events);
    assert_eq!(
        (before, after),
        ("lock-acquired", "merge-queued"),
        "{:?}",
        kinds_in(&provided_events)
    );
    assert_eq!(
        replayed, payload,
        "the providers record the check as the real host reported it"
    );
    assert_eq!(
        normalize(&real_events, real.path("").as_path(), &real_token),
        normalize(
            &provided_events,
            provided.path("").as_path(),
            &provided_token
        ),
        "the providers must emit the stream the real implementations emit"
    );
}

#[test]
fn a_real_stream_reading_one_check_twice_on_one_side_of_its_lift_is_refused_rather_than_replayed() {
    let home = World::new();
    let read = |status: &str| {
        json!({"kind": "change-check", "artifacts": [], "payload": {
            "name": "check", "required": false, "status": status, "from_status": null,
            "conclusion": null, "state": "pending", "started_at": null, "completed_at": null,
            "url": null,
        }})
    };
    let lifted = json!({"kind": "draft-lifted", "payload": {}});
    for events in [
        vec![read("queued"), read("in_progress")],
        vec![lifted.clone(), read("queued"), read("in_progress")],
    ] {
        let refusal = AnsweredChecks::of(&events, &home.home())
            .err()
            .expect("two readings of one check on one side are refused");
        assert!(
            refusal.contains("\"check\" twice on one side of its lift"),
            "{refusal}"
        );
    }
    // Once each side is one reading, and it replays.
    let state = AnsweredChecks::of(&[read("queued"), lifted, read("in_progress")], &home.home())
        .expect("one reading each side")
        .seed(HostState::default());
    let change = ChangeId("1".to_owned());
    let statuses = |readings: &BTreeMap<ChangeId, Vec<Vec<Check>>>| -> Vec<Vec<String>> {
        readings[&change]
            .iter()
            .map(|reading| reading.iter().map(|check| check.status.clone()).collect())
            .collect()
    };
    assert_eq!(statuses(&state.check_readings), [["queued"]]);
    assert_eq!(
        statuses(&state.check_readings_after_lift),
        [["in_progress"]]
    );
}

/// How a publication over skipped draft checks ended, in the terms both backends share:
/// its outcome, what an early lift awaited, and the verdict its checks settled on.
fn ending(
    published: &onevcs::PublishOutcome,
    events: &[serde_json::Value],
) -> (String, Vec<serde_json::Value>) {
    let outcome = match published {
        onevcs::PublishOutcome::Merged(_) => "merged".to_owned(),
        onevcs::PublishOutcome::Failed { kind, armed, .. } => {
            format!("{kind:?}, armed: {}", armed.is_some())
        }
        other => panic!("a `change-auto` publication merges or fails: {other:?}"),
    };
    let said = events
        .iter()
        .filter_map(|event| match event["kind"].as_str() {
            Some("draft-lifted-early") => Some(json!({"awaited": event["payload"]["awaited"]})),
            Some("checks-settled") => Some(json!({
                "verdict": event["payload"]["verdict"],
                "skipped": event["payload"]["skipped"],
            })),
            _ => None,
        })
        .collect();
    (outcome, said)
}

// llmlint: ignore-block[expensive_tests_stay_behind_their_own_edge] it publishes for real
// through `onevcs` and in simulation through `onevcs-testing`, and `onevcs` builds against
// `onevcs-usage` and `onevcs-usage-report`, so an edge of its own would read those four
// crates: this tier's own edge, less only the exposure audit. Each unsettled case is bounded at 0.3s, and `lifecycle.rs` holds the cases
// that need no real publication.
#[test]
fn a_skipped_draft_check_awaits_the_same_run_in_a_real_publication_and_a_simulated_one() {
    // `onevcs-testing` keeps a copy of the rule `Watcher::awaiting_a_run` states, and this
    // is what holds it there: one host, published to by the real watch and by the copy.
    let skip = |workflow, run| run_of("gate", workflow, Some("skipped"), run);
    let pass = |workflow, run| run_of("gate", workflow, Some("success"), run);
    let (ci, lint) = (Some("ci"), Some("lint"));
    let apart = [skip(ci, 1), skip(lint, 2)];
    let alike = [skip(None, 1), skip(None, 2)];
    let with = |draft: &[Check], more: &[Check]| [draft, more].concat();
    let cases: Vec<(&str, Vec<Check>, Vec<Check>, bool)> = vec![
        (
            "one skip, one run",
            vec![skip(None, 1)],
            vec![skip(None, 1), pass(None, 3)],
            true,
        ),
        (
            "two alike, one run",
            alike.to_vec(),
            with(&alike, &[pass(None, 3)]),
            false,
        ),
        (
            "two alike, each answered",
            alike.to_vec(),
            vec![pass(None, 3), pass(None, 4)],
            true,
        ),
        (
            "two workflows, one reran",
            apart.to_vec(),
            with(&apart, &[pass(ci, 3)]),
            false,
        ),
        (
            "two workflows, both reran",
            apart.to_vec(),
            with(&apart, &[pass(ci, 3), pass(lint, 4)]),
            true,
        ),
        (
            "one workflow passed, the other's run is owed",
            vec![pass(ci, 1), skip(lint, 2)],
            vec![pass(ci, 1), skip(lint, 2)],
            false,
        ),
        (
            "a workflow that ran over its own skip before any lift",
            vec![skip(ci, 1), pass(ci, 2)],
            vec![skip(ci, 1), pass(ci, 2)],
            true,
        ),
        (
            "a workflow the host fails to read",
            vec![skip(Some(UNREADABLE), 1)],
            vec![skip(Some(UNREADABLE), 1), pass(Some(UNREADABLE), 3)],
            false,
        ),
        (
            "a workflow no lift runs again",
            vec![skip(Some(NOT_ON_READY), 1)],
            vec![skip(Some(NOT_ON_READY), 1)],
            true,
        ),
    ];
    for (case, draft, after, merges) in cases {
        // Where nothing names a workflow, the host is the testing one as a consumer has it.
        let named = draft.iter().any(|check| {
            check
                .url
                .as_ref()
                .is_some_and(|url| url.path().contains("workflows"))
        });
        let publish = |vcs: &dyn Vcs, token: &str| {
            let host = reporting(&draft, &after);
            let knowing = KnowsWorkflows(&host);
            let hosting: &dyn Hosting = if named { &knowing } else { &host };
            onevcs::publish(
                &Providers { vcs, hosting },
                &onevcs::SessionToken(token.to_owned()),
                &onevcs::PublishRequest::default(),
            )
            .expect("the publication runs")
            .outcome
        };

        let real = World::new();
        inhabit(&real);
        std::env::set_var("ONEVCS_DRAFT_CHECKS_GRACE_SECONDS", "0.05");
        std::env::set_var(
            "ONEVCS_CHECKS_TIMEOUT_SECONDS",
            if merges { "20" } else { "0.3" },
        );
        let (_origin, token) = ready_to_publish(&real, &Git);
        configure_rules(
            &real,
            "version: 3\nrules: []\ndefault: {publication: change-auto, approvals: none}\n",
        );
        let outcome = publish(&Git, &token);
        let real = ending(&outcome, &real.events(&token));

        let simulated = World::new();
        inhabit(&simulated);
        let vcs = MemoryVcs::seeded(VcsState {
            identities: vec![onevcs::Identity::new(
                "github.com/acme-corp/hosted",
                "just check",
            )],
            policy: Some(onevcs::MergePolicy::ChangeAuto),
            approvals: Some(onevcs::rules::Approvals::None),
            ..VcsState::default()
        });
        let token = preserved_journey(
            &vcs,
            "github.com/acme-corp/hosted",
            "feature/dual",
            Provenance::Complete,
        );
        let outcome = publish(&vcs, &token);
        let simulated = ending(&outcome, &simulated.events(&token));

        assert_eq!(real, simulated, "{case}");
        assert_eq!(real.0 == "merged", merges, "{case}: {real:?}");
    }
}
// llmlint: ignore-end[expensive_tests_stay_behind_their_own_edge]
