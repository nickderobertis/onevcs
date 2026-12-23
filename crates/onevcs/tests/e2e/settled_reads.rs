//! What the finished-branches pass spends on the host, counted call by call.
//!
//! Every engine driver on a host ran this pass about every ten minutes, and each pass
//! asked the host again about every branch whose change request was still open or had
//! been closed without merging — for an answer that had not moved. On the cohort the
//! spike measured (ten open, five closed with unique work, five whose read fails, four
//! drivers) that was 140 calls a window. So a successful answer about a change request
//! that can still change is now reused by every pass on the state root for two hours,
//! any local change asks again at once, and a read that failed is never reused. These
//! journeys hold each half: what is spent, what forces a fresh read, and that reusing
//! an answer never retires work the host has not merged — nor keeps what it has.
//!
//! A driver's sweep is one `onevcs retire-finished` process, so every sweep here is a
//! process restart, and several drivers are several processes over one state root.
//! Real git, registry, sessions and streams throughout; what is counted is the
//! substituted host's own ledger of the calls it was asked to make.

// llmlint: ignore-file[expensive_tests_stay_behind_their_own_edge] what these journeys
// exercise is the pass over finished branches and what it asks of the host — `retire.rs`,
// `verdict.rs`, `remembered.rs`, `remote_calls.rs`, `stream.rs`, `gh.rs` and the `gh`
// double — which is exactly what the e2e tier's inputs are keyed on, so an edge of their
// own would rerun on the same changes. Their waits are the two seconds a record must
// stand before it is remembered and the one second a publication watches, which are the
// behaviour the journeys are about rather than a cost an unrelated change pays.
// llmlint: ignore-file[e2e_not_mocked] the remote host's own decisioning — whether a
// change request is open, closed or merged, and whether it answers at all — is the one
// boundary an offline gate cannot drive, and `world.rs` installs the program that
// answers it as `gh`, merging with real git against the same bare origin. Nothing else
// is substituted: origins are real bare repositories, checkouts, slots and run clones
// real clones, and every deletion a real `update-ref` or `push --delete`.

#![cfg(unix)]

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::host::{Hosted, AUTOMATED_READY};
use crate::world::{token_of, worktree_of, Check, HeadAfter, PersonMerge, World};

/// How a sweep is told the reuse window has gone by: none of it is left.
const PAST_THE_WINDOW: &str = "0";

/// A hosted repository whose change requests the host holds open until a gate that
/// has not finished, so each publication leaves its change request open behind it.
struct Estate {
    hosted: Hosted,
}

/// One change request this estate opened, and the session it was opened from.
struct Opened {
    branch: String,
    token: String,
    worktree: PathBuf,
    number: usize,
}

impl Estate {
    fn new() -> Self {
        let hosted = Hosted::new(AUTOMATED_READY);
        hosted.world.host_checks(&[Check {
            name: "gate",
            status: "in_progress",
            conclusion: None,
            required: true,
        }]);
        Estate { hosted }
    }

    fn world(&self) -> &World {
        &self.hosted.world
    }

    /// Open a session on `branch`, commit work only it carries, and publish it: the
    /// change request is opened and left open when the publication stops watching.
    fn opened(&self, branch: &str) -> Opened {
        let (token, worktree) = self.begun(branch);
        self.published(branch, token, worktree)
    }

    /// A session opened on `branch` with work only it carries committed, unpublished.
    fn begun(&self, branch: &str) -> (String, PathBuf) {
        let world = self.world();
        let stdout = world
            .onevcs()
            .args(["session", "open", "hosted", "--branch", branch])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        let (token, worktree) = (token_of(&stdout), worktree_of(&stdout));
        world.commit_file(
            &worktree,
            &format!("{}.txt", branch.replace('/', "-")),
            &format!("{branch}\n"),
            &format!("feat: {branch}"),
        );
        (token, worktree)
    }

    /// Publish a session [`begun`](Self::begun) on `branch`, and say which change
    /// request the host opened for it.
    fn published(&self, branch: &str, token: String, worktree: PathBuf) -> Opened {
        let world = self.world();
        world
            .onevcs()
            .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1")
            .args(["publish", &token])
            .assert()
            .code(1);
        let url = world.events_of(&token, "change-opened")[0]["payload"]["url"]
            .as_str()
            .expect("the change request's URL")
            .to_owned();
        let number = url
            .rsplit('/')
            .next()
            .and_then(|number| number.parse().ok())
            .expect("a numbered change request");
        Opened {
            branch: branch.to_owned(),
            token,
            worktree,
            number,
        }
    }

