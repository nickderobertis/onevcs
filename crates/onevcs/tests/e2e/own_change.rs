//! A branch is retired as merged only on its own repository's change request.
//!
//! The journeys behind the amendment of that name in `docs/contract.md`. Several
//! repositories on one host publish one branch name, as a fleet of agents reusing a
//! branch name does: a branch-keyed verb's stream is one per *name*, so every one of them
//! records into the same file, and change request numbers collide across repositories as
//! a matter of course. Each journey drives the real binary — `publish-branch`, `session
//! close`, the automatic pass `retire-finished` and `onevcs sweep` — over real origins and
//! real clones, and reads what happened off git and off the substituted host's own record
//! of every call it was asked.

// llmlint: ignore-file[expensive_tests_stay_behind_their_own_edge] what these journeys
// exercise is the pass over finished branches and what it asks of the host — `retire.rs`,
// `verdict.rs`, `remembered.rs`, `remote_calls.rs`, `stream.rs`, `gh.rs` and the `gh`
// double — which is exactly what the e2e tier's inputs are keyed on, so an edge of their
// own would rerun on the same changes. Their waits are the two seconds a record must
// stand before it is remembered and the one second a publication watches, which are the
// behaviour the journeys are about rather than a cost an unrelated change pays.
// llmlint: ignore-file[e2e_not_mocked] the remote host's own decisioning — whether a
// change request is open, merged, or closed, and at which head — is the one boundary an
// offline gate cannot drive, and `world.rs` installs the program that answers it as `gh`,
// one repository at a time. Nothing else is substituted: the origins are real bare
// repositories, the checkouts and run clones real clones, and every deletion a real
// `update-ref` or `push --delete`.

#![cfg(unix)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use predicates::prelude::*;
use serde_json::{json, Value};

use crate::host::REVIEWED;
use crate::registry::configure_rules;
use crate::retire::{events, verb};
use crate::world::{token_of, worktree_of, World};

/// The branch name every repository here publishes, as the incident's did.
const BRANCH: &str = "nick/dev-debuginfo-off";
/// The one stream every `publish-branch` of that name records into.
const STREAM: &str = "publish-branch-nick-dev-debuginfo-off";

/// One registered repository on the substituted host.
struct Repo {
    name: &'static str,
    origin: PathBuf,
    checkout: PathBuf,
}

impl Repo {
    fn slug(&self) -> String {
        format!("acme-corp/{}", self.name)
    }

    fn key(&self) -> String {
        format!("github.com/acme-corp/{}", self.name)
    }

    fn url(&self, number: usize) -> String {
        format!("https://github.com/acme-corp/{}/pull/{number}", self.name)
    }
}

/// Several repositories on one host, each registered under its own GitHub origin and
/// answered by its own repository on the substituted host.
struct Fleet {
    world: World,
    repos: Vec<Repo>,
}

impl Fleet {
    fn new(names: &[&'static str]) -> Self {
        let world = World::new();
        let mut repos = Vec::new();
        for name in names {
            let origin = world.bare_origin(name);
            let checkout = world.clone_of(&origin, name);
            let repo = Repo {
                name,
                origin,
                checkout,
            };
            // Public, so no repository's name is a term another one's publication must
            // keep out of what it writes.
            world.install_fake_host_for(&repo.slug(), &repo.origin);
            world.host_visibility(&repo.slug(), "public");
            world
                .onevcs()
                .args([
                    "register",
                    &repo.checkout.to_string_lossy(),
                    "--origin",
                    &format!("https://github.com/{}.git", repo.slug()),
                ])
                .assert()
                .success();
            repos.push(repo);
        }
        configure_rules(
            &world,
            format!("version: 3\nrules: []\ndefault: {REVIEWED}\n"),
        );
        Fleet { world, repos }
    }

    fn repo(&self, name: &str) -> &Repo {
        self.repos
            .iter()
            .find(|repo| repo.name == name)
            .expect("a repository of this fleet")
    }

    /// Open a session over `branch` in `repo` with no pool slot — so its run clone
    /// outlives it — commit `file` there, and close it, which hands the branch back to
    /// the checkout and runs the close's own retirement. Answers the session's token.
    fn worked(&self, repo: &Repo, branch: &str, file: &str) -> String {
        let opened = self
            .world
            .onevcs()
            .args([
                "session", "open", repo.name, "--branch", branch, "--pool", "0",
            ])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        let token = token_of(&opened);
        self.world.commit_file(
            &worktree_of(&opened),
            file,
            &format!("{} wrote this\n", repo.name),
            &format!("feat: {}'s {file}", repo.name),
        );
        self.close(&token);
        token
    }

    fn close(&self, token: &str) {
        self.world
            .onevcs()
            .args(["session", "close", token])
            .assert()
            .success();
    }

    /// Continue `branch` in a session of its own and close that again, as the next run
    /// on a host does — every close asking for its own retirement.
    fn continued(&self, repo: &Repo, branch: &str) -> String {
        let opened = self
            .world
            .onevcs()
            .args([
                "session", "open", repo.name, "--branch", branch, "--pool", "0",
            ])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        let token = token_of(&opened);
        self.close(&token);
        token
    }

    /// Publish `branch` by name, which under this fleet's policy opens a change request
    /// and keeps it as a draft for review.
    fn publish(&self, repo: &Repo, branch: &str) {
        self.world
            .onevcs()
            .args([
                "publish-branch",
                branch,
                "--repo",
                &repo.checkout.to_string_lossy(),
            ])
            .assert()
            .success()
            .stdout(predicate::str::contains(
                "kept as a draft for its user's review",
            ));
    }

    /// A change request of `repo`'s own that merged long ago, at a squash commit its
    /// base carries — the number another repository's new change request will take.
    fn merged_long_ago(&self, repo: &Repo, number: usize) {
        let work = self
            .world
            .clone_of(&repo.origin, &format!("{}-old-{number}", repo.name));
        self.world.commit_file(
            &work,
            &format!("old-{number}.txt"),
            "old work\n",
            &format!("feat: {}'s old work (#{number})", repo.name),
        );
        self.world.git(&work, &["push", "-q", "origin", "main"]);
        let merged = self
            .world
            .git(&work, &["rev-parse", "HEAD"])
            .trim()
            .to_owned();
        self.world.host_change_request_in(
            &repo.slug(),
            number,
            &[
                ("PR_NUMBER", &number.to_string()),
                ("PR_URL", &repo.url(number)),
                ("PR_STATE", "MERGED"),
                ("PR_HEAD", &format!("old/work-{number}")),
                ("PR_BASE", "main"),
                ("PR_HEAD_SHA", &merged),
                ("PR_MERGE_COMMIT", &merged),
                ("PR_MERGED_AT", "2026-06-20T23:12:25Z"),
            ],
        );
    }

    /// The host squash-merges change request `number` of `repo` from the head it holds,
    /// as a person merging it on GitHub does. Answers the commit the base reached.
    fn merges(&self, repo: &Repo, number: usize, branch: &str) -> String {
        let work = self
            .world
            .clone_of(&repo.origin, &format!("{}-merge-{number}", repo.name));
        self.world.git(&work, &["fetch", "-q", "origin", branch]);
        self.world
            .git(&work, &["merge", "-q", "--squash", "FETCH_HEAD"]);
        self.world.git(
            &work,
            &["commit", "-q", "-m", &format!("feat: {branch} (#{number})")],
        );
        self.world.git(&work, &["push", "-q", "origin", "main"]);
        let merged = self
            .world
            .git(&work, &["rev-parse", "HEAD"])
            .trim()
            .to_owned();
        self.world.host_change_request_in(
            &repo.slug(),
            number,
            &[
                ("PR_STATE", "MERGED"),
                ("PR_MERGE_COMMIT", &merged),
                ("PR_MERGED_AT", "2026-10-12T11:28:05Z"),
            ],
        );
        merged
    }

    /// Commit content onto `branch` in `repo`'s checkout and push it, after whatever the
    /// host merged: work the merge never saw.
    fn more_work(&self, repo: &Repo, branch: &str, file: &str) -> String {
        self.world.git(&repo.checkout, &["checkout", "-q", branch]);
        self.world.commit_file(
            &repo.checkout,
            file,
            "written after the merge\n",
            &format!("feat: {file}, after the merge"),
        );
        self.world
            .git(&repo.checkout, &["push", "-q", "origin", branch]);
        let tip = self
            .world
            .git(&repo.checkout, &["rev-parse", "HEAD"])
            .trim()
            .to_owned();
        self.world.git(&repo.checkout, &["checkout", "-q", "main"]);
        tip
    }

    /// Where every place this host keeps `repo`'s work has `branch`: its checkout, every
    /// run clone of its sessions, and its origin.
    fn copies(&self, repo: &Repo, branch: &str) -> Vec<(PathBuf, String)> {
        let mut places = vec![repo.checkout.clone()];
        let workspaces = self.world.home().join("workspaces");
        for identity in std::fs::read_dir(&workspaces)
            .expect("the workspaces")
            .flatten()
        {
            if !identity
                .file_name()
                .to_string_lossy()
                .starts_with(&format!("github.com-acme-corp-{}-", repo.name))
            {
                continue;
            }
            let Ok(runs) = std::fs::read_dir(identity.path().join("runs")) else {
                continue;
            };
            for run in runs.flatten() {
                places.push(run.path().join("clone"));
            }
        }
        places.push(repo.origin.clone());
        places
            .into_iter()
            .filter_map(|place| tip(&self.world, &place, branch).map(|tip| (place, tip)))
            .collect()
    }

    /// The automatic pass an engine's idle maintenance runs, over every identity.
    fn pass(&self) -> Vec<Value> {
        let (code, report) = verb(&self.world, &["retire-finished"]);
        assert_eq!(code, 0, "{report}");
        report["examined"].as_array().expect("entries").clone()
    }

    /// `onevcs sweep`, whose `finished-branches` family runs the same pass.
    fn sweep(&self) -> Vec<Value> {
        let output = self
            .world
            .onevcs()
            .args(["sweep", "--min-age-hours", "0", "--format", "json"])
            .output()
            .expect("the binary runs");
        let report: Value = serde_json::from_slice(&output.stdout).unwrap_or_else(|failure| {
            panic!(
                "`onevcs sweep` wrote no JSON ({failure}): {}",
                String::from_utf8_lossy(&output.stderr)
            )
        });
        report["finished_branches"]["examined"]
            .as_array()
            .unwrap_or_else(|| panic!("the sweep ran the pass: {report}"))
            .clone()
    }

    /// Every change request URL the host was asked about with `gh pr view`, since the
    /// ledger held `from` calls.
    fn viewed_since(&self, from: usize) -> BTreeSet<String> {
        self.world.ledger()[from..]
            .iter()
            .filter(|call| call["method"] == "pr view")
            .flat_map(|call| {
                call["changes"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|url| url.as_str().map(str::to_owned))
            })
            .collect()
    }

    /// The state and closed marker the host holds for `repo`'s change request `number`.
    fn held(&self, repo: &Repo, number: usize) -> (String, bool) {
        let state = self.world.host_state(Some(&repo.slug()));
        let record = std::fs::read_to_string(state.join(format!("pr-{number}.env")))
            .unwrap_or_else(|failure| panic!("{} holds #{number}: {failure}", repo.slug()));
        let pr_state = record
            .lines()
            .find_map(|line| line.strip_prefix("PR_STATE="))
            .map(|value| value.trim_matches('\'').to_owned())
            .unwrap_or_default();
        (pr_state, state.join(format!("closed-{number}")).exists())
    }

    /// The `status --json` report of one session's work.
    fn status(&self, reference: &str) -> Value {
        let output = self
            .world
            .onevcs()
            .args(["status", reference, "--json"])
            .output()
            .expect("the binary runs");
        assert!(
            output.status.success(),
            "`onevcs status {reference}` failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).expect("a status report")
    }
}

/// Where `place` has `branch`, or nothing where it has no such branch.
fn tip(world: &World, place: &Path, branch: &str) -> Option<String> {
    if !place.exists() {
        return None;
    }
    let listed = world.git(
        place,
        &[
            "for-each-ref",
            "--format=%(objectname)",
            &format!("refs/heads/{branch}"),
        ],
    );
    let listed = listed.trim();
    (!listed.is_empty()).then(|| listed.to_owned())
}

/// The examined entry for `repo`'s `branch`.
fn entry<'a>(examined: &'a [Value], repo: &Repo, branch: &str) -> &'a Value {
    examined
        .iter()
        .find(|entry| entry["identity"] == repo.key() && entry["branch"] == branch)
        .unwrap_or_else(|| panic!("{} {branch} was examined: {examined:#?}", repo.key()))
}

