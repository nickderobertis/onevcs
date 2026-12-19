//! Which repository and branch the requests of an operation are recorded under: every
//! operation that says so for itself, driven until it asks its host something, and every
//! record that leaves read back.
//!
//! `usage/unix.rs` holds what a record is; this holds the labels alone, over the whole
//! crate's operations, and so runs with the crate's journeys rather than with recording's.

// llmlint: ignore-file[e2e_not_mocked] the remote host's own decisioning is the one boundary
// an offline gate cannot drive: `world.rs` installs a program that answers it as `gh` and says
// in full what stays real. What is put in front of it here adds the lines real `gh` prints
// under `GH_DEBUG=api` (`tests/fixtures/gh-debug/`), which is what recording reads.

use std::path::PathBuf;

use serde_json::{json, Value};

use crate::host::{Hosted, AUTOMATED, AUTOMATED_READY, OPEN, REVIEWED};
use crate::review_host::ReviewHost;
use crate::usage::desk::{records_in, Answer};
use crate::world::{token_of, worktree_of, Check, HeadAfter, PersonMerge};

const IDENTITY: &str = "github.com/acme-corp/hosted";
const BRANCH: &str = "feature/labelled";

/// The host's program behind one that first says what it asks as real `gh` does: a REST
/// call by its own path, and any other as the one GraphQL request it makes.
const SHOWN: &str = r#"#!/bin/sh
here="$(dirname "$0")"
case "$GH_DEBUG" in
  *api*)
    shown=graphql path=
    for argument in "$@"; do
      case "$argument" in
        repos/*|user) shown=rest-query path="/$(printf '%s' "$argument" | sed 's/[&|]/\\&/g')"; break ;;
      esac
    done
    sed "s|{path}|$path|" "$here/debug/$shown" >&2
    ;;
esac
exec "$here/gh" "$@"
"#;

fn check(status: &'static str, conclusion: Option<&'static str>) -> Check {
    Check {
        name: "gate",
        status,
        conclusion,
        required: true,
    }
}

/// The labels of a request `verb` makes about the one repository here, and `branch`.
fn about(verb: &str, branch: Option<&str>) -> Value {
    let mut labels = json!({"onevcs.verb": verb, "onevcs.identity": IDENTITY});
    if let Some(branch) = branch {
        labels["onevcs.branch"] = branch.into();
    }
    labels
}

/// A hosted repository whose `gh` shows its requests.
struct Labelled {
    hosted: Hosted,
    /// Held for its lifetime: it answers the host's GraphQL reads.
    reviews: ReviewHost,
}

impl Labelled {
    fn new(policy: &str) -> Self {
        use std::os::unix::fs::PermissionsExt as _;

        let hosted = Hosted::new(policy);
        let reviews = hosted.world.serve_reviews("acme-corp/hosted");
        let debug = hosted.world.path("bin/debug");
        std::fs::create_dir(&debug).expect("a directory");
        for name in ["rest-query", "graphql"] {
            let asked = "/repos/acme/alpha/pulls?state=closed&per_page=1&head=acme:nope";
            let shown = Answer::captured(name, time::OffsetDateTime::now_utc()).debug();
            std::fs::write(debug.join(name), shown.replace(asked, "{path}")).expect("its lines");
        }
        let program = hosted.world.path("bin/shown");
        std::fs::write(&program, SHOWN).expect("the program in front");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
            .expect("it is executable");
        Self { hosted, reviews }
    }

    fn store(&self) -> PathBuf {
        self.hosted.world.home().join("usage")
    }

    /// Runs `onevcs` with `arguments`, which ends with `code`: what it printed, and each call it
    /// made of `gh` with the labels of the one record it left.
    #[track_caller]
    fn run(&self, arguments: &[&str], code: i32) -> (String, Vec<(String, Value)>) {
        let world = &self.hosted.world;
        let (asked, kept) = (world.host_calls().len(), records_in(&self.store()).len());
        let ended = world
            .onevcs()
            .env("ONEVCS_GH", world.path("bin/shown"))
            .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1")
            .env("GH_TOKEN", "stand-in-of-no-account")
            .args(arguments)
            .output()
            .expect("the binary runs");
        let said = String::from_utf8_lossy(&ended.stderr);
        assert_eq!(ended.status.code(), Some(code), "{arguments:?}: {said}");
        let calls = world.host_calls().split_off(asked);
        let records = records_in(&self.store()).split_off(kept);
        assert_eq!(records.len(), calls.len(), "{calls:#?}");
        let labels = records.iter().map(|record| record["labels"].clone());
        let labelled = calls.into_iter().zip(labels).collect();
        (String::from_utf8(ended.stdout).expect("UTF-8"), labelled)
    }

    /// The same, every request of it labelled `verb`, this repository and `branch`. `asks` is a
    /// part of each call it has to have made for the journey to be about anything.
    #[track_caller]
    fn labels(
        &self,
        arguments: &[&str],
        (verb, branch): (&str, Option<&str>),
        asks: &[&str],
        code: i32,
    ) -> String {
        let (printed, labelled) = self.run(arguments, code);
        for ask in asks {
            assert!(
                labelled.iter().any(|(call, _)| call.contains(ask)),
                "{arguments:?} asks {ask:?}: {labelled:#?}"
            );
        }
        for (call, labels) in &labelled {
            assert_eq!(*labels, about(verb, branch), "{arguments:?}: {call}");
        }
        printed
    }

    /// A change request a person opened on the host from [`BRANCH`]: its URL.
    fn opened_by_a_person(&self) -> String {
        let Hosted {
            world, checkout, ..
        } = &self.hosted;
        world.git(checkout, &["checkout", "-q", "-b", BRANCH]);
        world.commit_file(checkout, "one.txt", "one\n", "feat: a person's change");
        world.git(checkout, &["push", "-q", "origin", BRANCH]);
        world.git(checkout, &["checkout", "-q", "main"]);
        world.git(checkout, &["branch", "-q", "-D", BRANCH]);
        world.on_the_host(&[
            "pr",
            "create",
            "--repo",
            "acme-corp/hosted",
            "--head",
            BRANCH,
            "--base",
            "main",
            "--title",
            "feat: a person's change",
            "--body",
            "One.",
        ]);
        "https://github.com/acme-corp/hosted/pull/1".to_owned()
    }

    /// Lands a commit on the base from a clone of its own.
    fn moves_the_base(&self) {
        let world = &self.hosted.world;
        let elsewhere = world.clone_of(&self.hosted.origin, "elsewhere");
        world.commit_file(&elsewhere, "other.txt", "other\n", "feat: another change");
        world.git(&elsewhere, &["push", "-q", "origin", "main"]);
    }
}

#[test]
fn what_asks_about_a_repository_is_recorded_under_it_and_no_branch() {
    let desk = Labelled::new(REVIEWED);
    let url = desk.opened_by_a_person();
    std::fs::write(
        desk.hosted.world.home().join("releases.yml"),
        "version: 1\ndefault:\n  adoption: fast\nrepositories:\n  - match: {host: github.com, \
         owner: acme-corp, name: hosted}\n    adoption: published\n    release_change:\n      \
         head: \"feature/*\"\n",
    )
    .expect("a release-targets file");
    desk.labels(
        &["repos", "--audit-gates"],
        ("repos", None),
        &["/rules/branches/main"],
        0,
    );
    let asked = desk.hosted.world.path("asked.json");
    std::fs::write(&asked, json!({"repository": IDENTITY}).to_string()).expect("a request");
    desk.labels(
        &[
            "boundary",
            "inspect",
            "--input",
            &asked.display().to_string(),
        ],
        ("boundary inspect", None),
        &["api repos/acme-corp/hosted "],
        0,
    );
    // Refused by this host too, whose GraphQL answers are the review reads' alone.
    desk.labels(
        &["change", "comment", "show", &url, "--key", "report"],
        ("change comment show", None),
        &["api graphql"],
        2,
    );
    let held = desk.labels(
        &["release", "holdup", IDENTITY],
        ("release holdup", None),
        &["api graphql"],
        0,
    );
    assert!(held.contains(&url), "{held}");
    // Refused by this host, which answers none of these queries: recorded as any other is.
    desk.labels(
        &[
            "host",
            "run-jobs",
            "--repo",
            "acme-corp/hosted",
            "--run",
            "1",
        ],
        ("host run-jobs", None),
        &["/actions/runs/1/jobs"],
        1,
    );
    desk.labels(
        &[
            "change",
            "standings",
            IDENTITY,
            "--root",
            "main",
            "--change",
            &url,
        ],
        ("change standings", None),
        &["api graphql"],
        0,
    );
    desk.reviews.pull(1);
    desk.labels(
        &["change", "comments", &url],
        ("change comments", None),
        &["api graphql"],
        0,
    );
}

#[test]
fn a_landing_only_the_host_knows_of_is_asked_about_under_its_repository() {
    let desk = Labelled::new(REVIEWED);
    let url = desk.opened_by_a_person();
    desk.hosted.world.person_merges(
        1,
        PersonMerge::Squash,
        "2026-10-11T09:30:00Z",
        HeadAfter::Kept,
    );
    let (report, labelled) = desk.run(&["status", &url, "--json"], 0);
    // Its branch is the host's to name, so only what is asked after that answer is of it.
    let (first, later) = labelled.split_first().expect("it asks");
    assert!(first.0.starts_with("api graphql"), "{first:?}");
    assert_eq!(first.1, about("status", None));
    for (call, labels) in later {
        assert_eq!(*labels, about("status", Some(BRANCH)), "{call}");
    }
    let report: Value = serde_json::from_str(&report).expect("a report");
    assert_eq!(report["publication"]["landed"]["state"], "yes", "{report}");
}

#[test]
fn what_asks_about_a_branch_already_published_is_recorded_under_it() {
    let desk = Labelled::new(AUTOMATED_READY);
    let world = &desk.hosted.world;
    world.host_checks(&[check("in_progress", None)]);
    let token = desk
        .hosted
        .change(BRANCH, "feat: land after the watch ends");
    desk.labels(
        &["publish", &token],
        ("publish", Some(BRANCH)),
        &["pr create"],
        1,
    );
    // Open still, so the host's answer keeps it.
    desk.labels(
        &["retire", BRANCH, "--repo", "hosted", "--dry-run"],
        ("retire", Some(BRANCH)),
        &["pr view"],
        4,
    );
    desk.labels(
        &["status", BRANCH],
        ("status", Some(BRANCH)),
        &["pr view", "/pulls?"],
        0,
    );
    // And once the host has merged it, the read that finds so.
    world.host_checks(&[check("completed", Some("success"))]);
    world.let_the_host_act();
    desk.labels(
        &["status", BRANCH],
        ("status", Some(BRANCH)),
        &["mergedAt"],
        0,
    );
    assert_eq!(world.events_of(&token, "change-merged").len(), 1);
}

#[test]
fn a_publication_taken_up_again_is_recorded_under_its_branch_wherever_its_base_is() {
    let desk = Labelled::new(AUTOMATED);
    let world = &desk.hosted.world;
    world.host_checks(&[check("completed", Some("failure"))]);
    crate::publish_branch::finished_hosted_branch(&desk.hosted, BRANCH, "feat: a thing");
    let repo = desk.hosted.checkout.display().to_string();
    let publish = ["publish-branch", BRANCH, "--repo", &repo];
    let labels = ("publish-branch", Some(BRANCH));
    desk.labels(&publish, labels, &["pr create"], 1);

    // The base has moved, so the host is asked whether the head may land as it stands.
    desk.moves_the_base();
    world.host_checks(&[check("completed", Some("success"))]);
    desk.labels(&publish, labels, &["/rules/branches/main", "pr merge"], 0);
    let stream = format!("publish-branch-{}", BRANCH.replace('/', "-"));
    assert_eq!(world.events_of(&stream, "publication-resumed").len(), 1);
}

#[test]
fn a_branch_behind_its_base_is_recorded_under_itself_as_it_is_opened_and_published() {
    let desk = Labelled::new(OPEN);
    let world = &desk.hosted.world;
    let checkout = &desk.hosted.checkout;
    world.host_checks(&[check("completed", Some("success"))]);
    for name in [BRANCH, "feature/by-name"] {
        world.git(checkout, &["checkout", "-q", "-b", name, "main"]);
        let file = format!("{}.txt", name.replace('/', "-"));
        world.commit_file(checkout, &file, "one\n", "feat: a thing");
    }
    world.git(checkout, &["checkout", "-q", "main"]);
    desk.moves_the_base();
    let asked = ["/rules/branches/main"];
    let opened = desk.labels(
        &["session", "open", "hosted", "--branch", BRANCH],
        ("session open", Some(BRANCH)),
        &asked,
        0,
    );
    let opened = opened.as_bytes();
    assert!(worktree_of(opened).join("feature-labelled.txt").exists());
    desk.labels(
        &["publish", &token_of(opened)],
        ("publish", Some(BRANCH)),
        &asked,
        0,
    );
    let repo = checkout.display().to_string();
    desk.labels(
        &["publish-branch", "feature/by-name", "--repo", &repo],
        ("publish-branch", Some("feature/by-name")),
        &asked,
        0,
    );
}