    /// Several branches opened side by side, as sessions of one identity are, and
    /// published one after another: the substituted host numbers a change request by
    /// counting the ones it has, so two opened at the same instant would share a number.
    fn opened_all(&self, branches: &[String]) -> Vec<Opened> {
        let begun: Vec<(String, PathBuf)> = std::thread::scope(|scope| {
            let opening: Vec<_> = branches
                .chunks(branches.len().div_ceil(4).max(1))
                .map(|chunk| {
                    scope.spawn(move || {
                        chunk
                            .iter()
                            .map(|branch| self.begun(branch))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            opening
                .into_iter()
                .flat_map(|thread| thread.join().expect("the sessions open"))
                .collect()
        });
        branches
            .iter()
            .zip(begun)
            .map(|(branch, (token, worktree))| self.published(branch, token, worktree))
            .collect()
    }

    /// Make the host unable to say whether `opened` merged, every time it is asked.
    fn cannot_be_asked_about(&self, opened: &Opened) {
        self.world().host_does_not_answer(
            &format!("pr view {} ", opened.number),
            "server-error:always",
        );
    }

    /// One driver's sweep: its report's entries, by branch.
    fn sweep(&self, window: Option<&str>) -> BTreeMap<String, Value> {
        self.drivers(1, window).remove(0)
    }

    /// `count` drivers sweeping at once, each its own process over the one state root.
    fn drivers(&self, count: usize, window: Option<&str>) -> Vec<BTreeMap<String, Value>> {
        let running: Vec<_> = (0..count)
            .map(|_| {
                let mut command = self.world().onevcs_std();
                if let Some(seconds) = window {
                    command.env("ONEVCS_HOST_ANSWER_REUSE_SECONDS", seconds);
                }
                command
                    .args(["retire-finished", "--repo", "hosted", "--json"])
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped())
                    .spawn()
                    .expect("a driver's sweep starts")
            })
            .collect();
        running
            .into_iter()
            .map(|driver| {
                let output = driver.wait_with_output().expect("the sweep ends");
                assert!(
                    output.status.success(),
                    "a sweep failed: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
                let report: Value = serde_json::from_slice(&output.stdout).expect("a report");
                report["examined"]
                    .as_array()
                    .expect("the branches examined")
                    .iter()
                    .map(|entry| {
                        (
                            entry["branch"].as_str().expect("a branch").to_owned(),
                            entry.clone(),
                        )
                    })
                    .collect()
            })
            .collect()
    }

    /// Every call the host has been asked to make since `mark`.
    fn asked_since(&self, mark: usize) -> Vec<String> {
        self.world().host_calls().split_off(mark)
    }

    fn mark(&self) -> usize {
        self.world().host_calls().len()
    }

    /// Every repository this host keeps a copy of `branch` in, the origin among them.
    fn holders(&self, branch: &str) -> Vec<PathBuf> {
        let world = self.world();
        let mut repos = vec![self.hosted.origin.clone(), self.hosted.checkout.clone()];
        let workspaces = world.home().join("workspaces");
        for identity in std::fs::read_dir(&workspaces)
            .into_iter()
            .flatten()
            .flatten()
        {
            for family in ["runs", "pool"] {
                let listed = std::fs::read_dir(identity.path().join(family));
                for root in listed.into_iter().flatten().flatten() {
                    repos.push(root.path().join("clone"));
                }
            }
        }
        repos
            .into_iter()
            .filter(|repo| repo.exists() && has_branch(world, repo, branch))
            .collect()
    }
}

fn has_branch(world: &World, repo: &Path, branch: &str) -> bool {
    !world
        .git(
            repo,
            &[
                "for-each-ref",
                "--format=%(objectname)",
                &format!("refs/heads/{branch}"),
            ],
        )
        .trim()
        .is_empty()
}

/// Which change request a call to the host was about: its number for the read of
/// whether it merged, its head branch for the listing of open ones.
fn about(call: &str, opened: &[Opened]) -> Option<String> {
    opened
        .iter()
        .find(|one| {
            call.starts_with(&format!("pr view {} ", one.number))
                || call.contains(&format!("%3A{}&", one.branch.replace('/', "%2F")))
        })
        .map(|one| one.branch.clone())
}

fn named(prefix: &str, count: usize) -> Vec<String> {
    (0..count).map(|n| format!("{prefix}/{n}")).collect()
}

#[test]
fn four_drivers_inside_the_window_spend_nothing_on_unchanged_branches_and_retry_only_failed_reads()
{
    // The mutable part of the cohort the spike measured: ten open, five closed with
    // work nothing landed, five the host cannot be asked about, four drivers.
    let estate = Estate::new();
    let world = estate.world();
    let opened =
        estate.opened_all(&[named("open", 10), named("closed", 5), named("failing", 5)].concat());
    let of = |prefix: &str| -> Vec<&Opened> {
        opened
            .iter()
            .filter(|one| one.branch.starts_with(prefix))
            .collect()
    };
    for closed in of("closed") {
        world.close_change_request(closed.number);
    }
    for failing in of("failing") {
        estate.cannot_be_asked_about(failing);
    }
    let classified = |entries: &BTreeMap<String, Value>| {
        for one in &opened {
            let entry = &entries[&one.branch];
            let expected = match one.branch.split('/').next() {
                Some("open") => "open-change-request",
                Some("closed") => "closed-change-request",
                _ => "unknown",
            };
            assert_eq!(entry["reason"], expected, "{entry}");
            assert_eq!(entry["outcome"], "kept", "{entry}");
            assert_eq!(entry["class"], "keep", "{entry}");
        }
    };

    // Before: with no window, which is how every pass asked until now, each driver
    // asks twice about every open and closed change request and once about each it
    // cannot hear — thirty-five calls a driver, 140 a window.
    let mark = estate.mark();
    for entries in estate.drivers(4, Some(PAST_THE_WINDOW)) {
        classified(&entries);
    }
    assert_eq!(
        estate.asked_since(mark).len(),
        140,
        "{:#?}",
        estate.asked_since(mark)
    );

    // After: three windows of four drivers inside the two hours. Nothing is asked about
    // a change request that answered, and each one that did not is asked about once by
    // every sweep — five a driver, twenty a window.
    for window in 0..3 {
        let mark = estate.mark();
        for entries in estate.drivers(4, None) {
            classified(&entries);
        }
        let asked = estate.asked_since(mark);
        assert_eq!(asked.len(), 20, "window {window}: {asked:#?}");
        for call in &asked {
            let branch = about(call, &opened).unwrap_or_else(|| panic!("an unplaced call: {call}"));
            assert!(
                branch.starts_with("failing/"),
                "window {window} asked again about {branch}, which had answered: {call}"
            );
        }
    }
    // A read that failed was never read as absence: every such branch is where it was,
    // the cause names the question, and no retirement was recorded for anything.
    let entries = estate.sweep(None);
    for failing in of("failing") {
        let entry = &entries[&failing.branch];
        assert_eq!(entry["cause"]["operation"], "host-consult", "{entry}");
        assert!(
            estate.holders(&failing.branch).len() >= 2,
            "{} is still held on the origin and on this host",
            failing.branch
        );
    }
    assert!(crate::retire::events(world, "branch-retired").is_empty());

    // The host answers again: the next sweep hears it, once for the whole host, and
    // the three drivers behind it reuse what the first heard.
    world.host_answers_again();
    let mark = estate.mark();
    for entries in estate.drivers(4, None) {
        for failing in of("failing") {
            let entry = &entries[&failing.branch];
            assert_eq!(entry["reason"], "open-change-request", "{entry}");
        }
    }
    assert_eq!(estate.asked_since(mark).len(), 10);
    let mark = estate.mark();
    estate.drivers(4, None);
    assert_eq!(estate.asked_since(mark), Vec::<String>::new());
}

#[test]
fn a_local_change_asks_again_at_once_and_a_merge_made_on_the_host_alone_retires_once_the_window_passes(
) {
    let estate = Estate::new();
    let world = estate.world();
    let opened = estate.opened_all(&named("work", 5));
    let [pushed, committed, closed, retried, merging] = &opened[..] else {
        panic!("five change requests");
    };
    let quiet = |estate: &Estate| {
        let mark = estate.mark();
        estate.drivers(2, None);
        assert_eq!(estate.asked_since(mark), Vec::<String>::new());
    };
    // What one sweep by two drivers asked the host about, by branch.
    let asked_about = |estate: &Estate| -> BTreeMap<String, usize> {
        let mark = estate.mark();
        for entries in estate.drivers(2, None) {
            for one in &opened {
                assert_eq!(entries[&one.branch]["outcome"], "kept");
            }
        }
        let mut by_branch = BTreeMap::new();
        for call in estate.asked_since(mark) {
            let branch = about(&call, &opened).unwrap_or_else(|| panic!("unplaced: {call}"));
            *by_branch.entry(branch).or_insert(0) += 1;
        }
        by_branch
    };
    let only = |branch: &str| BTreeMap::from([(branch.to_owned(), 2)]);
    estate.drivers(2, None);
    quiet(&estate);

    // A new tip on the origin's copy — somebody pushed to the branch from elsewhere.
    let elsewhere = world.clone_of(&estate.hosted.origin, "elsewhere");
    world.git(&elsewhere, &["checkout", "-q", &pushed.branch]);
    world.commit_file(
        &elsewhere,
        "more.txt",
        "more\n",
        "feat: pushed from elsewhere",
    );
    world.git(&elsewhere, &["push", "-q", "origin", &pushed.branch]);
    assert_eq!(asked_about(&estate), only(&pushed.branch));
    quiet(&estate);

    // A new tip on the session's own clone, which is not the registered checkout.
    world.commit_file(
        &committed.worktree,
        "later.txt",
        "later\n",
        "feat: committed after the publication",
    );
    assert_eq!(asked_about(&estate), only(&committed.branch));
    quiet(&estate);

    // A session record that changed: its session closed.
    world
        .onevcs()
        .args(["session", "close", &closed.token])
        .assert()
        .success();
    // Closing a session reaps the closed run clones of the identity, so another
    // branch whose holders that changed may be asked again too; this one always is.
    assert_eq!(asked_about(&estate).get(&closed.branch), Some(&2));
    quiet(&estate);

    // A longer chain of retries: a later session continues the branch.
    world
        .onevcs()
        .args(["session", "close", &retried.token])
        .assert()
        .success();
    estate.drivers(1, None);
    let continued = world
        .onevcs()
        .args(["session", "open", "hosted", "--branch", &retried.branch])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    world
        .onevcs()
        .args(["session", "close", &token_of(&continued)])
        .assert()
        .success();
    assert_eq!(asked_about(&estate).get(&retried.branch), Some(&2));
    quiet(&estate);

    // Merged on the host and nowhere else: a person merges it there, and nothing on
    // this host moves. Inside the window the last answer stands and nothing is asked…
    world.person_merges(
        merging.number,
        PersonMerge::Squash,
        "2026-12-08T10:00:00Z",
        HeadAfter::Kept,
    );
    let mark = estate.mark();
    for entries in estate.drivers(2, None) {
        let entry = &entries[&merging.branch];
        assert_eq!(entry["reason"], "open-change-request", "{entry}");
        assert_eq!(entry["outcome"], "kept", "{entry}");
    }
    assert_eq!(estate.asked_since(mark), Vec::<String>::new());
    assert!(!estate.holders(&merging.branch).is_empty());

    // …and once it has passed, the merge is seen and the branch retired: every copy
    // deleted, the origin's among them, its session closed and its merge recorded.
    let entries = estate.sweep(Some(PAST_THE_WINDOW));
    let entry = &entries[&merging.branch];
    assert_eq!(entry["class"], "retirable", "{entry}");
    assert_eq!(entry["outcome"], "retired", "{entry}");
    assert_eq!(entry["proof"]["kind"], "merged-change-request", "{entry}");
    assert_eq!(
        entry["sessions_closed"],
        serde_json::json!([merging.token]),
        "{entry}"
    );
    assert_eq!(estate.holders(&merging.branch), Vec::<PathBuf>::new());
    assert_eq!(world.events_of(&merging.token, "change-merged").len(), 1);
    // The other four are still open, still held, and were kept.
    for one in [pushed, committed, closed, retried] {
        assert_eq!(
            entries[&one.branch]["reason"], "open-change-request",
            "{}",
            entries[&one.branch]
        );
        assert!(!estate.holders(&one.branch).is_empty());
    }

    // What is settled is not read again by any later sweep, whatever the window.
    let mark = estate.mark();
    let later = estate.sweep(Some(PAST_THE_WINDOW));
    assert!(!later.contains_key(&merging.branch));
    assert!(
        estate
            .asked_since(mark)
            .iter()
            .all(|call| about(call, std::slice::from_ref(merging)).is_none()),
        "a retired branch was asked about again"
    );
}

/// One change request merged on the host after its publication stopped watching it,
/// its head branch left on the origin.
fn merged_late(estate: &Estate, branch: &str) -> Opened {
    let opened = estate.opened(branch);
    estate.world().person_merges(
        opened.number,
        PersonMerge::Squash,
        "2026-12-08T10:00:00Z",
        HeadAfter::Kept,
    );
    opened
}

fn slotted() -> Estate {
    let estate = Estate::new();
    crate::pool::configure_workspaces(estate.world(), crate::pool::sized(1, "unlimited"));
    estate
}

fn slot_of(opened: &Opened) -> PathBuf {
    let slot = opened.worktree.parent().expect("a slot").to_path_buf();
    assert!(
        slot.parent().is_some_and(|pool| pool.ends_with("pool")),
        "the premise: the session is placed on the slot, not at {}",
        slot.display()
    );
    slot
}

#[test]
fn a_merge_found_late_is_read_once_recorded_and_retired_and_nothing_settled_is_read_again() {
    let estate = slotted();
    let world = estate.world();
    let late = merged_late(&estate, "feature/late");
    let slot = slot_of(&late);
    let mark = estate.mark();
    let entries = estate.sweep(None);
    let entry = &entries[&late.branch];
    assert_eq!(entry["outcome"], "retired", "{entry}");
    assert_eq!(entry["proof"]["kind"], "merged-change-request", "{entry}");
    assert_eq!(
        entry["slots_returned"],
        serde_json::json!([slot.display().to_string()]),
        "{entry}"
    );
    assert_eq!(entry["sessions_closed"], serde_json::json!([late.token]));
    assert_eq!(estate.holders(&late.branch), Vec::<PathBuf>::new());
    assert!(slot.join("slot.json").is_file(), "returned, not removed");
    let discovery = estate.asked_since(mark);
    assert!(
        discovery
            .iter()
            .any(|call| call.starts_with(&format!("pr view {} ", late.number))),
        "the merge was read from the host: {discovery:#?}"
    );
    assert_eq!(world.events_of(&late.token, "change-merged").len(), 1);

    // Its session record and its streams are still here, and no later sweep — each a
    // process of its own — asks the host anything about it, inside the window or past it.
    assert!(world
        .home()
        .join("sessions")
        .join(format!("{}.json", late.token))
        .is_file());
    for window in [None, Some(PAST_THE_WINDOW), None] {
        let mark = estate.mark();
        let entries = estate.sweep(window);
        assert!(!entries.contains_key(&late.branch));
        assert_eq!(estate.asked_since(mark), Vec::<String>::new());
    }
    let status = crate::retire::verb(world, &["status", &late.branch]).1;
    assert_eq!(status["publication"]["landed"]["state"], "yes", "{status}");
}

#[test]
fn a_recorded_merge_does_not_cover_a_tip_that_moved_after_it_and_the_new_work_is_kept() {
    let estate = slotted();
    let world = estate.world();
    let late = merged_late(&estate, "feature/went-on");
    // A rehearsal proves the branch merged, and records that verdict and what the host
    // answered — retiring nothing.
    let rehearsed =
        crate::retire::verb(world, &["retire-finished", "--repo", "hosted", "--dry-run"]).1;
    let entry = rehearsed["examined"]
        .as_array()
        .expect("entries")
        .iter()
        .find(|entry| entry["branch"] == late.branch.as_str())
        .expect("the branch")
        .clone();
    assert_eq!(entry["outcome"], "would-retire", "{entry}");
    assert_eq!(entry["proof"]["kind"], "merged-change-request", "{entry}");

    // Then the work goes on past the head that merged: a commit only the session's
    // clone holds.
    world.commit_file(
        &late.worktree,
        "after.txt",
        "after\n",
        "feat: work after the merge",
    );
    let before = estate.holders(&late.branch);
    let mark = estate.mark();
    let entries = estate.sweep(None);
    let entry = &entries[&late.branch];
    assert_eq!(entry["class"], "keep", "{entry}");
    assert_eq!(entry["reason"], "unmerged-unique-commits", "{entry}");
    assert_eq!(entry["outcome"], "kept", "{entry}");
    assert_eq!(estate.holders(&late.branch), before, "nothing was deleted");
    assert!(
        !estate.asked_since(mark).is_empty(),
        "the moved tip was not answered from what the rehearsal heard"
    );
    assert!(crate::retire::events(world, "branch-retired").is_empty());

    // That sweep recorded the merge it found, which is a change to the branch's own
    // records, so the next one may ask once more. After it the merge is settled, and
    // every later sweep keeps the work without asking.
    let entry = &estate.sweep(None)[&late.branch];
    assert_eq!(entry["reason"], "unmerged-unique-commits", "{entry}");
    for _ in 0..2 {
        let mark = estate.mark();
        let entry = &estate.sweep(None)[&late.branch];
        assert_eq!(entry["reason"], "unmerged-unique-commits", "{entry}");
        assert_eq!(entry["outcome"], "kept", "{entry}");
        assert_eq!(estate.asked_since(mark), Vec::<String>::new());
        assert_eq!(estate.holders(&late.branch), before);
    }
}

#[test]
fn a_merged_branch_somebody_is_working_in_is_kept_until_they_stop() {
    let estate = slotted();
    let world = estate.world();
    let late = merged_late(&estate, "feature/occupied");
    let slot = slot_of(&late);
    let working = crate::lifecycle::orphan_working_in(&late.worktree);
    let before = estate.holders(&late.branch);
    let entry = estate.sweep(None)[&late.branch].clone();
    crate::lifecycle::stop_orphan(working);
    assert_eq!(entry["reason"], "held-by-live-session", "{entry}");
    assert_eq!(entry["outcome"], "kept", "{entry}");
    assert_eq!(estate.holders(&late.branch), before, "nothing was deleted");
    assert!(crate::retire::events(world, "branch-retired").is_empty());

    let entry = estate.sweep(None)[&late.branch].clone();
    assert_eq!(entry["outcome"], "retired", "{entry}");
    assert_eq!(
        entry["slots_returned"],
        serde_json::json!([slot.display().to_string()])
    );
    assert_eq!(estate.holders(&late.branch), Vec::<PathBuf>::new());
}

#[test]
fn a_retirement_stopped_part_way_is_finished_by_the_next_sweep_and_the_slot_returned() {
    let estate = slotted();
    let world = estate.world();
    let late = merged_late(&estate, "feature/partial");
    let slot = slot_of(&late);
    // The publication checkout holds the branch too, and will not let go of it.
    world
        .onevcs()
        .args([
            "import",
            &late.branch,
            "--repo",
            &estate.hosted.checkout.to_string_lossy(),
        ])
        .assert()
        .success();
    let refs = estate.hosted.checkout.join(".git/refs/heads/feature");
    let original = std::fs::metadata(&refs)
        .expect("a loose ref directory")
        .permissions();
    // llmlint: ignore-block[tests_mirror_real_usage] a ref directory git may not write is
    // a fact about the host, reachable by no verb of this crate; the real binary meets it.
    std::fs::set_permissions(&refs, std::fs::Permissions::from_mode(0o555))
        .expect("the checkout's refs are read-only");
    let partial = estate.sweep(None)[&late.branch].clone();
    std::fs::set_permissions(&refs, original).expect("and writable again");
    // llmlint: ignore-end[tests_mirror_real_usage]
    assert_eq!(partial["outcome"], "incomplete", "{partial}");
    let failed = partial["failed"].as_array().expect("a list");
    assert_eq!(failed.len(), 1, "{partial}");
    assert_eq!(
        failed[0]["location"],
        estate.hosted.checkout.display().to_string()
    );
    assert_eq!(
        estate.holders(&late.branch),
        vec![estate.hosted.checkout.clone()],
        "every other copy went, the origin's among them"
    );

    // The next sweep finds the copy that stayed, proves it from the merge the first
    // one recorded — asking the host nothing — and finishes.
    let mark = estate.mark();
    let finished = estate.sweep(None)[&late.branch].clone();
    assert_eq!(finished["outcome"], "retired", "{finished}");
    assert_eq!(finished["proof"]["kind"], "merged-change-request");
    assert_eq!(estate.asked_since(mark), Vec::<String>::new());
    assert_eq!(estate.holders(&late.branch), Vec::<PathBuf>::new());
    assert!(slot.join("slot.json").is_file());
    let returned: Vec<Value> = [&partial, &finished]
        .iter()
        .flat_map(|entry| entry["slots_returned"].as_array().expect("a list").clone())
        .collect();
    assert_eq!(
        returned,
        vec![Value::from(slot.display().to_string())],
        "the slot was returned once across the two sweeps"
    );
    let retired = crate::retire::events(world, "branch-retired");
    assert_eq!(
        retired.last().expect("the finished retirement")["labels"]["significance"],
        "progress"
    );
}

#[test]
fn work_a_closed_change_request_left_unmerged_is_never_retired_by_a_sweep() {
    let estate = slotted();
    let world = estate.world();
    let declined = estate.opened("feature/declined");
    world.close_change_request(declined.number);
    let before = estate.holders(&declined.branch);
    assert!(before.len() >= 2, "held on the origin and on this host");
    for window in [None, None, Some(PAST_THE_WINDOW)] {
        let entry = estate.sweep(window)[&declined.branch].clone();
        assert_eq!(entry["class"], "keep", "{entry}");
        assert_eq!(entry["reason"], "closed-change-request", "{entry}");
        assert_eq!(entry["outcome"], "kept", "{entry}");
        assert_eq!(estate.holders(&declined.branch), before);
    }
    assert!(crate::retire::events(world, "branch-retired").is_empty());
}

#[test]
fn work_whose_change_request_was_moved_onto_another_base_is_kept_open_by_a_sweep() {
    // Somebody moved the change request onto another base on the host. It is still the
    // branch's open change request, never one closed without merging.
    let estate = slotted();
    let world = estate.world();
    let moved = estate.opened("feature/moved");
    world.person_retargets(moved.number, "release");
    let before = estate.holders(&moved.branch);
    let entry = estate.sweep(None)[&moved.branch].clone();
    assert_eq!(entry["class"], "keep", "{entry}");
    assert_eq!(entry["reason"], "open-change-request", "{entry}");
    assert_eq!(estate.holders(&moved.branch), before);
    assert!(crate::retire::events(world, "branch-retired").is_empty());
}

/// The one answer the host-answers directory of `world` holds, and where.
fn stored_answer(world: &World) -> (PathBuf, Value) {
    let mut files: Vec<PathBuf> = std::fs::read_dir(world.home().join("host-answers"))
        .expect("an answer was stored")
        .map(|entry| entry.expect("an entry").path())
        .filter(|path| path.extension().is_some_and(|json| json == "json"))
        .collect();
    assert_eq!(files.len(), 1, "one branch, one answer: {files:?}");
    let path = files.remove(0);
    let record = serde_json::from_str(&std::fs::read_to_string(&path).expect("the answer"))
        .expect("an answer is JSON");
    (path, record)
}

/// What a document is made of, without what it says: every key, and under each the
/// kind of value it holds.
fn shape(value: &Value) -> Value {
    match value {
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, value)| (key.clone(), shape(value)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.first().map(shape).into_iter().collect()),
        Value::String(_) => Value::String("string".to_owned()),
        Value::Number(_) => Value::String("number".to_owned()),
        Value::Bool(_) => Value::String("boolean".to_owned()),
        Value::Null => Value::Null,
    }
}

/// The stored answer `docs/contract.md` spells, which no consumer reads and this journey
/// holds the real one to.
fn documented_answer() -> Value {
    let contract = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/contract.md"),
    )
    .expect("the contract");
    let fixture = contract
        .split("**Where answers are stored.**")
        .nth(1)
        .and_then(|rest| rest.split("```json").nth(1))
        .and_then(|rest| rest.split("```").next())
        .expect("the documented answer");
    serde_json::from_str(fixture).expect("the documented answer is JSON")
}

#[test]
fn a_stored_answer_that_is_damaged_anothers_from_the_future_or_past_its_window_is_asked_again() {
    let estate = Estate::new();
    let world = estate.world();
    let open = estate.opened("feature/asked");
    let asked = |estate: &Estate, window: Option<&str>| {
        let mark = estate.mark();
        let entry = estate.sweep(window)[&open.branch].clone();
        assert_eq!(entry["reason"], "open-change-request", "{entry}");
        assert_eq!(entry["outcome"], "kept", "{entry}");
        estate.asked_since(mark).len()
    };
    assert_eq!(asked(&estate, None), 2, "merged, then open");
    assert_eq!(asked(&estate, None), 0);

    // What was stored is the document the contract spells, key for key.
    let (path, stored) = stored_answer(world);
    assert_eq!(shape(&stored), shape(&documented_answer()));
    assert_eq!(stored["format"], 1);
    assert_eq!(stored["key"]["branch"], open.branch.as_str());
    assert_eq!(stored["answer"]["open"]["answered"], "open");

    // Each of these is a record this build does not take: the host is asked, and what
    // it answers replaces the record, so the sweep after it asks nothing.
    let heard = stored["heard_at"].as_i64().expect("when it was heard");
    let another = |change: &dyn Fn(&mut Value)| {
        let mut record = stored.clone();
        change(&mut record);
        format!("{record}\n")
    };
    let refused: [(&str, String); 6] = [
        ("not a document", "{\"format\": 1, \"onevcs\"".to_owned()),
        (
            "another format",
            another(&|record| record["format"] = serde_json::json!(99)),
        ),
        (
            "another release's",
            another(&|record| record["onevcs"] = serde_json::json!("0.0.1")),
        ),
        (
            "a field this build has no word for",
            another(&|record| record["because"] = serde_json::json!("somebody said so")),
        ),
        (
            "heard after now",
            another(&|record| record["heard_at"] = serde_json::json!(heard + 3600)),
        ),
        (
            "about another change request",
            another(&|record| {
                record["key"]["change"] =
                    serde_json::json!("https://github.com/acme-corp/hosted/pull/99")
            }),
        ),
    ];
    for (what, text) in refused {
        std::fs::write(&path, text).expect("the record, rewritten");
        assert_eq!(asked(&estate, None), 2, "{what}");
        assert_eq!(asked(&estate, None), 0, "{what}: and stored again");
    }

    // An answer ten seconds old is inside a window of an hour and outside one of five
    // seconds: the window is a length of time, not a switch.
    std::fs::write(
        &path,
        another(&|record| record["heard_at"] = serde_json::json!(heard - 10)),
    )
    .expect("an older answer");
    assert_eq!(asked(&estate, Some("3600")), 0);
    assert_eq!(asked(&estate, Some("5")), 2);
}

#[test]
fn an_answer_that_cannot_be_stored_costs_only_its_reuse() {
    let estate = Estate::new();
    let world = estate.world();
    let open = estate.opened("feature/unstored");
    let sweep = |estate: &Estate| {
        let mark = estate.mark();
        let entry = estate.sweep(None)[&open.branch].clone();
        assert_eq!(entry["reason"], "open-change-request", "{entry}");
        assert_eq!(entry["outcome"], "kept", "{entry}");
        estate.asked_since(mark).len()
    };
    assert_eq!(sweep(&estate), 2);
    // The directory answers are kept in can no longer be written.
    let (path, _) = stored_answer(world);
    let answers = path.parent().expect("the directory").to_path_buf();
    std::fs::remove_file(&path).expect("the stored answer goes");
    let permissions = |mode| std::fs::Permissions::from_mode(mode);
    std::fs::set_permissions(&answers, permissions(0o555)).expect("a directory nobody writes");

    // Every sweep still decides the branch, exactly as it did — and asks, every time.
    assert_eq!(sweep(&estate), 2);
    assert_eq!(sweep(&estate), 2);
    assert_eq!(
        std::fs::read_dir(&answers).expect("the directory").count(),
        0,
        "nothing was stored"
    );

    std::fs::set_permissions(&answers, permissions(0o755)).expect("writable again");
    assert_eq!(sweep(&estate), 2);
    assert_eq!(sweep(&estate), 0);
}

#[test]
fn a_reuse_window_that_is_not_whole_seconds_within_two_hours_is_refused_naming_the_setting() {
    let estate = Estate::new();
    let world = estate.world();
    for window in ["-1", "7201", "soon", "1.5", ""] {
        let refused = world
            .onevcs()
            .env("ONEVCS_HOST_ANSWER_REUSE_SECONDS", window)
            .args(["retire-finished", "--repo", "hosted", "--json"])
            .output()
            .expect("the binary runs");
        assert_eq!(refused.status.code(), Some(2), "{window:?}");
        let said = String::from_utf8_lossy(&refused.stderr);
        assert!(
            said.contains("ONEVCS_HOST_ANSWER_REUSE_SECONDS")
                && said.contains("from 0 to 7200")
                && said.contains(&format!("{window:?}")),
            "{window:?}: {said}"
        );
    }
    // The longest window there is, and none at all, are both taken.
    for window in ["7200", "0"] {
        world
            .onevcs()
            .env("ONEVCS_HOST_ANSWER_REUSE_SECONDS", window)
            .args(["retire-finished", "--repo", "hosted", "--json"])
            .assert()
            .success();
    }
}