/// Every `change-merged` this host's streams hold.
fn landings(world: &World) -> Vec<Value> {
    events(world, "change-merged")
}

#[test]
fn two_repositories_publishing_one_branch_name_each_keep_their_own_open_change_request() {
    let fleet = Fleet::new(&["alpha", "beta"]);
    let (alpha, beta) = (fleet.repo("alpha"), fleet.repo("beta"));
    // Each repository merged a change request long ago under the number the other's new
    // one is about to take: alpha #2 and beta #1.
    fleet.merged_long_ago(alpha, 2);
    fleet.merged_long_ago(beta, 1);
    for repo in [alpha, beta] {
        fleet.worked(repo, BRANCH, &format!("{}.txt", repo.name));
        fleet.publish(repo, BRANCH);
    }
    // The premise: one shared stream, each repository's own change request opened in it
    // — alpha #1 and beta #2 — and each still open on its host.
    let opened: Vec<String> = fleet
        .world
        .events_of(STREAM, "change-opened")
        .iter()
        .map(|event| event["payload"]["url"].as_str().expect("a URL").to_owned())
        .collect();
    assert_eq!(opened, [alpha.url(1), beta.url(2)]);
    // Each run that continues the branch closes again, and each close asks for its own
    // retirement.
    let tokens: Vec<String> = [alpha, beta]
        .iter()
        .map(|repo| fleet.continued(repo, BRANCH))
        .collect();
    let before: Vec<Vec<(PathBuf, String)>> = [alpha, beta]
        .iter()
        .map(|repo| fleet.copies(repo, BRANCH))
        .collect();
    for (repo, copies) in [alpha, beta].iter().zip(&before) {
        let places: Vec<&PathBuf> = copies.iter().map(|(place, _)| place).collect();
        assert!(
            places.contains(&&repo.checkout)
                && places.contains(&&repo.origin)
                && places.iter().any(|place| place.ends_with("clone")),
            "the premise: {} holds the branch in its checkout, a run clone and its origin: \
             {copies:?}",
            repo.name
        );
    }
    let asked = fleet.world.ledger().len();

    let pass = fleet.pass();
    let swept = fleet.sweep();
    for examined in [&pass, &swept] {
        for repo in [alpha, beta] {
            let kept = entry(examined, repo, BRANCH);
            assert_eq!(kept["class"], "keep", "{kept}");
            assert_eq!(kept["reason"], "open-change-request", "{kept}");
            assert_eq!(kept["outcome"], "kept", "{kept}");
        }
    }

    // Every copy is where it was, at the commit it was at.
    for (repo, copies) in [alpha, beta].iter().zip(&before) {
        assert_eq!(&fleet.copies(repo, BRANCH), copies, "{}", repo.name);
    }
    // Each repository was asked about its own change request and nothing else: never
    // alpha's #2 or beta's #1, the numbers the other repository's change request took.
    let viewed = fleet.viewed_since(asked);
    assert!(
        viewed.is_subset(&[alpha.url(1), beta.url(2)].into_iter().collect()),
        "{viewed:?}"
    );
    assert!(!viewed.is_empty(), "the host was asked about each one");
    assert_eq!(fleet.held(alpha, 1), ("OPEN".to_owned(), false));
    assert_eq!(fleet.held(beta, 2), ("OPEN".to_owned(), false));
    assert!(
        fleet
            .world
            .host_calls()
            .iter()
            .all(|call| !call.starts_with("pr close") && !call.starts_with("pr merge")),
        "nothing closed or merged a change request"
    );
    assert!(events(&fleet.world, "branch-retired").is_empty());
    assert!(
        landings(&fleet.world).is_empty(),
        "no landing was recorded for either repository"
    );
    // …and each repository reads its own change request out of the one shared stream.
    for (repo, (token, own)) in [alpha, beta]
        .iter()
        .zip(tokens.iter().zip([alpha.url(1), beta.url(2)]))
    {
        let report = fleet.status(token);
        assert_eq!(report["identity"]["key"], repo.key(), "{report}");
        assert_eq!(report["publication"]["change_url"], own, "{report}");
        assert_ne!(report["publication"]["landed"]["state"], "yes", "{report}");
    }
}

#[test]
fn every_event_publish_branch_writes_carries_the_identity_it_published_for() {
    let fleet = Fleet::new(&["alpha", "beta"]);
    for repo in [fleet.repo("alpha"), fleet.repo("beta")] {
        fleet.worked(repo, BRANCH, &format!("{}.txt", repo.name));
        fleet.publish(repo, BRANCH);
    }
    // One stream, two repositories' events in it, each labelled with its own: every
    // event the first publication wrote is alpha's, and every one after it beta's.
    let written = fleet.world.events(STREAM);
    assert!(!written.is_empty());
    let mut labelled: Vec<&str> = written
        .iter()
        .map(|event| {
            event["labels"]["identity"]
                .as_str()
                .unwrap_or_else(|| panic!("an event that names no identity: {event}"))
        })
        .collect();
    labelled.dedup();
    assert_eq!(
        labelled,
        ["github.com/acme-corp/alpha", "github.com/acme-corp/beta"]
    );
    for event in fleet.world.events_of(STREAM, "change-opened") {
        let identity = event["labels"]["identity"].as_str().expect("an identity");
        let url = event["payload"]["url"].as_str().expect("a URL");
        assert!(
            url.starts_with(&format!("https://{identity}/pull/")),
            "{identity} opened {url}"
        );
    }
}

#[test]
fn a_branch_whose_own_change_request_merged_at_a_head_carrying_it_is_retired_on_that_change_request(
) {
    let fleet = Fleet::new(&["alpha", "beta"]);
    let (alpha, beta) = (fleet.repo("alpha"), fleet.repo("beta"));
    // Beta merged a change request #1 long ago, and alpha's change request is #1 too.
    fleet.merged_long_ago(beta, 1);
    fleet.worked(alpha, BRANCH, "alpha.txt");
    fleet.publish(alpha, BRANCH);
    let head = tip(&fleet.world, &alpha.origin, BRANCH).expect("the published head");
    fleet.merges(alpha, 1, BRANCH);

    let pass = fleet.pass();
    let retired = entry(&pass, alpha, BRANCH);
    assert_eq!(retired["class"], "retirable", "{retired}");
    assert_eq!(retired["outcome"], "retired", "{retired}");
    assert_eq!(
        retired["proof"],
        json!({"kind": "merged-change-request", "change_url": alpha.url(1), "head": head}),
        "{retired}"
    );
    assert!(fleet.copies(alpha, BRANCH).is_empty(), "every copy is gone");
    // The landing it took up is recorded as the host reported it: alpha's own change
    // request, at the head that merged.
    let landed = landings(&fleet.world);
    assert_eq!(landed.len(), 1, "{landed:?}");
    assert_eq!(landed[0]["labels"]["identity"], alpha.key());
    assert_eq!(landed[0]["payload"]["url"], alpha.url(1));
    assert_eq!(landed[0]["payload"]["head"], head.as_str());
    // Beta's merge of its own #1 was never asked about on alpha's behalf.
    assert!(!fleet.viewed_since(0).contains(&beta.url(1)));
}

#[test]
fn a_recorded_landing_whose_merged_head_does_not_carry_the_branch_does_not_retire_it() {
    let fleet = Fleet::new(&["alpha"]);
    let alpha = fleet.repo("alpha");
    fleet.worked(alpha, BRANCH, "alpha.txt");
    fleet.publish(alpha, BRANCH);
    let merged_head = tip(&fleet.world, &alpha.origin, BRANCH).expect("the published head");
    fleet.merges(alpha, 1, BRANCH);
    // A pass takes the merge up while somebody has the branch checked out, which keeps
    // it: the landing is on the record, from the host's own report, at that head.
    fleet
        .world
        .git(&alpha.checkout, &["checkout", "-q", BRANCH]);
    let held = fleet.pass();
    assert_eq!(entry(&held, alpha, BRANCH)["reason"], "checked-out");
    fleet
        .world
        .git(&alpha.checkout, &["checkout", "-q", "main"]);
    let recorded = landings(&fleet.world);
    assert_eq!(recorded.len(), 1, "the premise: {recorded:?}");
    assert_eq!(recorded[0]["labels"]["identity"], alpha.key());
    assert_eq!(recorded[0]["payload"]["head"], merged_head.as_str());

    // Then the branch goes on: content the merge never saw, pushed after that head.
    fleet.more_work(alpha, BRANCH, "later.txt");
    let before = fleet.copies(alpha, BRANCH);
    for examined in [fleet.pass(), fleet.sweep()] {
        let kept = entry(&examined, alpha, BRANCH);
        assert_eq!(kept["class"], "keep", "{kept}");
        assert_eq!(kept["reason"], "unmerged-unique-commits", "{kept}");
        assert_eq!(kept["differing_paths"], json!(["later.txt"]), "{kept}");
        assert_eq!(kept["outcome"], "kept", "{kept}");
    }
    assert_eq!(fleet.copies(alpha, BRANCH), before);
    assert!(events(&fleet.world, "branch-retired").is_empty());
    assert_eq!(
        landings(&fleet.world).len(),
        1,
        "no second landing for a head that does not carry it"
    );
}

#[test]
fn a_merge_whose_head_does_not_carry_the_branch_keeps_it_and_records_no_landing() {
    let fleet = Fleet::new(&["alpha"]);
    let alpha = fleet.repo("alpha");
    fleet.worked(alpha, BRANCH, "alpha.txt");
    fleet.publish(alpha, BRANCH);
    fleet.merges(alpha, 1, BRANCH);
    fleet.more_work(alpha, BRANCH, "later.txt");
    let before = fleet.copies(alpha, BRANCH);
    assert!(
        before.len() >= 3,
        "the premise: checkout, run clone and origin: {before:?}"
    );

    for examined in [fleet.pass(), fleet.sweep()] {
        let kept = entry(&examined, alpha, BRANCH);
        assert_eq!(kept["class"], "keep", "{kept}");
        assert_eq!(kept["reason"], "unmerged-unique-commits", "{kept}");
        assert_eq!(kept["outcome"], "kept", "{kept}");
    }
    // The host was asked, said merged, and named a head the branch has gone past.
    assert!(fleet.viewed_since(0).contains(&alpha.url(1)));
    assert_eq!(fleet.copies(alpha, BRANCH), before);
    assert!(events(&fleet.world, "branch-retired").is_empty());
    assert!(
        landings(&fleet.world).is_empty(),
        "no stream records a landing of a head that does not carry the branch"
    );
}

#[test]
fn a_change_request_closed_without_merging_keeps_its_branch_as_closed_change_request() {
    let fleet = Fleet::new(&["alpha"]);
    let alpha = fleet.repo("alpha");
    fleet.worked(alpha, BRANCH, "alpha.txt");
    fleet.publish(alpha, BRANCH);
    fleet.world.close_change_request_in(&alpha.slug(), 1);
    let before = fleet.copies(alpha, BRANCH);

    for examined in [fleet.pass(), fleet.sweep()] {
        let kept = entry(&examined, alpha, BRANCH);
        assert_eq!(kept["class"], "keep", "{kept}");
        assert_eq!(kept["reason"], "closed-change-request", "{kept}");
        assert_eq!(kept["outcome"], "kept", "{kept}");
    }
    let text = fleet
        .world
        .onevcs()
        .args(["retire-finished", "--dry-run"])
        .output()
        .expect("the binary runs");
    assert!(
        String::from_utf8_lossy(&text.stdout).contains("keep / closed-change-request"),
        "the text rendering spells the reason: {}",
        String::from_utf8_lossy(&text.stdout)
    );
    assert_eq!(fleet.copies(alpha, BRANCH), before);
    assert!(events(&fleet.world, "branch-retired").is_empty());
}

/// One line of a stream as a build before the identity label wrote it: the session
/// label only.
fn legacy_line(token: &str, seq: usize, kind: &str, phase: &str, payload: Value) -> String {
    json!({
        "v": 1,
        "ts": format!("2026-10-12T11:{:02}:{:02}.000Z", seq / 60, seq % 60),
        "stream": token,
        "seq": seq,
        "source": "vcs",
        "kind": kind,
        "phase": phase,
        "labels": {"session": token},
        "payload": payload,
        "artifacts": [],
    })
    .to_string()
}

/// Append lines to a stream, as the build that wrote them left them.
fn append_legacy(world: &World, token: &str, lines: &[String]) {
    let path = world.home().join("streams").join(format!("{token}.ndjson"));
    std::fs::create_dir_all(path.parent().expect("a streams directory")).expect("streams");
    let mut text = std::fs::read_to_string(&path).unwrap_or_default();
    for line in lines {
        text.push_str(line);
        text.push('\n');
    }
    // llmlint: ignore[tests_mirror_real_usage] current verbs cannot produce these legacy
    // or misattributed foreign-URL events; import them to exercise real record readers.
    std::fs::write(&path, text).expect("the legacy stream");
}

#[test]
fn a_base_commit_naming_the_change_request_proves_nothing_and_the_host_keeps_the_branch() {
    let fleet = Fleet::new(&["alpha"]);
    let alpha = fleet.repo("alpha");
    let other = "nick/dev-other";
    for branch in [BRANCH, other] {
        fleet.worked(alpha, branch, &format!("{}.txt", branch.replace('/', "-")));
        fleet.publish(alpha, branch);
    }
    // #1 stays open and #2 is closed without merging — and the base carries each one's
    // content anyway, under the squash subject GitHub writes, `(#1)` and `(#2)`: as if
    // somebody landed the same work by hand, quoting the number.
    fleet.world.close_change_request_in(&alpha.slug(), 2);
    let work = fleet.world.clone_of(&alpha.origin, "by-hand");
    for (number, branch) in [(1, BRANCH), (2, other)] {
        fleet.world.git(&work, &["fetch", "-q", "origin", branch]);
        fleet
            .world
            .git(&work, &["merge", "-q", "--squash", "FETCH_HEAD"]);
        fleet.world.git(
            &work,
            &["commit", "-q", "-m", &format!("feat: {branch} (#{number})")],
        );
        let quoted = fleet
            .world
            .git(&work, &["rev-parse", "HEAD"])
            .trim()
            .to_owned();
        // …and a landing of the shape every build before the reported head wrote, naming
        // the change request and that commit, with no head.
        let token = format!("publish-branch-{}", branch.replace('/', "-"));
        append_legacy(
            &fleet.world,
            &token,
            &[legacy_line(
                &token,
                500 + number,
                "change-merged",
                "review",
                json!({"url": alpha.url(number), "sha": quoted,
                       "landed_at": "2026-10-12T11:28:05.000Z", "landing": quoted}),
            )],
        );
    }
    fleet.world.git(&work, &["push", "-q", "origin", "main"]);
    let before: Vec<_> = [BRANCH, other]
        .iter()
        .map(|branch| fleet.copies(alpha, branch))
        .collect();

    for examined in [fleet.pass(), fleet.sweep()] {
        for (branch, reason) in [
            (BRANCH, "open-change-request"),
            (other, "closed-change-request"),
        ] {
            let kept = entry(&examined, alpha, branch);
            assert_eq!(kept["class"], "keep", "{kept}");
            assert_eq!(kept["reason"], reason, "{kept}");
            assert_eq!(kept["outcome"], "kept", "{kept}");
        }
    }
    for (branch, copies) in [BRANCH, other].iter().zip(&before) {
        assert_eq!(&fleet.copies(alpha, branch), copies, "{branch}");
    }
    assert!(events(&fleet.world, "branch-retired").is_empty());
    // The host was asked about both, rather than answered by the base's history.
    let viewed = fleet.viewed_since(0);
    assert!(viewed.contains(&alpha.url(1)) && viewed.contains(&alpha.url(2)));
}

/// The legacy shape this host holds, committed: one shared `publish-branch-<branch>`
/// stream whose events carry no identity — alpha's, beta's and gamma's publications of
/// the one branch name, a landing naming gamma's change request, a landing with no
/// reported head naming alpha's own change request at a commit alpha never had, and a
/// merge naming no change request — and alpha's releases stream holding a release
/// observed against gamma's landing.
const LEGACY: &str = "tests/fixtures/legacy-shared-stream";
/// The commit gamma's change request merged at, which the legacy stream records.
const FOREIGN_LANDING: &str = "e8552f4ab332a18ca0b8969f392a64d542f225fb";
/// The commit the legacy stream records alpha's own change request landing at, which no
/// repository here has.
const UNHAD_LANDING: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";

/// Copy the committed legacy streams into this world's state root, as a build before
/// the identity label left them.
fn install_legacy(world: &World) {
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(LEGACY);
    let streams = world.home().join("streams");
    std::fs::create_dir_all(&streams).expect("a streams directory");
    for file in std::fs::read_dir(&source)
        .expect("the legacy fixture")
        .flatten()
    {
        // llmlint: ignore[tests_mirror_real_usage] current verbs cannot write this legacy
        // shape; copy the committed fixture to exercise the real binary's readers.
        std::fs::copy(file.path(), streams.join(file.file_name())).expect("a legacy stream");
    }
}

/// A human-step release target for each repository, so `release status` has a target
/// to answer about.
fn release_targets(fleet: &Fleet) {
    let mut document = String::from("version: 1\ndefault:\n  adoption: fast\nrepositories:\n");
    for repo in &fleet.repos {
        document.push_str(&format!(
            "  - match: {{host: github.com, owner: acme-corp, name: {}}}\n    adoption: \
             published\n    default_target: container\n    targets:\n      - name: \
             container\n        style: human-step\n        action: \"Push the image.\"\n",
            repo.name
        ));
    }
    std::fs::write(fleet.world.home().join("releases.yml"), document).expect("release targets");
}

/// Put the branch on `repo`'s origin and have the host hold `number` open from it, as
/// a publication by an earlier build left both.
fn opened_on_the_host(fleet: &Fleet, repo: &Repo, number: usize) {
    fleet
        .world
        .git(&repo.checkout, &["push", "-q", "origin", BRANCH]);
    let head = tip(&fleet.world, &repo.origin, BRANCH).expect("the pushed head");
    fleet.world.host_change_request_in(
        &repo.slug(),
        number,
        &[
            ("PR_NUMBER", &number.to_string()),
            ("PR_URL", &repo.url(number)),
            ("PR_STATE", "OPEN"),
            ("PR_HEAD", BRANCH),
            ("PR_BASE", "main"),
            ("PR_HEAD_SHA", &head),
            ("PR_MERGE_COMMIT", ""),
        ],
    );
}

/// What `release status` answers for one piece of work's container target.
fn release_state(fleet: &Fleet, reference: &str) -> Value {
    let output = fleet
        .world
        .onevcs()
        .args([
            "release",
            "status",
            reference,
            "--target",
            "container",
            "--json",
        ])
        .output()
        .expect("the binary runs");
    serde_json::from_slice(&output.stdout).unwrap_or_else(|failure| {
        panic!(
            "`release status {reference}` wrote no JSON ({failure}): {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

/// The `recoverable --all --json` row of `repo`'s branch.
fn recoverable_row(fleet: &Fleet, repo: &Repo, branch: &str) -> Value {
    let output = fleet
        .world
        .onevcs()
        .args(["recoverable", "--all", "--json", "--repo"])
        .arg(&repo.checkout)
        .output()
        .expect("the binary runs");
    let rows: Vec<Value> = serde_json::from_slice(&output.stdout).unwrap_or_else(|failure| {
        panic!(
            "`recoverable` wrote no JSON ({failure}): {}",
            String::from_utf8_lossy(&output.stderr)
        )
    });
    rows.into_iter()
        .find(|row| row["branch"]["branch"] == branch)
        .unwrap_or_else(|| panic!("{} lists {branch}", repo.name))
}

#[test]
fn a_legacy_shared_stream_lends_no_repository_another_ones_change_request_or_landing() {
    let fleet = Fleet::new(&["alpha", "beta"]);
    let (alpha, beta) = (fleet.repo("alpha"), fleet.repo("beta"));
    release_targets(&fleet);
    fleet.merged_long_ago(alpha, 2);
    fleet.merged_long_ago(beta, 1);
    let tokens: Vec<String> = [alpha, beta]
        .iter()
        .map(|repo| fleet.worked(repo, BRANCH, &format!("{}.txt", repo.name)))
        .collect();
    opened_on_the_host(&fleet, alpha, 1);
    opened_on_the_host(&fleet, beta, 2);
    install_legacy(&fleet.world);
    let before: Vec<_> = [alpha, beta]
        .iter()
        .map(|repo| fleet.copies(repo, BRANCH))
        .collect();

    for examined in [fleet.pass(), fleet.sweep()] {
        for repo in [alpha, beta] {
            let kept = entry(&examined, repo, BRANCH);
            assert_eq!(kept["class"], "keep", "{kept}");
            assert_eq!(kept["reason"], "open-change-request", "{kept}");
            assert_eq!(kept["outcome"], "kept", "{kept}");
        }
    }
    for (repo, copies) in [alpha, beta].iter().zip(&before) {
        assert_eq!(&fleet.copies(repo, BRANCH), copies, "{}", repo.name);
    }
    assert!(events(&fleet.world, "branch-retired").is_empty());
    let viewed = fleet.viewed_since(0);
    assert!(
        viewed.is_subset(&[alpha.url(1), beta.url(2)].into_iter().collect()),
        "only each repository's own change request is asked about: {viewed:?}"
    );
    assert_eq!(
        landings(&fleet.world).len(),
        2,
        "nothing beyond the two landings the legacy stream already held"
    );

    // Each repository reads its own change request out of the shared stream, and
    // neither the foreign landing nor alpha's unverified one as its landing — in
    // `status`, in `recoverable`, and in release correlation.
    for (repo, (token, own)) in [alpha, beta]
        .iter()
        .zip(tokens.iter().zip([alpha.url(1), beta.url(2)]))
    {
        let report = fleet.status(token);
        assert_eq!(report["publication"]["change_url"], own, "{report}");
        assert_eq!(report["publication"]["landed"]["state"], "no", "{report}");
        let row = recoverable_row(&fleet, repo, BRANCH);
        assert_eq!(row["branch"]["change_url"], own, "{row}");
        assert_eq!(row["landed"]["state"], "no", "{row}");
        let released = release_state(&fleet, token);
        assert_eq!(released["state"], "not-landed", "{released}");
        for document in [&report, &row, &released] {
            let text = document.to_string();
            assert!(
                !text.contains(FOREIGN_LANDING) && !text.contains(UNHAD_LANDING),
                "no landing of the legacy stream is anybody's here: {text}"
            );
        }
    }
}

#[test]
fn a_landing_recorded_before_the_head_was_still_reads_landed_where_its_commit_is_on_its_base() {
    let fleet = Fleet::new(&["alpha"]);
    let alpha = fleet.repo("alpha");
    release_targets(&fleet);
    let token = fleet.worked(alpha, BRANCH, "alpha.txt");
    opened_on_the_host(&fleet, alpha, 1);
    let merged = fleet.merges(alpha, 1, BRANCH);
    // A genuine landing as every build before the reported head recorded it: alpha's own
    // change request, its squash commit, and no head.
    append_legacy(
        &fleet.world,
        STREAM,
        &[
            legacy_line(
                STREAM,
                1,
                "change-opened",
                "review",
                json!({"url": alpha.url(1), "host": "github", "id": "1", "base": "main"}),
            ),
            legacy_line(
                STREAM,
                2,
                "change-merged",
                "review",
                json!({"url": alpha.url(1), "sha": merged,
                       "landed_at": "2026-10-12T11:28:05.000Z", "landing": merged}),
            ),
        ],
    );
    fleet
        .world
        .onevcs()
        .args(["sync"])
        .current_dir(&alpha.checkout)
        .assert()
        .success();

    let report = fleet.status(&token);
    assert_eq!(report["publication"]["landed"]["state"], "yes", "{report}");
    assert_eq!(
        report["publication"]["landed"]["evidence"],
        json!({"tier": "recorded-landing", "commit": merged}),
        "{report}"
    );
    let row = recoverable_row(&fleet, alpha, BRANCH);
    assert_eq!(row["landed"]["state"], "yes", "{row}");
    assert_eq!(
        row["landed"]["evidence"]["commit"],
        merged.as_str(),
        "{row}"
    );
    let released = release_state(&fleet, &token);
    assert_eq!(
        released["state"], "awaiting-human-step",
        "a landed change waits on its release: {released}"
    );
}

#[test]
fn unlabelled_pushes_gate_runs_and_merges_naming_no_change_request_prove_nothing_for_anyone() {
    let fleet = Fleet::new(&["alpha"]);
    let alpha = fleet.repo("alpha");
    let token = fleet.worked(alpha, BRANCH, "alpha.txt");
    fleet
        .world
        .git(&alpha.checkout, &["push", "-q", "origin", BRANCH]);
    let head = tip(&fleet.world, &alpha.origin, BRANCH).expect("the pushed head");
    let base = tip(&fleet.world, &alpha.origin, "main").expect("the base");
    // A publication's housekeeping as a build before the label wrote it — a fetch, the
    // push of this very branch at its tip, the gate that ran on it — and a merge on the
    // base, none of them naming a change request or anybody.
    append_legacy(
        &fleet.world,
        STREAM,
        &[
            legacy_line(
                STREAM,
                1,
                "fetch",
                "development",
                json!({"remote": "origin", "checkout": "/somewhere/clone"}),
            ),
            legacy_line(
                STREAM,
                2,
                "push",
                "development",
                json!({"branch": BRANCH, "remote": "origin", "accepted": true,
                       "output": "", "head": head}),
            ),
            legacy_line(
                STREAM,
                3,
                "gate-run",
                "integrate",
                json!({"gate": "pre-push", "attempt": 1,
                       "started_at": "2026-10-12T11:00:00.000Z",
                       "ended_at": "2026-10-12T11:00:01.000Z", "seconds": 1.0,
                       "verdict": "passed", "checks": []}),
            ),
            legacy_line(
                STREAM,
                4,
                "merge-completed",
                "integrate",
                json!({"identity": alpha.key(), "sha": base,
                       "landed_at": "2026-10-12T11:00:02.000Z", "landing": base}),
            ),
        ],
    );
    let before = fleet.copies(alpha, BRANCH);

    let report = fleet.status(&token);
    assert_eq!(
        report["publication"]["landed"]["state"], "no",
        "a merge nobody's is no landing of this branch: {report}"
    );
    assert!(report["publication"]["change_url"].is_null(), "{report}");
    let kept = entry(&fleet.pass(), alpha, BRANCH).clone();
    assert_eq!(kept["reason"], "unmerged-unique-commits", "{kept}");
    assert_eq!(kept["outcome"], "kept", "{kept}");
    assert_eq!(fleet.copies(alpha, BRANCH), before);
}

#[test]
fn recover_and_preserve_label_every_event_with_the_identity_they_wrote_for() {
    let fixture = crate::lifecycle::Fixture::local("{publication: local-direct, approvals: none}");
    let world = &fixture.world;
    let key = fixture
        .origin
        .to_string_lossy()
        .trim_end_matches(".git")
        .to_owned();
    // `recover` takes a branch a step left half done: committed work, and work left
    // uncommitted that the adoption commits behind the incomplete-step marker.
    world.install_pre_push(&fixture.checkout, "exit 0");
    let (token, worktree) = fixture.open(&["--branch", "feature/recovered"]);
    world.commit_file(&worktree, "one.txt", "one\n", "feat: the first half");
    std::fs::write(worktree.join("half.txt"), "half\n").expect("uncommitted work");
    for stage in [["session", "adopt"], ["session", "close"]] {
        world.onevcs().args(stage).arg(&token).assert().success();
    }
    world
        .onevcs()
        .args(["recover", "feature/recovered", "--repo"])
        .arg(&fixture.checkout)
        .assert()
        .success();
    // `preserve` takes a branch no session names, under a stream of its own.
    world.git(&fixture.checkout, &["checkout", "-q", "-b", "feature/kept"]);
    world.commit_file(&fixture.checkout, "kept.txt", "kept\n", "feat: kept work");
    world.git(&fixture.checkout, &["checkout", "-q", "main"]);
    world
        .onevcs()
        .args(["preserve", "feature/kept", "--repo"])
        .arg(&fixture.checkout)
        .assert()
        .success();

    for stream in ["recover-feature-recovered", "preserve-feature-kept"] {
        let written = world.events(stream);
        assert!(!written.is_empty(), "{stream} recorded something");
        for event in &written {
            assert_eq!(
                event["labels"]["identity"],
                key.as_str(),
                "{stream}: {event}"
            );
        }
    }
}

#[test]
fn no_verdict_or_stream_index_an_earlier_build_wrote_is_served() {
    let fleet = Fleet::new(&["alpha"]);
    let alpha = fleet.repo("alpha");
    let token = fleet.worked(alpha, BRANCH, "alpha.txt");
    fleet.publish(alpha, BRANCH);
    let rehearsed = fleet
        .world
        .onevcs()
        .args(["retire-finished", "--dry-run"])
        .output();
    assert!(rehearsed.expect("the binary runs").status.success());

    // A verdict as a build before this one recorded it — format 1, the base's history in
    // place of whether the host was consulted — saying the branch is retirable under
    // exactly the key this pass reads.
    // llmlint: ignore-block[tests_mirror_real_usage] no verb of this build writes a format-1
    // record; the build before it did, into the state root this one shares, and the real
    // binary is what reads it.
    let verdicts = fleet.world.home().join("verdicts");
    let (path, mut record) = std::fs::read_dir(&verdicts)
        .expect("the pass recorded verdicts")
        .flatten()
        .map(|file| {
            let text = std::fs::read_to_string(file.path()).expect("a record");
            (
                file.path(),
                serde_json::from_str::<Value>(&text).expect("JSON"),
            )
        })
        .find(|(_, record)| record["key"]["branch"] == BRANCH)
        .expect("the branch's verdict");
    assert_eq!(
        record["verdict"]["retirement"]["reason"],
        "open-change-request"
    );
    let base_tip = record["key"]["base_tip"].clone();
    record["format"] = json!(1);
    let verdict = record["verdict"].as_object_mut().expect("a verdict");
    verdict.remove("consulted");
    verdict.insert("history".to_owned(), Value::Null);
    verdict.insert("reached".to_owned(), json!("concluded"));
    verdict.insert(
        "host".to_owned(),
        json!({"merged": "not-asked", "open": "not-asked"}),
    );
    let retirement = verdict["retirement"].as_object_mut().expect("a retirement");
    retirement.insert("class".to_owned(), json!("retirable"));
    retirement.insert("reason".to_owned(), Value::Null);
    retirement.insert(
        "proof".to_owned(),
        json!({"kind": "content-identical", "base_commit": base_tip}),
    );
    retirement.insert("differing_paths".to_owned(), json!([]));
    std::fs::write(&path, format!("{record:#}\n")).expect("an earlier build's record");
    // llmlint: ignore-end[tests_mirror_real_usage]

    let derived = fleet.pass();
    let kept = entry(&derived, alpha, BRANCH);
    assert_eq!(kept["derivation"], "derived", "{kept}");
    assert_eq!(kept["reason"], "open-change-request", "{kept}");
    assert_eq!(kept["outcome"], "kept", "{kept}");
    assert!(tip(&fleet.world, &alpha.origin, BRANCH).is_some());

    // The stream index under `cache/recoverable/v1/`, as that build wrote it: a lookup
    // standing for the streams directory as it is, and a shard naming none of this
    // identity's branches. Served, it would read no stream about the branch.
    let cache = fleet.world.home().join("cache/recoverable/v1");
    let recoverable = || {
        fleet
            .world
            .onevcs()
            .args(["recoverable", "--json", "--session", &token])
            .assert()
            .success();
    };
    // A directory that moved within the filesystem's tick does not stand for its listing,
    // so the read is taken once it has settled.
    std::thread::sleep(std::time::Duration::from_secs(3));
    recoverable();
    let lookup_path = cache.join("streams-index.json");
    let documents = |path: &Path| -> Value {
        let text = std::fs::read_to_string(path).expect("an index document");
        let (_, body) = text.split_once('\n').expect("a digest line");
        serde_json::from_str(body).expect("JSON")
    };
    let digested = |document: &Value| -> (String, String) {
        use sha2::{Digest, Sha256};
        let body = document.to_string();
        (format!("{:x}", Sha256::digest(body.as_bytes())), body)
    };
    // llmlint: ignore-block[tests_mirror_real_usage] the documents are what an earlier
    // build left under the state root this one shares; no verb of this build writes one.
    let shard_path = std::fs::read_dir(cache.join("streams-index"))
        .expect("the read wrote a shard")
        .flatten()
        .map(|file| file.path())
        .find(|path| documents(path)["identity"] == alpha.key())
        .expect("alpha's shard");
    let mut shard = documents(&shard_path);
    assert_eq!(shard["version"], 4, "the premise: this build's shard");
    shard["version"] = json!(3);
    shard["branches"] = json!({});
    let (shard_digest, shard_body) = digested(&shard);
    std::fs::write(&shard_path, format!("{shard_digest}\n{shard_body}")).expect("a shard");
    let mut lookup = documents(&lookup_path);
    assert!(
        !lookup["listed"].is_null(),
        "the premise: the lookup stands for the directory"
    );
    lookup["version"] = json!(3);
    lookup["shards"][alpha.key()] = json!(shard_digest);
    let (lookup_digest, lookup_body) = digested(&lookup);
    std::fs::write(&lookup_path, format!("{lookup_digest}\n{lookup_body}")).expect("a lookup");
    // llmlint: ignore-end[tests_mirror_real_usage]
    recoverable();
    let relisted = documents(&shard_path);
    assert_eq!(relisted["version"], 4, "{relisted}");
    assert!(
        relisted["branches"].get(BRANCH).is_some(),
        "an earlier build's index is listed again, not read: {relisted}"
    );
}

#[test]
fn the_multi_repository_host_refuses_unsafe_repository_slugs() {
    let fleet = Fleet::new(&["alpha"]);
    let alpha = fleet.repo("alpha");
    fleet.worked(alpha, BRANCH, "alpha.txt");
    fleet.publish(alpha, BRANCH);
    let view = |slug: &str| {
        // llmlint: ignore[tests_mirror_real_usage] this test verifies the gh double's
        // own argument boundary; malformed slugs cannot be sent through onevcs, whose
        // inputs are already validated. Invoke that boundary as its real caller does.
        std::process::Command::new(fleet.world.path("bin/gh"))
            .env("ONEVCS_FAKE_GH_STATE", fleet.world.path("gh-state"))
            .args(["pr", "view", "1", "--repo", slug, "--json", "state"])
            .output()
            .expect("the host request")
    };
    let valid = view(&alpha.slug());
    assert!(valid.status.success(), "{valid:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&valid.stdout).expect("view JSON")["state"],
        "OPEN"
    );
    for slug in [
        "../alpha",
        "acme-corp/../alpha",
        "/alpha",
        "acme-corp/alpha/extra",
        "acme-corp/missing",
        "acme-corp/alpha\n",
        "",
    ] {
        let refused = view(slug);
        assert!(
            !refused.status.success(),
            "accepted unsafe repository {slug:?}"
        );
        assert!(
            String::from_utf8_lossy(&refused.stderr).contains("invalid --repo"),
            "{refused:?}"
        );
    }
}

#[test]
fn a_labelled_foreign_opening_cannot_hide_an_earlier_own_change_request() {
    let fleet = Fleet::new(&["alpha", "beta"]);
    let alpha = fleet.repo("alpha");
    let beta = fleet.repo("beta");
    let token = fleet.worked(alpha, BRANCH, "alpha.txt");
    fleet.publish(alpha, BRANCH);
    let before = fleet.copies(alpha, BRANCH);
    assert_eq!(
        fleet.status(&token)["publication"]["change_url"],
        alpha.url(1)
    );
    let mut foreign = fleet.world.events_of(STREAM, "change-opened")[0].clone();
    let text = std::fs::read_to_string(
        fleet
            .world
            .home()
            .join("streams")
            .join(format!("{STREAM}.ndjson")),
    )
    .expect("the stream");
    let sequence = text
        .lines()
        .map(|line| {
            serde_json::from_str::<Value>(line).expect("event")["seq"]
                .as_u64()
                .expect("sequence")
        })
        .max()
        .expect("events")
        + 1;
    foreign["seq"] = json!(sequence);
    foreign["payload"]["url"] = json!(beta.url(1));
    append_legacy(&fleet.world, STREAM, &[foreign.to_string()]);
    let status = fleet.status(&token);
    assert_eq!(
        status["publication"]["change_url"],
        alpha.url(1),
        "{status}"
    );
    let row = recoverable_row(&fleet, alpha, BRANCH);
    assert_eq!(row["branch"]["change_url"], alpha.url(1), "{row}");
    let asked = fleet.world.ledger().len();
    for examined in [fleet.pass(), fleet.sweep()] {
        let kept = entry(&examined, alpha, BRANCH);
        assert_eq!(kept["reason"], "open-change-request", "{kept}");
        assert_eq!(kept["outcome"], "kept", "{kept}");
    }
    assert_eq!(
        fleet.viewed_since(asked),
        [alpha.url(1)].into_iter().collect()
    );
    assert_eq!(fleet.copies(alpha, BRANCH), before);
    assert!(events(&fleet.world, "branch-retired").is_empty());
    assert!(landings(&fleet.world).is_empty());
}

/// A fleet whose every repository has one branch, worked in a session that then closed
/// and published by name, its change request left open as a draft. Answers each
/// repository's closed session, in the fleet's order.
fn published_fleet(names: &[&'static str], branch: &str) -> (Fleet, Vec<String>) {
    let fleet = Fleet::new(names);
    let sessions = fleet
        .repos
        .iter()
        .map(|repo| {
            let token = fleet.worked(repo, branch, &format!("{}.txt", repo.name));
            fleet.publish(repo, branch);
            token
        })
        .collect();
    (fleet, sessions)
}

/// The words a pass notes its steps under — every one there is, so a step this suite has
/// no word for fails the journey that meets it rather than passing unread.
const STEPS: [&str; 7] = [
    "records-scanned",
    "turn-taken",
    "turn-releasing",
    "turn-released",
    "host-asked",
    "answer-reused",
    "calls-reported",
];

/// One step a pass noted: the process that took it, its word, the identity it was
/// about where it was about one, and the whole line.
struct Step {
    pid: u64,
    word: String,
    identity: String,
    /// Read only by the journeys that count a pass's own work, which are Linux's: they
    /// tell one pass from another through `/proc`. A field no journey of a platform
    /// reads is dead code there, and this build treats dead code as an error.
    #[cfg(target_os = "linux")]
    line: Value,
}

/// The steps passes noted in `file`, in the order they were noted.
fn steps(file: &Path) -> Vec<Step> {
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .map(|line| {
            let line: Value = serde_json::from_str(line).expect("one JSON step a line");
            let word = line["step"].as_str().expect("a step").to_owned();
            assert!(STEPS.contains(&word.as_str()), "an unknown step: {line}");
            Step {
                pid: line["pid"].as_u64().expect("a pid"),
                identity: line["identity"].as_str().unwrap_or_default().to_owned(),
                word,
                #[cfg(target_os = "linux")]
                line,
            }
        })
        .collect()
}

/// The engine's idle sweep, as it runs it: one `retire_finished` per identity, in one
/// process, each told the branches of that identity its caller is still working on.
///
/// In process because that is the surface the engine links, and the only way to make
/// several passes in one process. Linux only: what is counted is the kernel's own
/// account of every open of each session record.
#[cfg(target_os = "linux")]
#[test]
fn a_host_sweep_reads_each_retained_session_once_not_once_an_identity_and_each_identitys_own_protection_holds(
) {
    use crate::listings::Listings;
    use onevcs::{BranchRef, Providers, RetirePass, Scope};

    const WORK: &str = "feature/landed";
    let (fleet, sessions) = published_fleet(&["alpha", "beta", "gamma"], WORK);
    let world = &fleet.world;
    // Every change request merged on the host after its publication stopped watching:
    // each branch is one the pass would retire.
    for repo in &fleet.repos {
        fleet.merges(repo, 1, WORK);
    }
    // alpha's is one its caller names as still being worked on, and beta's is one a
    // later session has taken up again, with a process working in its worktree. gamma's
    // is nobody's.
    let taken_up = world
        .onevcs()
        .args(["session", "open", "beta", "--branch", WORK, "--pool", "0"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let worker = crate::lifecycle::orphan_working_in(&worktree_of(&taken_up));

    crate::honesty::inhabit(world);
    let noted = world.path("retirement-steps");
    std::env::set_var("ONEVCS_RETIREMENT_DIAGNOSTICS", &noted);
    // A record written this instant is read again rather than remembered, so the sweep
    // starts once every record has stood for the two seconds that takes.
    std::thread::sleep(std::time::Duration::from_millis(2200));
    let records: Vec<Listings> = sessions
        .iter()
        .map(|token| Listings::opens_of(&world.home().join(format!("sessions/{token}.json"))))
        .collect();

    let before = world.host_calls().len();
    let mut opens: Vec<Vec<usize>> = Vec::new();
    let mut examined: Vec<Value> = Vec::new();
    for repo in &fleet.repos {
        let exclude = match repo.name {
            "alpha" => vec![BranchRef {
                identity: repo.key(),
                branch: WORK.to_owned(),
            }],
            _ => Vec::new(),
        };
        let report = onevcs::retire_finished(
            &Providers::real(),
            &RetirePass {
                scope: Scope::Repo(repo.key()),
                exclude,
                dry_run: false,
            },
        )
        .expect("the identity's pass");
        let entry = report
            .examined
            .iter()
            .map(|entry| serde_json::to_value(entry).expect("an entry"))
            .find(|entry| entry["branch"] == WORK)
            .unwrap_or_else(|| panic!("{}'s pass examined its branch", repo.name));
        assert_eq!(entry["identity"], repo.key().as_str(), "{entry}");
        examined.push(entry);
        opens.push(records.iter().map(Listings::taken).collect());
    }
    crate::lifecycle::stop_orphan(worker);

    // The first identity's pass read every identity's record once: the listing a pass
    // classifies against is the whole host's.
    for (other, count) in opens[0].iter().enumerate().skip(1) {
        assert_eq!(
            *count, 1,
            "{}'s record, by alpha's pass",
            fleet.repos[other].name
        );
    }
    assert!(opens[0][0] >= 1, "{opens:?}");
    // No later identity's pass opened another identity's record again: three
    // identities are one read of each record, where they were three.
    for (pass, counts) in opens.iter().enumerate().skip(1) {
        for (record, count) in counts.iter().enumerate() {
            if record != pass {
                assert_eq!(
                    *count, 0,
                    "{}'s record was read again by {}'s pass: {opens:?}",
                    fleet.repos[record].name, fleet.repos[pass].name
                );
            }
        }
    }
    // …and the passes say the same of themselves: the first read every record and
    // reused none, the later ones reused what had not changed.
    let scans: Vec<(u64, u64)> = steps(&noted)
        .into_iter()
        .filter(|step| step.word == "records-scanned")
        .map(|step| {
            let count = |key: &str| step.line[key].as_u64().expect("a count");
            (count("read"), count("reused"))
        })
        .collect();
    assert_eq!(scans.len(), 3, "one scan a pass: {scans:?}");
    assert_eq!(scans[0].1, 0, "{scans:?}");
    assert!(
        scans[0].0 >= 6,
        "three records and their streams: {scans:?}"
    );
    for later in &scans[1..] {
        assert!(later.1 >= 3 && later.0 < scans[0].0, "{scans:?}");
    }

    // Each identity's own protection still decided its own branch, against that whole
    // listing: the one its caller named was excluded…
    assert_eq!(examined[0]["outcome"], "kept", "{}", examined[0]);
    assert_eq!(examined[0]["reason"], "excluded", "{}", examined[0]);
    // …the one somebody is working in was kept for them…
    assert_eq!(examined[1]["outcome"], "kept", "{}", examined[1]);
    assert_eq!(
        examined[1]["reason"], "held-by-live-session",
        "{}",
        examined[1]
    );
    for protected in ["alpha", "beta"] {
        assert!(
            !fleet.copies(fleet.repo(protected), WORK).is_empty(),
            "{protected}'s work was deleted"
        );
    }
    // …and the one nobody protects was retired, every copy of it, the origin's too.
    assert_eq!(examined[2]["outcome"], "retired", "{}", examined[2]);
    assert_eq!(
        examined[2]["proof"]["kind"], "merged-change-request",
        "{}",
        examined[2]
    );
    assert_eq!(fleet.copies(fleet.repo("gamma"), WORK), Vec::new());

    // What each pass asked of the host is on the host's stream for these passes, under
    // the identity it was about and this very process: summed, it is every call made.
    let reported = world.events_of("finished-branches", "remote-calls");
    assert!(!reported.is_empty());
    let mut total = 0;
    for event in &reported {
        assert_eq!(
            event["labels"]["pid"],
            std::process::id().to_string().as_str(),
            "{event}"
        );
        assert_eq!(
            event["labels"]["identity"],
            fleet.repo("gamma").key().as_str(),
            "{event}"
        );
        total += event["payload"]["calls"]
            .as_object()
            .expect("calls")
            .values()
            .map(|count| count.as_u64().expect("a count"))
            .sum::<u64>();
    }
    let asked = &world.host_calls()[before..];
    // Only gamma's: an exclusion and a live holder decide before the host is asked.
    assert!(!asked.is_empty(), "gamma's merge was asked about");
    assert_eq!(total, asked.len() as u64, "{asked:?}");
}

/// The host's own account of what it was asked is what every count in this module is
/// held to, so it has to stay one line a call when several processes ask at once.
#[test]
fn calls_made_to_the_host_at_once_are_each_logged_as_their_own_whole_line() {
    let fleet = Fleet::new(&["alpha"]);
    let alpha = fleet.repo("alpha");
    fleet.worked(alpha, BRANCH, "alpha.txt");
    fleet.publish(alpha, BRANCH);
    let world = &fleet.world;
    let before = world.host_calls().len();
    let timed_before = world.host_call_times().len();
    let callers: Vec<_> = (0..40)
        .map(|_| {
            // llmlint: ignore[tests_mirror_real_usage] what is held here is the gh
            // double's own log under concurrent callers, the instrument the journeys
            // count with; onevcs asks it one call at a time per process, so only
            // calling the double directly puts forty askers on it at once.
            std::process::Command::new(world.path("bin/gh"))
                .env("ONEVCS_FAKE_GH_STATE", world.path("gh-state"))
                .args([
                    "pr",
                    "view",
                    "1",
                    "--repo",
                    &alpha.slug(),
                    "--json",
                    "state",
                ])
                .stdout(std::process::Stdio::null())
                .spawn()
                .expect("the host request starts")
        })
        .collect();
    for mut caller in callers {
        assert!(caller.wait().expect("the host request ends").success());
    }
    let call = format!("pr view 1 --repo {} --json state", alpha.slug());
    let logged = &world.host_calls()[before..];
    assert_eq!(logged.len(), 40, "{logged:?}");
    assert!(logged.iter().all(|line| *line == call), "{logged:?}");
    let timed = &world.host_call_times()[timed_before..];
    assert_eq!(timed.len(), 40, "{timed:?}");
    assert!(timed.iter().all(|(_, line)| *line == call), "{timed:?}");
}

/// Several drivers sweeping one host at once, each its own process, with the reuse
/// window shut so every one of them asks the host inside each identity's turn.
#[test]
fn nothing_is_scanned_or_reported_inside_an_identitys_exclusive_turn_and_two_drivers_never_hold_one_together(
) {
    let (fleet, _sessions) = published_fleet(&["alpha", "beta"], "feature/open");
    let world = &fleet.world;
    let noted = world.path("retirement-steps");
    let before = world.host_calls().len();
    let drivers: Vec<_> = (0..3)
        .map(|_| {
            world
                .onevcs_std()
                .env("ONEVCS_RETIREMENT_DIAGNOSTICS", &noted)
                .env("ONEVCS_HOST_ANSWER_REUSE_SECONDS", "0")
                .args(["retire-finished", "--json"])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .expect("a driver's sweep starts")
        })
        .collect();
    for driver in drivers {
        let output = driver.wait_with_output().expect("the sweep ends");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let steps = steps(&noted);
    let pids: BTreeSet<u64> = steps.iter().map(|step| step.pid).collect();
    assert_eq!(pids.len(), 3, "three drivers");

    for pid in &pids {
        let own: Vec<(&str, &str)> = steps
            .iter()
            .filter(|step| step.pid == *pid)
            .map(|step| (step.word.as_str(), step.identity.as_str()))
            .collect();
        // The host's records are scanned once, before any identity's turn is taken…
        assert_eq!(own[0].0, "records-scanned", "{own:?}");
        assert_eq!(
            own.iter()
                .filter(|(word, _)| *word == "records-scanned")
                .count(),
            1,
            "{own:?}"
        );
        // …each identity's turn is taken exactly once, as it always was…
        let taken: Vec<&str> = own
            .iter()
            .filter(|(word, _)| *word == "turn-taken")
            .map(|(_, identity)| *identity)
            .collect();
        assert_eq!(
            taken,
            vec!["github.com/acme-corp/alpha", "github.com/acme-corp/beta"],
            "{own:?}"
        );
        // …and inside one, the pass does nothing but classify: it asks the host, and
        // neither scans a record nor writes its account of what it asked.
        let mut held: Option<&str> = None;
        let mut asked_in_turn = 0;
        for (index, (word, about)) in own.iter().enumerate() {
            match (*word, held) {
                ("turn-taken", None) => held = Some(about),
                ("turn-releasing", Some(identity)) => {
                    assert_eq!(*about, identity, "{own:?}");
                    assert_eq!(own[index + 1], ("turn-released", identity), "{own:?}");
                    held = None;
                }
                ("host-asked" | "answer-reused", Some(_)) => asked_in_turn += 1,
                ("turn-released", None) => {}
                // Written once the turn is back, about the identity it was held for.
                ("calls-reported", None) => {
                    assert_eq!(own[index - 1], ("turn-released", *about), "{own:?}")
                }
                ("records-scanned", None) => {}
                unexpected => panic!("{unexpected:?} at {index} of {own:?}"),
            }
        }
        assert_eq!(held, None, "{own:?}");
        assert_eq!(asked_in_turn, 2, "one branch an identity: {own:?}");
        assert_eq!(
            own.iter()
                .filter(|(word, _)| *word == "calls-reported")
                .count(),
            2,
            "it asked about both identities, and said so for each: {own:?}"
        );
    }

    // The turn is exclusive: from one driver taking an identity's to its giving it up,
    // no other driver takes that identity's.
    for identity in ["github.com/acme-corp/alpha", "github.com/acme-corp/beta"] {
        let mut holder: Option<u64> = None;
        for step in steps.iter().filter(|step| step.identity == identity) {
            let pid = step.pid;
            match step.word.as_str() {
                "turn-taken" => {
                    assert_eq!(holder, None, "{pid} took {identity} while it was held");
                    holder = Some(pid);
                }
                "turn-releasing" => {
                    assert_eq!(holder, Some(pid), "{identity} was given up by another");
                    holder = None;
                }
                _ => {}
            }
        }
    }

    // What the three drivers report, summed over the host's stream for these passes, is
    // every call the host was asked to make by them — each under its own process.
    let reported = world.events_of("finished-branches", "remote-calls");
    let by: BTreeSet<String> = reported
        .iter()
        .map(|event| event["labels"]["pid"].as_str().expect("a pid").to_owned())
        .collect();
    assert_eq!(
        by,
        pids.iter()
            .map(u64::to_string)
            .collect::<BTreeSet<String>>()
    );
    assert_eq!(reported.len(), 6, "a driver and an identity each");
    let pass_calls: u64 = reported
        .iter()
        .flat_map(|event| {
            event["payload"]["calls"]
                .as_object()
                .expect("calls")
                .values()
        })
        .map(|count| count.as_u64().expect("a count"))
        .sum();
    let asked = world.host_calls().len() - before;
    assert_eq!(
        pass_calls,
        asked as u64,
        "{:?}",
        &world.host_calls()[before..]
    );

    // `onevcs sweep`'s finished-branches family is the same pass, and says what it
    // asked the same way: two more events, counting exactly the calls the sweep made.
    let before = world.host_calls().len();
    let swept = world
        .onevcs()
        .env("ONEVCS_HOST_ANSWER_REUSE_SECONDS", "0")
        .args(["sweep", "--min-age-hours", "0", "--format", "json"])
        .output()
        .expect("the binary runs");
    assert!(
        swept.status.success(),
        "{}",
        String::from_utf8_lossy(&swept.stderr)
    );
    let after = world.events_of("finished-branches", "remote-calls");
    let sweeps: u64 = after[reported.len()..]
        .iter()
        .flat_map(|event| {
            event["payload"]["calls"]
                .as_object()
                .expect("calls")
                .values()
        })
        .map(|count| count.as_u64().expect("a count"))
        .sum();
    assert_eq!(after.len(), reported.len() + 2, "{after:?}");
    assert!(sweeps > 0);
    assert_eq!(
        sweeps,
        (world.host_calls().len() - before) as u64,
        "{:?}",
        &world.host_calls()[before..]
    );
}

/// One identity's pass, run in this process, and the scan it noted: how many of the
/// host's records it read, and how many it took from what this process already had.
#[cfg(target_os = "linux")]
fn pass_in_process(repo: &Repo, noted: &Path) -> (u64, u64) {
    onevcs::retire_finished(
        &onevcs::Providers::real(),
        &onevcs::RetirePass {
            scope: onevcs::Scope::Repo(repo.key()),
            exclude: Vec::new(),
            dry_run: false,
        },
    )
    .expect("the identity's pass");
    let scan = steps(noted)
        .into_iter()
        .rfind(|step| step.word == "records-scanned")
        .expect("the pass scanned the host's records");
    let count = |key: &str| scan.line[key].as_u64().expect("a count");
    (count("read"), count("reused"))
}

#[cfg(target_os = "linux")]
#[test]
fn a_record_that_changed_or_was_only_just_written_is_read_again_by_the_next_pass_in_the_process() {
    let (fleet, _sessions) = published_fleet(&["alpha", "beta"], "feature/open");
    let world = &fleet.world;
    // A sweep by another process asks the host and stores what it answered, so the
    // passes below ask nothing and write nothing of their own.
    fleet.pass();
    crate::honesty::inhabit(world);
    let noted = world.path("retirement-steps");
    std::env::set_var("ONEVCS_RETIREMENT_DIAGNOSTICS", &noted);
    let settle = || std::thread::sleep(std::time::Duration::from_millis(2200));
    let (alpha, beta) = (fleet.repo("alpha"), fleet.repo("beta"));

    settle();
    let (every, none) = pass_in_process(alpha, &noted);
    assert_eq!(none, 0, "this process had read nothing");
    assert!(every >= 4, "two records and their streams: {every}");
    assert_eq!(pass_in_process(beta, &noted), (0, every));
    assert_eq!(pass_in_process(alpha, &noted), (0, every));

    // A later session takes alpha's branch up again and closes: a new record and its
    // stream, the older record rewritten to name it, and a publication stream untouched.
    let continued = fleet.continued(alpha, "feature/open");
    assert!(world
        .home()
        .join(format!("sessions/{continued}.json"))
        .exists());
    let (changed, kept) = pass_in_process(beta, &noted);
    assert!(
        changed >= 3,
        "the new record, its stream, the rewritten one: {changed}"
    );
    assert!(kept >= 2, "beta's own were not read again: {kept}");
    assert!(changed + kept > every, "and the listing grew");
    // Read a moment after they were written, those files are not remembered: a write
    // that follows within the clock's grain would look the same, so they are read again.
    let (again, _) = pass_in_process(beta, &noted);
    assert!(again >= changed, "{again} of {changed}");
    // alpha's own pass asks the host afresh — its branch has a new session — and writes
    // what it asked. Once every file has stood, one more read remembers them, and
    // nothing is read after it.
    pass_in_process(alpha, &noted);
    settle();
    let (settled, _) = pass_in_process(beta, &noted);
    assert!(settled >= 1, "{settled}");
    let (read, reused) = pass_in_process(beta, &noted);
    assert_eq!(read, 0, "nothing changed since the last pass");
    assert!(reused > every, "{reused}");

    // A record replaced by one of the very same size, its modification time put back
    // to what it was, is still another file: it is read again, once.
    let record = world.home().join(format!("sessions/{continued}.json"));
    let written = std::fs::metadata(&record)
        .and_then(|metadata| metadata.modified())
        .expect("when the record was written");
    let replacement = record.with_extension("replacement");
    std::fs::write(&replacement, std::fs::read(&record).expect("the record")).expect("a copy");
    std::fs::File::options()
        .write(true)
        .open(&replacement)
        .and_then(|file| file.set_modified(written))
        .expect("the copy takes the record's time");
    std::fs::rename(&replacement, &record).expect("the copy replaces the record");
    settle();
    assert_eq!(pass_in_process(beta, &noted), (1, reused - 1));
    assert_eq!(pass_in_process(beta, &noted), (0, reused));

    // A stream holding a line nobody can read is never remembered, however long it has
    // stood: what was read of it is not the whole of it, so every pass reads it again.
    let stream = world.home().join(format!("streams/{continued}.ndjson"));
    let mut torn = std::fs::read_to_string(&stream).expect("the session's stream");
    torn.push_str("{\"v\": 1, \"kind\": \n");
    std::fs::write(&stream, torn).expect("a stream with a gap");
    settle();
    for pass in 0..3 {
        let (read, kept) = pass_in_process(beta, &noted);
        assert_eq!(read, 1, "pass {pass}: the torn stream, and only it");
        assert_eq!(kept, reused - 1, "pass {pass}");
    }
}

/// Two identities swept at once by two threads of one process, as an engine with
/// several workers does, with the reuse window shut so every pass asks the host.
#[test]
fn two_passes_on_two_threads_of_one_process_each_report_only_the_calls_they_made() {
    let (fleet, _sessions) = published_fleet(&["alpha", "beta"], "feature/open");
    let world = &fleet.world;
    crate::honesty::inhabit(world);
    std::env::set_var("ONEVCS_HOST_ANSWER_REUSE_SECONDS", "0");
    let before = world.host_calls().len();
    let together = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        for repo in &fleet.repos {
            let together = &together;
            scope.spawn(move || {
                together.wait();
                for _ in 0..4 {
                    onevcs::retire_finished(
                        &onevcs::Providers::real(),
                        &onevcs::RetirePass {
                            scope: onevcs::Scope::Repo(repo.key()),
                            exclude: Vec::new(),
                            dry_run: false,
                        },
                    )
                    .expect("the identity's pass");
                }
            });
        }
    });

    let reported = world.events_of("finished-branches", "remote-calls");
    let asked = world.host_calls().split_off(before);
    for repo in &fleet.repos {
        let own: Vec<&Value> = reported
            .iter()
            .filter(|event| event["labels"]["identity"] == repo.key().as_str())
            .collect();
        assert_eq!(own.len(), 4, "one a pass: {own:?}");
        let counted: u64 = own
            .iter()
            .flat_map(|event| {
                event["payload"]["calls"]
                    .as_object()
                    .expect("calls")
                    .values()
            })
            .map(|count| count.as_u64().expect("a count"))
            .sum();
        // Every call names the repository it was made about, so the host's ledger says
        // which thread's they were.
        let made = asked
            .iter()
            .filter(|call| call.contains(&repo.slug()))
            .count();
        assert_eq!(made, 8, "merged and open, four times: {asked:?}");
        assert_eq!(counted, made as u64, "{}", repo.name);
    }
    assert_eq!(reported.len(), 8);
}
