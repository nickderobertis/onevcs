//! Publishing a branch again once its change request is open and verified.
//!
//! A `change-auto` publication that stops on a red required check has already pushed —
//! and so verified — its branch and opened its change request, and a host rerun can turn
//! that check green. Re-entering `publish-branch` for it resumes at the hosted checks:
//! no publication workspace, no `pre-push` hook, and the same lift and merge a first
//! publication makes once it has pushed. Anything the boundary it recorded names that
//! no longer reads back the same takes the whole path, exactly as a first publication.
//!
//! Every journey drives the compiled binary over a real bare origin and real clones;
//! the one substituted thing is the program that answers as `gh`, which `world.rs`
//! documents in full. The hook counts its own runs, which is what "no local
//! verification ran" is measured by, and a publication workspace is a directory under
//! `workspaces/publications/`, which is what "no workspace was allocated" is.
//!
//! The journeys about a base that moved — under an unchanged head, or under a boundary
//! some other input of which changed — are in-process instead, on the host from
//! `onevcs-testing`: whether the host requires an up-to-date branch is what decides
//! them, and supplying a host with that set is something only a caller embedding the
//! crate can do. The origin, the checkout and the hook are as real there.

// llmlint: ignore-file[e2e_not_mocked] the remote host's own decisioning — which change
// requests exist, what their checks say, whether a merge is allowed — is the one boundary
// an offline, credential-free gate cannot drive. `world.rs` installs a program that answers
// it as `gh` and substitutes nothing else, and the moved-base journeys take the host from
// `onevcs-testing` in its place: the origin is a real bare repository, the checkouts real
// clones, every publication a real `git push` through a real `pre-push` hook, and when the
// `gh` program merges a change it does so with real git against the same bare origin.

use std::path::PathBuf;

use onevcs::{ChangeId, Git, MergeOutcome, Providers, PublishOutcome};
use onevcs_testing::{HostState, MemoryHost};
use predicates::prelude::*;
use serde_json::Value;

use crate::drafts::{side_by_side, skipping_test, workflow, BY_DRAFT, ON_READY};
use crate::honesty::inhabit;
use crate::host::{Hosted, AUTOMATED, DIRECT, OPEN, REVIEWED};
use crate::library;
use crate::publish_branch::finished_hosted_branch;
use crate::registry::configure_rules;
use crate::support::{documented_default_prefix, documented_trailer};
use crate::world::{Check, World};

const BRANCH: &str = "feature/resumed";
const STREAM: &str = "publish-branch-feature-resumed";

/// One thing done to a verified publication between its red check and its re-entry,
/// named for the journey's messages.
type Between = (&'static str, fn(&Hosted));

fn required(conclusion: &'static str) -> Check {
    Check {
        name: "gate",
        status: "completed",
        conclusion: Some(conclusion),
        required: true,
    }
}

/// A `change-auto` identity whose branch was published once, verified by its hook, and
/// stopped on a red required check — the state the ticket's retry was in.
fn verified_and_red() -> Hosted {
    verified_and_red_under(AUTOMATED)
}

/// The same under any change policy: every one of them watches its checks as a draft,
/// so every one of them stops on a red required check with its change request open.
fn verified_and_red_under(policy: &str) -> Hosted {
    let hosted = Hosted::new(policy);
    counting_hook(&hosted, "the first gate");
    hosted.world.host_checks(&[required("failure")]);
    finished_hosted_branch(&hosted, BRANCH, "feat: add the resumed thing");
    publish(&hosted)
        .code(1)
        .stderr(predicate::str::contains("required check failed"));
    assert_eq!(hook_runs(&hosted), 1, "the first publication ran the hook");
    assert_eq!(publications(&hosted), 1, "and built one workspace");
    hosted
}

/// The repository's `pre-push` hook, counting each run in a file of its own. `label`
/// is part of the hook's text, so a different label is a different hook.
fn counting_hook(hosted: &Hosted, label: &str) {
    let counter = hosted.world.path("hook-runs");
    hosted.world.install_pre_push(
        &hosted.checkout,
        &format!("# {label}\necho ran >> '{}'", counter.display()),
    );
}

fn hook_runs(hosted: &Hosted) -> usize {
    std::fs::read_to_string(hosted.world.path("hook-runs"))
        .unwrap_or_default()
        .lines()
        .count()
}

/// How many publication workspaces exist under the state root.
fn publications(hosted: &Hosted) -> usize {
    std::fs::read_dir(hosted.world.home().join("workspaces/publications"))
        .map(|entries| entries.count())
        .unwrap_or(0)
}

/// The boundary records under the state root.
fn boundaries(hosted: &Hosted) -> Vec<PathBuf> {
    std::fs::read_dir(hosted.world.home().join("verified"))
        .map(|entries| {
            entries
                .map(|entry| entry.expect("an entry").path())
                .filter(|path| {
                    path.extension()
                        .is_some_and(|extension| extension == "json")
                })
                .collect()
        })
        .unwrap_or_default()
}

fn publish(hosted: &Hosted) -> assert_cmd::assert::Assert {
    hosted
        .world
        .onevcs()
        .args([
            "publish-branch",
            BRANCH,
            "--repo",
            &hosted.checkout.to_string_lossy(),
        ])
        .assert()
}

fn kinds(hosted: &Hosted) -> Vec<String> {
    hosted
        .world
        .events(STREAM)
        .iter()
        .map(|event| event["kind"].as_str().expect("a kind").to_owned())
        .collect()
}

/// The one boundary record `docs/contract.md` spells, as JSON.
fn documented_boundary() -> Value {
    documented("boundary record", |block| block.contains("\"base_commit\""))
}

/// The one `publication-resumed` payload `docs/contract.md` spells, as JSON.
fn documented_resumption() -> Value {
    documented("publication-resumed payload", |block| {
        block.contains("\"head\"") && !block.contains("\"base_commit\"")
    })
}

/// The one JSON block of the resumption amendment that `which` picks out — each names
/// the change request as `change_url` — parsed.
fn documented(what: &str, which: impl Fn(&str) -> bool) -> Value {
    let contract = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/contract.md"),
    )
    .expect("the contract");
    let blocks: Vec<&str> = contract
        .split("```json\n")
        .skip(1)
        .filter_map(|rest| rest.split("\n```").next())
        .filter(|block| block.contains("\"change_url\"") && which(block))
        .collect();
    assert_eq!(blocks.len(), 1, "the contract spells one {what}");
    serde_json::from_str(blocks[0]).unwrap_or_else(|_| panic!("the documented {what} is JSON"))
}

/// Push something onto the base from outside every verb here, as somebody else's
/// change request landing does.
fn land_on_base(hosted: &Hosted) {
    let elsewhere = hosted.world.clone_of(&hosted.origin, "elsewhere");
    hosted.world.commit_file(
        &elsewhere,
        "other.txt",
        "other\n",
        "feat: somebody else's change",
    );
    hosted
        .world
        .git(&elsewhere, &["push", "-q", "origin", "main"]);
}

#[test]
fn a_verified_change_whose_red_check_turns_green_is_resumed_and_merged() {
    let hosted = verified_and_red();

    // The boundary is one record outside the workspace, in the shape the contract
    // spells field for field.
    let [record] = boundaries(&hosted).try_into().expect("one boundary record");
    assert!(
        !record.starts_with(hosted.world.home().join("workspaces")),
        "the record lives outside every workspace: {}",
        record.display()
    );
    let written: Value =
        serde_json::from_str(&std::fs::read_to_string(&record).expect("a record")).expect("JSON");
    let documented = documented_boundary();
    let keys = |value: &Value| {
        value
            .as_object()
            .expect("an object")
            .keys()
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(keys(&written), keys(&documented), "{written}");
    let pushed = hosted
        .branch_on_origin(BRANCH)
        .expect("the branch is on origin");
    assert_eq!(written["tip"], pushed.as_str());
    assert_eq!(written["base"], "main");
    assert_eq!(
        written["base_commit"],
        hosted
            .world
            .git(&hosted.origin, &["rev-parse", "main"])
            .as_str()
    );
    assert_eq!(written["change"], "1");

    // The workspace that verified it is removed entirely, and the record outlives it.
    hosted
        .world
        .onevcs()
        .args(["sweep", "--min-age-hours", "0"])
        .assert()
        .success();
    assert_eq!(publications(&hosted), 0, "the sweep removed the workspace");
    assert!(
        record.exists(),
        "the boundary survives the workspace's removal"
    );

    // The host reruns the check, and it passes.
    hosted.world.host_checks(&[required("success")]);
    let before = kinds(&hosted).len();
    let resumed = publish(&hosted)
        .success()
        .stdout(predicate::str::contains("merged at"));
    assert_eq!(hook_runs(&hosted), 1, "no local verification ran again");
    assert_eq!(publications(&hosted), 0, "no workspace was allocated");
    let stderr = String::from_utf8_lossy(&resumed.get_output().stderr).into_owned();
    assert!(
        stderr.contains("resuming the verified publication"),
        "{stderr}"
    );
    let after: Vec<String> = kinds(&hosted).split_off(before);
    for kind in [
        "change-opened",
        "change-drafted",
        "change-check",
        "checks-settled",
        "draft-lifted",
        "merge-queued",
        "change-merged",
        "merge-completed",
    ] {
        assert!(after.iter().any(|seen| seen == kind), "{kind} in {after:?}");
    }
    for kind in ["push", "fetch"] {
        assert!(
            !after.iter().any(|seen| seen == kind),
            "no {kind}: {after:?}"
        );
    }
    assert_eq!(hosted.origin_log().len(), 2, "the host landed it");

    // The landing is recorded on the branch in the checkout that keeps it, and the
    // boundary of a change that landed is gone.
    let merged = hosted.world.git(&hosted.origin, &["rev-parse", "main"]);
    let recorded = hosted
        .world
        .git(&hosted.checkout, &["log", "--format=%B", "-1", BRANCH]);
    assert!(
        recorded.contains(&format!(
            "{} {merged}",
            documented_trailer("Landed-Commit", &documented_default_prefix())
        )),
        "{recorded:?}"
    );
    assert!(
        boundaries(&hosted).is_empty(),
        "a landed change keeps no boundary"
    );
}

/// The release targets the resumed landing below is asked about: one human step, so
/// `release status` and `release acknowledge` answer from the landing alone.
const RELEASES: &str = "version: 1\ndefault:\n  adoption: fast\nrepositories:\n  - match: {host: \
                        github.com, owner: acme-corp, name: hosted}\n    adoption: published\n    \
                        default_target: image\n    targets:\n      - {name: image, style: \
                        human-step, action: push the image}\n";

#[test]
fn a_resumed_landing_resolves_by_its_change_request_and_its_merge_commit() {
    // The incident's shape: a session's publication verified the branch and stopped on
    // a red check, so its own stream is the session's, and the `publish-branch` that
    // resumes it writes its change request and its landing into a stream of its own
    // that nothing before it wrote to.
    let hosted = Hosted::new(AUTOMATED);
    std::fs::write(hosted.world.home().join("releases.yml"), RELEASES)
        .expect("a release-targets file");
    counting_hook(&hosted, "the first gate");
    hosted.world.host_checks(&[required("failure")]);
    let token = hosted.change(BRANCH, "feat: add the resumed thing");
    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("required check failed"));
    hosted
        .world
        .onevcs()
        .args(["session", "close", &token])
        .assert()
        .success();
    assert!(
        !hosted
            .world
            .home()
            .join("streams")
            .join(format!("{STREAM}.ndjson"))
            .exists(),
        "nothing has written the branch's own stream yet"
    );
    let verified = hosted
        .branch_on_origin(BRANCH)
        .expect("the verified head is on origin");

    hosted.world.host_checks(&[required("success")]);
    let resumed = publish(&hosted)
        .success()
        .stdout(predicate::str::contains("merged at"));
    assert!(
        String::from_utf8_lossy(&resumed.get_output().stderr)
            .contains("resuming the verified publication"),
        "the publication was resumed rather than verified again"
    );
    assert_eq!(hook_runs(&hosted), 1, "no local verification ran again");

    // The fresh stream names the work before it names the change request: a
    // `publication-resumed` carrying the branch, the head verification passed at, the
    // base and the change request, under the identity the stream is labelled with —
    // and the `change-opened` after it is the one a first publication writes.
    let events = hosted.world.events(STREAM);
    let position = |kind: &str| {
        events
            .iter()
            .position(|event| event["kind"] == kind)
            .unwrap_or_else(|| panic!("the resumed publication recorded {kind}: {events:?}"))
    };
    let (resumed_at, opened_at) = (position("publication-resumed"), position("change-opened"));
    assert!(resumed_at < opened_at, "{events:?}");
    let (resumption, opened) = (&events[resumed_at], &events[opened_at]);
    let keys = |value: &Value| {
        let mut keys: Vec<String> = value
            .as_object()
            .expect("an object")
            .keys()
            .cloned()
            .collect();
        keys.sort();
        keys
    };
    assert_eq!(
        keys(&resumption["payload"]),
        keys(&documented_resumption()),
        "the payload is the one the contract spells: {resumption}"
    );
    assert_eq!(resumption["phase"], "review", "{resumption}");
    assert_eq!(resumption["payload"]["branch"], BRANCH, "{resumption}");
    assert_eq!(
        resumption["payload"]["head"],
        verified.as_str(),
        "{resumption}"
    );
    assert_eq!(resumption["payload"]["base"], "main", "{resumption}");
    assert_eq!(
        resumption["payload"]["change_url"], opened["payload"]["url"],
        "{resumption}"
    );
    assert!(
        resumption["labels"]["identity"].as_str().is_some()
            && resumption["labels"]["identity"] == opened["labels"]["identity"],
        "the stream names its repository: {resumption}"
    );
    let mut fields: Vec<&String> = opened["payload"]
        .as_object()
        .expect("a payload")
        .keys()
        .collect();
    fields.sort();
    assert_eq!(
        fields,
        ["author", "base", "host", "id", "url"],
        "change-opened is unchanged: {opened}"
    );
    let url = opened["payload"]["url"]
        .as_str()
        .expect("a change request URL")
        .to_owned();
    assert!(
        events
            .iter()
            .all(|event| event["kind"] != "push" && event["kind"] != "fetch"),
        "nothing was fetched or pushed: {events:?}"
    );
    let merged = hosted.world.git(&hosted.origin, &["rev-parse", "main"]);
    let merged = merged.trim();

    // Every spelling a consumer settles a landing with reaches the branch's work.
    for reference in [url.as_str(), merged] {
        let report = hosted
            .world
            .onevcs()
            .args(["status", reference, "--json"])
            .assert()
            .success();
        let report: Value =
            serde_json::from_slice(&report.get_output().stdout).expect("a status report");
        assert_eq!(report["branch"]["name"], BRANCH, "{reference}: {report}");
        assert_eq!(
            report["identity"]["key"], opened["labels"]["identity"],
            "{reference}: {report}"
        );
        assert_eq!(
            report["publication"]["landed"]["state"], "yes",
            "{reference}: {report}"
        );

        let release = hosted
            .world
            .onevcs()
            .args(["release", "status", reference, "--json"])
            .assert()
            .success();
        let release: Value =
            serde_json::from_slice(&release.get_output().stdout).expect("a release answer");
        assert_eq!(release["target"], "image", "{reference}: {release}");
    }
    // A person records the release against the change request, and the merge commit
    // then reads as released by it: both name the same landing.
    hosted
        .world
        .onevcs()
        .args([
            "release",
            "acknowledge",
            &url,
            "--target",
            "image",
            "--version",
            "1.2.3",
        ])
        .assert()
        .success();
    hosted
        .world
        .onevcs()
        .args([
            "release",
            "acknowledge",
            merged,
            "--target",
            "image",
            "--version",
            "1.2.3",
        ])
        .assert()
        .success();
    let released = hosted
        .world
        .onevcs()
        .args(["release", "status", merged, "--json"])
        .assert()
        .success();
    let released: Value =
        serde_json::from_slice(&released.get_output().stdout).expect("a release answer");
    assert_eq!(released["state"], "released", "{released}");
    assert_eq!(released["version"], "1.2.3", "{released}");
}

#[test]
fn a_resumed_publication_records_its_watch_as_the_next_attempt_and_no_local_gate() {
    // The first publication made two gate runs of one attempt: the push that ran the
    // hook, and the watch that went red. The resumed one runs no hook, so its watch is
    // the only gate it records — as the next attempt, on the same branch's stream.
    let hosted = verified_and_red();
    hosted.world.host_checks(&[required("success")]);
    publish(&hosted)
        .success()
        .stdout(predicate::str::contains("merged"));

    let runs: Vec<(String, String, u64, String)> = hosted
        .world
        .events_of(STREAM, "gate-run")
        .iter()
        .map(|run| {
            let payload = &run["payload"];
            (
                run["phase"].as_str().expect("a phase").to_owned(),
                payload["gate"].as_str().expect("a gate").to_owned(),
                payload["attempt"].as_u64().expect("an attempt"),
                payload["verdict"].as_str().expect("a verdict").to_owned(),
            )
        })
        .collect();
    let owned = |phase: &str, gate: &str, attempt: u64, verdict: &str| {
        (
            phase.to_owned(),
            gate.to_owned(),
            attempt,
            verdict.to_owned(),
        )
    };
    assert_eq!(
        runs,
        vec![
            owned("integrate", "pre-push", 1, "passed"),
            owned("review", "required-checks", 1, "failed"),
            owned("review", "required-checks", 2, "passed"),
        ]
    );
    assert_eq!(hook_runs(&hosted), 1, "the resumed publication ran no hook");
}

#[test]
fn a_red_check_on_resume_ends_the_publication_as_a_red_check_does() {
    let hosted = verified_and_red();
    hosted.world.host_checks(&[required("timed_out")]);
    let refused = publish(&hosted)
        .code(1)
        .stderr(predicate::str::contains("required check failed"))
        .stderr(predicate::str::contains("concluded timed_out"));
    assert_eq!(hook_runs(&hosted), 1, "no local verification ran again");
    assert_eq!(publications(&hosted), 1, "no workspace was allocated");
    refused.stderr(predicate::str::contains(
        "resuming the verified publication",
    ));
    assert_eq!(
        boundaries(&hosted).len(),
        1,
        "a red check keeps the boundary"
    );

    // …so a later green is still taken up where it stands.
    hosted.world.host_checks(&[required("success")]);
    publish(&hosted)
        .success()
        .stdout(predicate::str::contains("merged at"));
    assert_eq!(hook_runs(&hosted), 1);
    assert_eq!(publications(&hosted), 1);
}

#[test]
fn a_tip_base_or_verification_input_that_moved_takes_the_whole_path() {
    let moves: [Between; 3] = [
        ("the tip", |hosted| {
            let checkout = &hosted.checkout;
            hosted.world.git(checkout, &["checkout", "-q", BRANCH]);
            hosted
                .world
                .commit_file(checkout, "two.txt", "two\n", "feat: add a second thing");
            hosted.world.git(checkout, &["checkout", "-q", "main"]);
        }),
        // A moved base is the host's to judge, so this one is a host that requires an
        // up-to-date branch: the base has to be brought in.
        ("the base", |hosted| {
            hosted.world.host_requires_up_to_date("rulesets");
            land_on_base(hosted);
        }),
        ("the hook", |hosted| counting_hook(hosted, "a changed gate")),
    ];
    for (moved, change) in moves {
        let hosted = verified_and_red();
        change(&hosted);
        // The whole path pushes again — a new tip, or the base merged in — and the host
        // follows the change request's head to it, as GitHub does.
        hosted.world.host_notices_the_push_after(0);
        hosted.world.host_checks(&[required("success")]);
        let assert = publish(&hosted)
            .success()
            .stdout(predicate::str::contains("merged at"));
        let stderr = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
        assert!(stderr.contains("cannot be resumed"), "{moved}: {stderr}");
        assert!(
            !stderr.contains("resuming the verified"),
            "{moved}: {stderr}"
        );
        assert_eq!(hook_runs(&hosted), 2, "{moved}: verification ran again");
        assert_eq!(publications(&hosted), 2, "{moved}: a workspace was built");
    }
}

/// A first publication that could not record its boundary still ends as it would have,
/// says so, and leaves a re-entry nothing to resume, so the re-entry verifies again and
/// lands the change.
fn unrecorded_publication_is_verified_again(hosted: &Hosted, warning: &str) {
    hosted.world.host_checks(&[required("failure")]);
    finished_hosted_branch(hosted, BRANCH, "feat: add the resumed thing");
    publish(hosted)
        .code(1)
        .stderr(predicate::str::contains("required check failed"))
        .stderr(predicate::str::contains(warning));
    assert_eq!(hook_runs(hosted), 1, "the first publication ran the hook");
    assert!(boundaries(hosted).is_empty(), "no boundary was recorded");

    hosted.world.host_checks(&[required("success")]);
    let assert = publish(hosted)
        .success()
        .stdout(predicate::str::contains("merged at"));
    let stderr = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
    assert!(!stderr.contains("resuming the verified"), "{stderr}");
    assert_eq!(hook_runs(hosted), 2, "verification ran again");
    assert_eq!(publications(hosted), 2, "a workspace was built");
    assert_eq!(hosted.origin_log().len(), 2, "the host landed it");
}

#[test]
fn a_boundary_whose_verification_inputs_cannot_be_read_is_not_recorded_and_not_resumed() {
    let hosted = Hosted::new(AUTOMATED);
    counting_hook(&hosted, "the first gate");
    // A file in the installed hooks directory nobody may read: git still runs the
    // `pre-push` hook beside it, and what verified the branch cannot be digested.
    let hooks = hosted
        .world
        .path(format!(
            "hooks-{}",
            hosted
                .checkout
                .file_name()
                .expect("a name")
                .to_string_lossy()
        ))
        .join("notes");
    std::fs::write(&hooks, "kept by somebody else\n").expect("a file");
    std::fs::set_permissions(&hooks, std::os::unix::fs::PermissionsExt::from_mode(0o000))
        .expect("permissions");
    unrecorded_publication_is_verified_again(&hosted, "could not be read back");
}

#[test]
fn a_boundary_that_cannot_be_written_is_said_and_the_publication_ends_as_it_would() {
    let hosted = with_unwritable_records();
    unrecorded_publication_is_verified_again(&hosted, "could not be recorded");
    assert!(
        hosted.world.home().join("verified").is_file(),
        "nothing replaced what stood where the records go"
    );
}

/// A host whose records directory is a file, so no boundary can be written under it.
fn with_unwritable_records() -> Hosted {
    let hosted = Hosted::new(AUTOMATED);
    counting_hook(&hosted, "the first gate");
    std::fs::create_dir_all(hosted.world.home()).expect("a state root");
    std::fs::write(hosted.world.home().join("verified"), "not a directory\n").expect("a file");
    hosted
}

#[test]
fn a_base_that_moved_while_it_was_verified_is_recorded_as_verified_and_not_resumed() {
    let hosted = Hosted::new(AUTOMATED);
    let verified_base = hosted.world.git(&hosted.origin, &["rev-parse", "main"]);
    // Somebody else's change lands on the base while the gate runs: after the
    // publication fetched what it verifies against, before its boundary is recorded.
    let elsewhere = hosted.world.clone_of(&hosted.origin, "elsewhere");
    hosted.world.commit_file(
        &elsewhere,
        "other.txt",
        "other\n",
        "feat: somebody else's change",
    );
    let landed = hosted.world.path("landed");
    let counter = hosted.world.path("hook-runs");
    hosted.world.install_pre_push(
        &hosted.checkout,
        &format!(
            "echo ran >> '{counter}'\n\
             if [ ! -e '{landed}' ]; then\n\
             \x20 touch '{landed}'\n\
             \x20 env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE \
             git -C '{elsewhere}' push -q origin main\n\
             fi",
            counter = counter.display(),
            landed = landed.display(),
            elsewhere = elsewhere.display(),
        ),
    );
    hosted.world.host_checks(&[required("failure")]);
    finished_hosted_branch(&hosted, BRANCH, "feat: add the resumed thing");
    publish(&hosted)
        .code(1)
        .stderr(predicate::str::contains("required check failed"));
    assert_eq!(hook_runs(&hosted), 1, "the first publication ran the hook");
    let moved_base = hosted.world.git(&hosted.origin, &["rev-parse", "main"]);
    assert_ne!(moved_base, verified_base, "the base moved during the gate");

    let [record] = boundaries(&hosted).try_into().expect("one boundary record");
    let written: Value =
        serde_json::from_str(&std::fs::read_to_string(&record).expect("a record")).expect("JSON");
    assert_eq!(
        written["base_commit"],
        verified_base.as_str(),
        "the record names the base the gate verified against, not where it moved"
    );

    // A host that requires an up-to-date branch, so the base that moved has to be
    // brought in rather than left to the host's merge.
    hosted.world.host_requires_up_to_date("rulesets");
    hosted.world.host_notices_the_push_after(0);
    hosted.world.host_checks(&[required("success")]);
    let assert = publish(&hosted)
        .success()
        .stdout(predicate::str::contains("merged at"));
    let stderr = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
    assert!(stderr.contains("cannot be resumed"), "{stderr}");
    assert!(!stderr.contains("resuming the verified"), "{stderr}");
    assert_eq!(hook_runs(&hosted), 2, "verification ran again");
    assert_eq!(publications(&hosted), 2, "a workspace was built");
}

#[test]
fn a_change_that_closed_landed_or_was_retargeted_or_an_unreadable_record_takes_the_whole_path() {
    let cases: [Between; 5] = [
        ("closed", |hosted| hosted.world.close_change_request(1)),
        ("retargeted", |hosted| {
            let elsewhere = hosted.world.clone_of(&hosted.origin, "release");
            hosted
                .world
                .git(&elsewhere, &["push", "-q", "origin", "main:release"]);
            hosted
                .world
                .on_the_host(&["pr", "edit", "1", "--base", "release"]);
        }),
        ("landed", |hosted| {
            hosted.world.on_the_host(&["pr", "ready", "1"]);
            hosted.world.on_the_host(&["pr", "merge", "1", "--squash"]);
        }),
        // llmlint: ignore-block[tests_mirror_real_usage] a torn record is a fact about the
        // host — a disk that filled, a hand edit, a build that wrote another shape — and no
        // verb can produce one, because every write of a record is a whole-file atomic
        // replace. What is driven over it is the real binary, which must read it as a
        // boundary that does not hold.
        ("unreadable", |hosted| {
            let [record] = boundaries(hosted).try_into().expect("one boundary record");
            std::fs::write(record, "{\"identity\": ").expect("a torn record");
        }),
        ("malformed", |hosted| {
            let [record] = boundaries(hosted).try_into().expect("one boundary record");
            let mut written: Value =
                serde_json::from_str(&std::fs::read_to_string(&record).expect("a record"))
                    .expect("JSON");
            written["base"] = Value::from("--upload-pack=touch pwned");
            written["base_commit"] = Value::from("HEAD");
            std::fs::write(record, written.to_string()).expect("a rewritten record");
        }),
        // llmlint: ignore-end[tests_mirror_real_usage]
    ];
    for (case, change) in cases {
        let hosted = verified_and_red();
        // What moves a retargeted change request back onto the base it was verified
        // against, where the whole path finds it.
        let _moves = (case == "retargeted").then(|| hosted.world.serve_reviews("acme-corp/hosted"));
        change(&hosted);
        hosted.world.host_checks(&[required("success")]);
        let output = hosted
            .world
            .onevcs()
            .args([
                "publish-branch",
                BRANCH,
                "--repo",
                &hosted.checkout.to_string_lossy(),
            ])
            .output()
            .expect("the binary runs");
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(output.status.success(), "{case}: {output:?}");
        assert!(stderr.contains("cannot be resumed"), "{case}: {stderr}");
        assert!(
            !stderr.contains("resuming the verified"),
            "{case}: {stderr}"
        );
        if case == "malformed" {
            // Refused where it is read, before git or the host is handed either value.
            assert!(
                stderr.contains("records a base that is not one"),
                "{case}: {stderr}"
            );
        }
        assert_eq!(publications(&hosted), 2, "{case}: a workspace was built");
        if case == "retargeted" {
            assert_eq!(
                hosted.world.change_request(1)["PR_BASE"],
                "main",
                "{stderr}"
            );
            assert_eq!(
                hosted
                    .world
                    .host_calls()
                    .iter()
                    .filter(|call| call.starts_with("pr create "))
                    .count(),
                1,
                "{case}: no second change request: {stderr}"
            );
        }
    }
}

#[test]
fn a_verified_change_beside_another_open_from_its_head_is_not_resumed_and_both_are_named() {
    // The verified change request is still open, at the commit it verified, into the base
    // it was verified against — and somebody opened a second one from the same head. One
    // head carries one change request, so neither is resumed into: the whole path refuses
    // by both names, and opens nothing.
    let hosted = verified_and_red();
    let elsewhere = hosted.world.clone_of(&hosted.origin, "release");
    hosted
        .world
        .git(&elsewhere, &["push", "-q", "origin", "main:release"]);
    hosted.world.on_the_host(&[
        "pr",
        "create",
        "--repo",
        "acme-corp/hosted",
        "--head",
        BRANCH,
        "--base",
        "release",
        "--title",
        "feat: the resumed thing, again",
        "--body",
        "",
    ]);
    hosted.world.host_checks(&[required("success")]);
    let opened = |hosted: &Hosted| {
        hosted
            .world
            .host_calls()
            .iter()
            .filter(|call| call.starts_with("pr create "))
            .count()
    };
    let before = opened(&hosted);

    let output = hosted
        .world
        .onevcs()
        .args([
            "publish-branch",
            BRANCH,
            "--repo",
            &hosted.checkout.to_string_lossy(),
        ])
        .output()
        .expect("the binary runs");

    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(!output.status.success(), "{output:?}");
    assert!(
        stderr.contains("cannot be resumed")
            && stderr.contains("more than one open change request"),
        "{stderr}"
    );
    assert!(!stderr.contains("resuming the verified"), "{stderr}");
    for url in [
        "https://github.com/acme-corp/hosted/pull/1",
        "https://github.com/acme-corp/hosted/pull/2",
    ] {
        assert!(stderr.contains(url), "the refusal names {url}: {stderr}");
    }
    assert_eq!(opened(&hosted), before, "nothing was opened: {stderr}");
    assert_eq!(hosted.world.change_request(1)["PR_BASE"], "main");
    assert_eq!(hosted.world.change_request(2)["PR_BASE"], "release");
}

#[test]
fn every_change_policy_is_resumed_into_the_outcome_it_reaches_once_verified() {
    // The boundary is recorded wherever a change request is open on a verified push, so
    // every change policy is resumed — and each ends where its own first publication
    // ends once its checks are green: lifted and left open, kept for review, or merged.
    for (policy, outcome, event) in [
        (OPEN, "change request open at", "draft-lifted"),
        (
            REVIEWED,
            "kept as a draft for its user's review",
            "draft-kept-for-review",
        ),
        (DIRECT, "merged at", "change-merged"),
    ] {
        let hosted = verified_and_red_under(policy);
        hosted.world.host_checks(&[required("success")]);
        let before = kinds(&hosted).len();
        let resumed = publish(&hosted)
            .success()
            .stdout(predicate::str::contains(outcome));
        assert_eq!(
            hook_runs(&hosted),
            1,
            "{policy}: no local verification ran again"
        );
        assert_eq!(
            publications(&hosted),
            1,
            "{policy}: no workspace was allocated"
        );
        let stderr = String::from_utf8_lossy(&resumed.get_output().stderr).into_owned();
        assert!(
            stderr.contains("resuming the verified publication"),
            "{policy}: {stderr}"
        );
        let after: Vec<String> = kinds(&hosted).split_off(before);
        assert!(
            after.iter().any(|seen| seen == event),
            "{policy}: {after:?}"
        );
        assert!(
            !after.iter().any(|seen| seen == "push"),
            "{policy}: {after:?}"
        );
    }
}

#[test]
fn a_change_whose_head_moved_on_the_host_takes_the_whole_path() {
    // The checkout's branch, the base and every input still read back the same; what
    // moved is the change request itself — somebody pushed onto the branch on the host,
    // so its checks are about a commit nothing here verified.
    let hosted = verified_and_red();
    hosted.world.host_notices_the_push_after(0);
    let elsewhere = hosted.world.clone_of(&hosted.origin, "elsewhere");
    hosted.world.git(
        &elsewhere,
        &["checkout", "-q", "-b", BRANCH, &format!("origin/{BRANCH}")],
    );
    hosted.world.commit_file(
        &elsewhere,
        "pushed.txt",
        "pushed\n",
        "feat: pushed on the host",
    );
    hosted
        .world
        .git(&elsewhere, &["push", "-q", "origin", BRANCH]);
    hosted.world.host_checks(&[required("success")]);

    let output = hosted
        .world
        .onevcs()
        .args([
            "publish-branch",
            BRANCH,
            "--repo",
            &hosted.checkout.to_string_lossy(),
        ])
        .output()
        .expect("the binary runs");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(publications(&hosted), 2, "a workspace was built: {stderr}");
    assert!(
        stderr.contains("cannot be resumed") && stderr.contains("at the commit it verified"),
        "the head that moved is what is named: {stderr}"
    );
    assert!(!stderr.contains("resuming the verified"), "{stderr}");
}

#[test]
fn a_resumed_publication_whose_head_moved_after_its_checks_settled_is_not_merged() {
    // The resumption is taken, its checks settle green, and then — before the merge the
    // turn would ask for — somebody pushes onto the branch on the host. Re-verified under
    // the turn, the head is not the one that settled; a resumed publication has no
    // workspace of its own to sync it in, so it ends naming how to publish it again.
    let hosted = verified_and_red_under(DIRECT);
    hosted.world.host_checks(&[required("success")]);
    let read = hosted
        .world
        .host_calls()
        .iter()
        .filter(|call| call.contains("/check-runs?per_page"))
        .count();
    let elsewhere = hosted.world.path("elsewhere");
    // The resumption's settlement is the next reading; its re-verification the one after.
    hosted.world.host_acts_at_reading(
        read + 2,
        &format!(
            "set -e\ngit clone -q \"$ORIGIN\" '{dir}'\n\
             git -C '{dir}' checkout -q {BRANCH}\n\
             printf 'pushed\\n' > '{dir}/pushed.txt'\n\
             git -C '{dir}' add pushed.txt\n\
             git -C '{dir}' commit -q -m 'feat: pushed on the host'\n\
             git -C '{dir}' push -q origin {BRANCH}\n",
            dir = elsewhere.display(),
        ),
    );
    let verified = hosted
        .branch_on_origin(BRANCH)
        .expect("the verified branch");
    let base = hosted.origin_log();

    let output = hosted
        .world
        .onevcs()
        .args([
            "publish-branch",
            BRANCH,
            "--repo",
            &hosted.checkout.to_string_lossy(),
        ])
        .output()
        .expect("the binary runs");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(stderr.contains("resuming the verified"), "{stderr}");
    assert_eq!(output.status.code(), Some(3), "a sync conflict: {stderr}");
    assert!(
        stderr.contains("resumed a verified branch")
            && stderr.contains(&verified)
            && stderr.contains("onevcs publish-branch"),
        "{stderr}"
    );
    assert_eq!(hosted.origin_log(), base, "nothing reached the base");
    assert_ne!(
        hosted.branch_on_origin(BRANCH).as_deref(),
        Some(verified.as_str()),
        "the branch moved on the host"
    );
    assert!(
        !kinds(&hosted).iter().any(|kind| kind == "change-merged"),
        "nothing merged"
    );
}

#[test]
fn an_identity_whose_rules_now_publish_local_direct_takes_the_whole_path() {
    // The rules file is the operator's to change, and a change request is no longer
    // what this identity lands through: there is nothing to resume, and the whole path
    // lands the branch locally through the hook, as a first publication would.
    let hosted = verified_and_red();
    configure_rules(
        &hosted.world,
        "version: 3\nrules: []\ndefault: {publication: local-direct, approvals: none}\n",
    );
    let output = hosted
        .world
        .onevcs()
        .args([
            "publish-branch",
            BRANCH,
            "--repo",
            &hosted.checkout.to_string_lossy(),
        ])
        .output()
        .expect("the binary runs");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "{output:?}");
    assert!(
        stderr.contains("cannot be resumed — this identity now publishes local-direct"),
        "{stderr}"
    );
    assert!(!stderr.contains("resuming the verified"), "{stderr}");
    assert_eq!(hook_runs(&hosted), 2, "verification ran again");
    assert_eq!(publications(&hosted), 2, "a workspace was built");
    assert!(boundaries(&hosted).is_empty(), "the boundary was forgotten");
}

#[test]
fn a_change_the_whole_path_adopted_records_its_new_boundary_and_is_resumed_from_it() {
    // The branch moves after a red check, so the next publication verifies it again and
    // adopts the change request it already has — and the check is red again. What that
    // publication records is the adopted change at the tip it just verified, which the
    // next re-entry resumes from.
    let hosted = verified_and_red();
    let checkout = &hosted.checkout;
    hosted.world.git(checkout, &["checkout", "-q", BRANCH]);
    hosted
        .world
        .commit_file(checkout, "two.txt", "two\n", "feat: add a second thing");
    hosted.world.git(checkout, &["checkout", "-q", "main"]);
    hosted.world.host_notices_the_push_after(0);
    publish(&hosted)
        .code(1)
        .stderr(predicate::str::contains("cannot be resumed"))
        .stderr(predicate::str::contains("required check failed"));
    assert_eq!(hook_runs(&hosted), 2, "the moved branch was verified again");

    let [record] = boundaries(&hosted).try_into().expect("one boundary record");
    let written: Value =
        serde_json::from_str(&std::fs::read_to_string(&record).expect("a record")).expect("JSON");
    assert_eq!(
        written["change"], "1",
        "the adopted change request: {written}"
    );
    assert_eq!(
        written["tip"],
        hosted
            .branch_on_origin(BRANCH)
            .expect("the branch is on origin")
            .as_str(),
        "at the tip the second publication verified: {written}"
    );

    hosted.world.host_checks(&[required("success")]);
    publish(&hosted)
        .success()
        .stdout(predicate::str::contains("merged at"))
        .stderr(predicate::str::contains(
            "resuming the verified publication",
        ));
    assert_eq!(hook_runs(&hosted), 2, "no local verification ran again");
    assert_eq!(publications(&hosted), 2, "no workspace was allocated");
}

/// The branch the journeys over a supplied host publish, and the stream it records on.
const MOVED: &str = "feature/base-moved";
const MOVED_STREAM: &str = "publish-branch-feature-base-moved";

/// A `change-auto` identity's finished branch, published once through the host from
/// `onevcs-testing` — verified by its counting hook, its change request opened — and
/// stopped on a red required check. Hands back the host to re-enter it on, seeded with
/// what the first publication left there, its check turned green and the change
/// request's head at the commit that was pushed, which is what the host would hold.
///
/// The repository side is real: a bare origin, the registered checkout, the hook git
/// runs at the push. Only the host is supplied, because only a caller embedding the
/// crate can set a host's merge policy per journey.
fn verified_and_red_on_a_supplied_host(world: &World) -> HostState {
    verified_and_red_on_a_supplied_host_under(world, AUTOMATED)
}

fn verified_and_red_on_a_supplied_host_under(world: &World, rules: &str) -> HostState {
    let (_origin, _identity) = library::hosted(world, rules);
    let counter = world.path("hook-runs");
    world.install_pre_push(
        &world.path("hosted"),
        &format!("echo ran >> '{}'", counter.display()),
    );
    let session = library::worked(world, MOVED);
    onevcs::close_session(&Providers::real(), &session.token).expect("the session closes");

    let host = MemoryHost::seeded(HostState {
        authenticated_user: "tester".to_owned(),
        checks: [(ChangeId("1".to_owned()), vec![host_check("failure")])]
            .into_iter()
            .collect(),
        ..HostState::default()
    });
    let first = publish_through(&host);
    assert!(
        matches!(first, Err(onevcs::Error::ChecksFailed { .. })),
        "the first publication stops on its red check: {first:?}"
    );
    assert_eq!(
        runs_of_the_hook(world),
        1,
        "the first publication ran the hook"
    );
    assert_eq!(pushes(world), 1, "and pushed once");

    let mut state = host.state();
    state.changes[0].head_sha = onevcs::Sha(verified_tip(world));
    state
        .checks
        .insert(ChangeId("1".to_owned()), vec![host_check("success")]);
    state
}

fn host_check(conclusion: &str) -> onevcs::Check {
    onevcs::Check {
        name: "gate".to_owned(),
        status: "completed".to_owned(),
        conclusion: Some(conclusion.to_owned()),
        required: true,
        head: None,
        url: None,
        started_at: None,
        completed_at: None,
    }
}

fn publish_through(hosting: &dyn onevcs::Hosting) -> onevcs::Result<PublishOutcome> {
    onevcs::publish_branch(
        &Providers { vcs: &Git, hosting },
        &onevcs::BranchPublishRequest {
            repo: PathBuf::from("hosted"),
            branch: MOVED.to_owned(),
            title: None,
            body: None,
            policy: None,
            term_scope: Default::default(),
        },
    )
}

/// The commit the first publication pushed and verified: the branch's tip on origin.
fn verified_tip(world: &World) -> String {
    library::origin_tip(world, &world.path("hosted.git"), MOVED).expect("the branch is on origin")
}

fn runs_of_the_hook(world: &World) -> usize {
    std::fs::read_to_string(world.path("hook-runs"))
        .unwrap_or_default()
        .lines()
        .count()
}

/// The publishing pushes the branch's stream records — one per verification git ran.
fn pushes(world: &World) -> usize {
    world.events_of(MOVED_STREAM, "push").len()
}

/// The checkout's own branches and remote-tracking refs.
fn checkout_refs(world: &World) -> String {
    world.git(
        &world.path("hosted"),
        &["for-each-ref", "refs/heads", "refs/remotes"],
    )
}

fn workspaces(world: &World) -> usize {
    std::fs::read_dir(world.home().join("workspaces/publications"))
        .map(|entries| entries.count())
        .unwrap_or(0)
}

/// Land somebody else's commit on the base, writing `file`.
fn base_moves(world: &World, file: &str) -> String {
    let origin = world.path("hosted.git");
    let elsewhere = world.clone_of(&origin, "elsewhere");
    world.commit_file(&elsewhere, file, "other\n", "feat: somebody else's change");
    world.git(&elsewhere, &["push", "-q", "origin", "main"]);
    library::origin_tip(world, &origin, "main").expect("the base")
}

/// The `pre-push` verifications the branch's stream records as having run.
fn pre_push_gate_runs(world: &World) -> usize {
    world
        .events_of(MOVED_STREAM, "gate-run")
        .iter()
        .filter(|event| event["payload"]["gate"] == "pre-push")
        .count()
}

fn base_merge_decisions(world: &World) -> Vec<String> {
    world
        .events_of(MOVED_STREAM, "base-merge")
        .iter()
        .map(|event| {
            event["payload"]["decision"]
                .as_str()
                .expect("a decision")
                .to_owned()
        })
        .collect()
}

#[test]
fn an_unchanged_green_change_whose_base_moved_is_resumed_where_the_host_merges_it_as_it_stands() {
    let world = World::new();
    inhabit(&world);
    let state = verified_and_red_on_a_supplied_host(&world);
    let verified = verified_tip(&world);
    let workspaces_before = workspaces(&world);
    base_moves(&world, "other.txt");
    // The host requires no up-to-date branch, and the moved base merges cleanly.
    let host = MemoryHost::seeded(HostState {
        up_to_date_required: false,
        ..state
    });

    let mut resumed = None;
    let stderr = library::stderr_of(|| resumed = Some(publish_through(&host)));
    let resumed = resumed.expect("the publication ran");
    assert!(
        matches!(resumed, Ok(PublishOutcome::Merged(_))),
        "{resumed:?}\n{stderr}"
    );
    assert!(stderr.contains("resuming the verified"), "{stderr}");
    assert!(stderr.contains("has moved"), "{stderr}");
    assert!(!stderr.contains("cannot be resumed"), "{stderr}");

    assert_eq!(
        verified_tip(&world),
        verified,
        "no new head was pushed: the origin holds the verified head"
    );
    assert_eq!(pushes(&world), 1, "the stream records no second push");
    assert_eq!(runs_of_the_hook(&world), 1, "no local verification ran");
    assert_eq!(
        workspaces(&world),
        workspaces_before,
        "no publication workspace or clone was cut"
    );
    assert_eq!(
        base_merge_decisions(&world).last().map(String::as_str),
        Some("skipped"),
        "the resume records the moved base left to the host"
    );
    // A moved base is still a resumption, recorded before the change request it names.
    let recorded: Vec<Value> = world.events(MOVED_STREAM);
    let resumed_at = recorded
        .iter()
        .rposition(|event| event["kind"] == "publication-resumed")
        .expect("the resume records its resumption");
    assert_eq!(recorded[resumed_at]["payload"]["head"], verified.as_str());
    assert!(
        recorded[resumed_at..]
            .iter()
            .any(|event| event["kind"] == "change-opened"),
        "{recorded:?}"
    );

    let after = host.state();
    assert!(
        after
            .ledger
            .iter()
            .any(|call| call.method == "requires_up_to_date"),
        "the host's merge policy was asked: {:?}",
        after.ledger
    );
    assert_eq!(
        after.changes[0].head_sha.0, verified,
        "the change request lands at the head that was verified"
    );
    assert!(
        matches!(
            after.merges.get(&ChangeId("1".to_owned())),
            Some(MergeOutcome::Merged(_))
        ),
        "{:?}",
        after.merges
    );
}

#[test]
fn a_moved_base_the_host_requires_brought_in_is_integrated_and_verified_again() {
    let world = World::new();
    inhabit(&world);
    let state = verified_and_red_on_a_supplied_host(&world);
    let verified = verified_tip(&world);
    let workspaces_before = workspaces(&world);
    let base = base_moves(&world, "other.txt");
    let host = MemoryHost::seeded(HostState {
        up_to_date_required: true,
        ..state
    });

    let mut published = None;
    let stderr = library::stderr_of(|| published = Some(publish_through(&host)));
    let published = published.expect("the publication ran");
    assert!(
        matches!(published, Ok(PublishOutcome::Merged(_))),
        "{published:?}\n{stderr}"
    );
    assert!(
        stderr.contains("cannot be resumed")
            && stderr.contains("requires a branch to be up to date"),
        "{stderr}"
    );
    assert!(!stderr.contains("resuming the verified"), "{stderr}");

    let pushed = verified_tip(&world);
    assert_ne!(pushed, verified, "a new head was pushed");
    assert_eq!(
        world
            .git_raw(
                &world.path("hosted"),
                &["merge-base", "--is-ancestor", &base, &pushed]
            )
            .status
            .code(),
        Some(0),
        "the new head carries the moved base"
    );
    assert_eq!(pushes(&world), 2, "the stream records the second push");
    assert_eq!(runs_of_the_hook(&world), 2, "verification ran again");
    assert_eq!(
        workspaces(&world),
        workspaces_before + 1,
        "the whole path cut a workspace"
    );
}

#[test]
fn a_moved_base_that_conflicts_with_the_head_takes_the_whole_path() {
    let world = World::new();
    inhabit(&world);
    let state = verified_and_red_on_a_supplied_host(&world);
    let verified = verified_tip(&world);
    let workspaces_before = workspaces(&world);
    // The branch wrote `one.txt`; the base now writes it differently.
    base_moves(&world, "one.txt");
    let host = MemoryHost::seeded(HostState {
        up_to_date_required: false,
        ..state
    });

    let mut published = None;
    let stderr = library::stderr_of(|| published = Some(publish_through(&host)));
    let published = published.expect("the publication ran");
    assert!(
        matches!(published, Err(onevcs::Error::SyncConflict { .. })),
        "the whole path merges the base and meets its conflict: {published:?}\n{stderr}"
    );
    assert!(
        stderr.contains("cannot be resumed") && stderr.contains("conflicts with the branch"),
        "{stderr}"
    );
    assert!(!stderr.contains("resuming the verified"), "{stderr}");
    assert_eq!(
        workspaces(&world),
        workspaces_before + 1,
        "the whole path cut a workspace"
    );
    assert_eq!(
        base_merge_decisions(&world).last().map(String::as_str),
        Some("merged"),
        "the whole path decided to merge the base"
    );
    assert_eq!(
        verified_tip(&world),
        verified,
        "nothing conflicted was pushed"
    );
    assert_eq!(pushes(&world), 1);
}

#[test]
fn a_head_changed_since_its_boundary_is_verified_again_whatever_the_host_allows() {
    let world = World::new();
    inhabit(&world);
    let state = verified_and_red_on_a_supplied_host(&world);
    let verified = verified_tip(&world);
    base_moves(&world, "other.txt");
    let checkout = world.path("hosted");
    world.git(&checkout, &["checkout", "-q", MOVED]);
    world.commit_file(&checkout, "two.txt", "two\n", "feat: a second thing");
    world.git(&checkout, &["checkout", "-q", "main"]);
    let host = MemoryHost::seeded(HostState {
        up_to_date_required: false,
        ..state
    });

    let mut published = None;
    let stderr = library::stderr_of(|| published = Some(publish_through(&host)));
    let published = published.expect("the publication ran");
    assert!(
        matches!(published, Ok(PublishOutcome::Merged(_))),
        "{published:?}\n{stderr}"
    );
    assert!(
        stderr.contains("cannot be resumed — the branch has moved"),
        "{stderr}"
    );
    assert_ne!(
        verified_tip(&world),
        verified,
        "the changed head was pushed"
    );
    assert_eq!(pushes(&world), 2);
    assert_eq!(runs_of_the_hook(&world), 2, "verification ran again");
}

/// Publish through `host`, and hold it to having verified again: a second push, a
/// second run of the hook, and the reason the boundary did not hold on stderr.
fn verified_again_through(world: &World, host: &MemoryHost, because: &str) {
    let mut published = None;
    let stderr = library::stderr_of(|| published = Some(publish_through(host)));
    let published = published.expect("the publication ran");
    assert!(
        matches!(published, Ok(PublishOutcome::Merged(_))),
        "{published:?}\n{stderr}"
    );
    assert!(
        stderr.contains("cannot be resumed") && stderr.contains(because),
        "{stderr}"
    );
    assert!(!stderr.contains("resuming the verified"), "{stderr}");
    assert_eq!(pushes(world), 2, "the stream records the second push");
    assert_eq!(runs_of_the_hook(world), 2, "verification ran again");
}

#[test]
fn a_moved_base_under_base_merge_always_is_integrated_whatever_the_host_allows() {
    let world = World::new();
    inhabit(&world);
    let state = verified_and_red_on_a_supplied_host_under(
        &world,
        "{publication: change-auto, approvals: none, base_merge: always}",
    );
    base_moves(&world, "other.txt");
    let host = MemoryHost::seeded(HostState {
        up_to_date_required: false,
        ..state
    });
    verified_again_through(&world, &host, "base_merge is always");
}

#[test]
fn a_base_that_moved_onto_a_commit_the_head_already_carries_is_resumed() {
    let world = World::new();
    inhabit(&world);
    let state = verified_and_red_on_a_supplied_host(&world);
    let verified = verified_tip(&world);
    // Somebody fast-forwards the base onto the verified head itself.
    let elsewhere = world.clone_of(&world.path("hosted.git"), "elsewhere");
    world.git(
        &elsewhere,
        &[
            "push",
            "-q",
            "origin",
            &format!("{verified}:refs/heads/main"),
        ],
    );
    let host = MemoryHost::seeded(HostState {
        up_to_date_required: true,
        ..state
    });

    let mut resumed = None;
    let stderr = library::stderr_of(|| resumed = Some(publish_through(&host)));
    let resumed = resumed.expect("the publication ran");
    assert!(
        matches!(resumed, Ok(PublishOutcome::Merged(_))),
        "{resumed:?}\n{stderr}"
    );
    assert!(
        stderr.contains("resuming the verified") && stderr.contains("already carries"),
        "even a host requiring an up-to-date branch has nothing to bring in: {stderr}"
    );
    assert_eq!(verified_tip(&world), verified, "no new head was pushed");
    assert_eq!(pushes(&world), 1);
    assert_eq!(runs_of_the_hook(&world), 1, "no local verification ran");
}

#[test]
fn a_moved_base_whose_objects_cannot_be_fetched_takes_the_whole_path() {
    let world = World::new();
    inhabit(&world);
    let state = verified_and_red_on_a_supplied_host(&world);
    let moved = base_moves(&world, "other.txt");
    // The origin serves every request but the one fetching the moved base by its id —
    // an `upload-pack` that refuses when the `git` that started it names that commit,
    // read through `ps` rather than `/proc` so the journey holds on macOS too.
    let refusing = world.path("refusing-upload-pack");
    std::fs::write(
        &refusing,
        format!(
            "#!/bin/sh\n\
             pid=$PPID\n\
             for _ in 1 2 3; do\n\
             \x20 if ps -ww -o args= -p \"$pid\" | grep -q '{moved}'; then\n\
             \x20   echo 'refusing to serve {moved}' >&2; exit 1\n\
             \x20 fi\n\
             \x20 pid=$(ps -o ppid= -p \"$pid\" | tr -d ' ')\n\
             done\n\
             exec git-upload-pack \"$@\"\n"
        ),
    )
    .expect("the refusing upload-pack");
    std::fs::set_permissions(
        &refusing,
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .expect("an executable upload-pack");
    world.git(
        &world.path("hosted"),
        &[
            "config",
            "remote.origin.uploadpack",
            &refusing.to_string_lossy(),
        ],
    );
    let host = MemoryHost::seeded(HostState {
        up_to_date_required: false,
        ..state
    });
    verified_again_through(
        &world,
        &host,
        "whether the host would merge the change as it stands could not be read",
    );
}

#[test]
fn a_moved_base_whose_host_policy_cannot_be_read_is_integrated_and_verified_again() {
    let hosted = verified_and_red();
    // The rulesets answer and classic branch protection refuses the credential, so
    // whether the host requires an up-to-date branch is not known.
    hosted.world.answer_malformed("classic-protection-refused");
    land_on_base(&hosted);
    hosted.world.host_notices_the_push_after(0);
    hosted.world.host_checks(&[required("success")]);
    let assert = publish(&hosted)
        .success()
        .stdout(predicate::str::contains("merged at"));
    let stderr = String::from_utf8_lossy(&assert.get_output().stderr).into_owned();
    assert!(
        stderr.contains("cannot be resumed")
            && stderr.contains("whether the host requires an up-to-date branch could not be read"),
        "{stderr}"
    );
    assert!(!stderr.contains("resuming the verified"), "{stderr}");
    assert_eq!(hook_runs(&hosted), 2, "verification ran again");
    assert_eq!(publications(&hosted), 2, "a workspace was built");
}

#[test]
fn a_resume_over_a_moved_base_fetches_its_objects_and_moves_no_ref_in_the_checkout() {
    let world = World::new();
    inhabit(&world);
    let mut state = verified_and_red_on_a_supplied_host(&world);
    // Still red, so the resume ends at its checks and nothing lands: whatever the
    // checkout holds afterwards is what the resume itself left there.
    state
        .checks
        .insert(ChangeId("1".to_owned()), vec![host_check("failure")]);
    let refs_before = checkout_refs(&world);
    let moved = base_moves(&world, "other.txt");
    let checkout = world.path("hosted");
    let has_moved = || {
        world
            .git_raw(
                &checkout,
                &["cat-file", "-e", &format!("{moved}^{{commit}}")],
            )
            .status
            .success()
    };
    assert!(!has_moved(), "the checkout has not seen the moved base");
    let host = MemoryHost::seeded(HostState {
        up_to_date_required: false,
        ..state
    });

    let mut resumed = None;
    let stderr = library::stderr_of(|| resumed = Some(publish_through(&host)));
    let resumed = resumed.expect("the publication ran");
    assert!(
        matches!(resumed, Err(onevcs::Error::ChecksFailed { .. })),
        "{resumed:?}\n{stderr}"
    );
    assert!(stderr.contains("resuming the verified"), "{stderr}");
    assert!(has_moved(), "the moved base's objects were fetched");
    assert_eq!(
        checkout_refs(&world),
        refs_before,
        "no branch or remote-tracking ref in the checkout moved"
    );
    assert_eq!(pushes(&world), 1);
    assert_eq!(runs_of_the_hook(&world), 1);
}

/// How the host treats the base that moved under a boundary some other input of which
/// no longer holds: whether the verification that runs again brings the base in.
#[derive(Clone, Copy, Debug)]
enum MovedBase {
    /// It merges cleanly and the host requires no up-to-date branch: the head is
    /// verified again as it stands, and the base is left to the host's merge.
    LeftToTheHost,
    /// The host requires an up-to-date branch: the base is brought in first.
    RequiredUpToDate,
    /// It conflicts with the head: bringing it in is attempted, and stops there.
    Conflicting,
}

/// One input of a recorded boundary changed after it was recorded.
struct Invalidation {
    input: &'static str,
    /// The words the publication names it by when it declines to resume.
    because: &'static str,
    /// Whether it moves the branch's head, so that what is verified again is a
    /// different commit from the one the boundary recorded.
    moves_the_head: bool,
    invalidate: fn(&World, &MemoryHost),
}

const HEAD_CHANGED: Invalidation = Invalidation {
    input: "the head",
    because: "the branch has moved since it was verified",
    moves_the_head: true,
    invalidate: |world, _host| {
        let checkout = world.path("hosted");
        world.git(&checkout, &["checkout", "-q", MOVED]);
        world.commit_file(&checkout, "two.txt", "two\n", "feat: a second thing");
        world.git(&checkout, &["checkout", "-q", "main"]);
    },
};

const GATE_CHANGED: Invalidation = Invalidation {
    input: "the gate",
    because: "what verified it",
    moves_the_head: false,
    invalidate: |world, _host| {
        world.install_pre_push(
            &world.path("hosted"),
            &format!(
                "# a changed gate\necho ran >> '{}'",
                world.path("hook-runs").display()
            ),
        );
    },
};

const RECORDED_VOCABULARY_CHANGED: Invalidation = Invalidation {
    input: "the provenance vocabulary",
    because: "what verified it",
    moves_the_head: false,
    invalidate: |world, _host| {
        configure_rules(
            world,
            format!("version: 3\ntrailer_prefix: Qqq-\nrules: []\ndefault: {AUTOMATED}\n"),
        );
    },
};

const TARGET_CHANGED: Invalidation = Invalidation {
    input: "the target base",
    because: "is no longer open from",
    moves_the_head: false,
    invalidate: |world, host| {
        let elsewhere = world.clone_of(&world.path("hosted.git"), "release-cutter");
        world.git(&elsewhere, &["push", "-q", "origin", "main:release"]);
        host.retarget_by_person(&ChangeId("1".to_owned()), "release")
            .expect("the change request is retargeted");
    },
};

/// A boundary that `invalidation` broke, over a base that moved and that the host
/// treats as `moved` says: the boundary is not resumed, and the publication that runs
/// instead brings the moved base in only where the host requires it or it conflicts.
fn invalidated_over_a_moved_base(invalidation: Invalidation, moved: MovedBase) {
    let Invalidation {
        input,
        because,
        moves_the_head,
        invalidate,
    } = invalidation;
    let world = World::new();
    inhabit(&world);
    let state = verified_and_red_on_a_supplied_host(&world);
    let verified = verified_tip(&world);
    let file = match moved {
        MovedBase::Conflicting => "one.txt",
        MovedBase::LeftToTheHost | MovedBase::RequiredUpToDate => "other.txt",
    };
    let base = base_moves(&world, file);
    let mut state = state;
    // A change request the whole path opens in place of one retargeted away is as
    // green as the one it replaces.
    state
        .checks
        .insert(ChangeId("2".to_owned()), vec![host_check("success")]);
    let host = MemoryHost::seeded(HostState {
        up_to_date_required: matches!(moved, MovedBase::RequiredUpToDate),
        ..state
    });
    invalidate(&world, &host);
    let first_publication = base_merge_decisions(&world).len();

    let mut published = None;
    let stderr = library::stderr_of(|| published = Some(publish_through(&host)));
    let published = published.expect("the publication ran");
    let case = format!("{input}, {moved:?}");
    assert!(
        stderr.contains("cannot be resumed") && stderr.contains(because),
        "{case}: {stderr}"
    );
    assert!(
        !stderr.contains("resuming the verified"),
        "{case}: {stderr}"
    );

    // The first decision the publication made about the moved base; the workspace it
    // builds afterwards finds the branch already carrying whatever was brought in.
    let decision = base_merge_decisions(&world).get(first_publication).cloned();
    let pushed = verified_tip(&world);
    let carries_the_base = world
        .git_raw(
            &world.path("hosted"),
            &["merge-base", "--is-ancestor", &base, &pushed],
        )
        .status
        .success();
    match moved {
        MovedBase::LeftToTheHost | MovedBase::RequiredUpToDate => {
            assert!(
                matches!(published, Ok(PublishOutcome::Merged(_))),
                "{case}: {published:?}\n{stderr}"
            );
            assert_eq!(
                pushes(&world),
                2,
                "{case}: the stream records a second push"
            );
            assert_eq!(
                pre_push_gate_runs(&world),
                2,
                "{case}: and a second verification"
            );
            assert_eq!(
                runs_of_the_hook(&world),
                2,
                "{case}: verification ran again"
            );
        }
        MovedBase::Conflicting => {
            assert!(
                matches!(published, Err(onevcs::Error::SyncConflict { .. })),
                "{case}: {published:?}\n{stderr}"
            );
            assert_eq!(pushes(&world), 1, "{case}: nothing conflicted was pushed");
            assert_eq!(pre_push_gate_runs(&world), 1, "{case}: nor verified");
            assert_eq!(runs_of_the_hook(&world), 1, "{case}: nor verified");
            assert_eq!(
                pushed, verified,
                "{case}: the origin keeps the verified head"
            );
        }
    }
    match moved {
        MovedBase::LeftToTheHost => {
            assert_eq!(decision.as_deref(), Some("skipped"), "{case}");
            assert!(
                !carries_the_base,
                "{case}: the moved base was left to the host"
            );
            if moves_the_head {
                assert_ne!(pushed, verified, "{case}: the changed head was pushed");
                assert!(
                    world
                        .git_raw(
                            &world.path("hosted"),
                            &["merge-base", "--is-ancestor", &verified, &pushed],
                        )
                        .status
                        .success(),
                    "{case}: over the head that was verified"
                );
            } else {
                assert_eq!(
                    pushed, verified,
                    "{case}: the origin keeps the verified head"
                );
            }
        }
        MovedBase::RequiredUpToDate => {
            assert_eq!(decision.as_deref(), Some("merged"), "{case}");
            assert!(carries_the_base, "{case}: the moved base was brought in");
            assert_ne!(pushed, verified, "{case}: a new head was pushed");
        }
        MovedBase::Conflicting => {
            assert_eq!(decision.as_deref(), Some("merged"), "{case}");
        }
    }
}

#[test]
fn a_changed_head_over_a_moved_base_the_host_merges_is_verified_again_without_it() {
    invalidated_over_a_moved_base(HEAD_CHANGED, MovedBase::LeftToTheHost);
}

#[test]
fn a_changed_head_over_a_moved_base_the_host_requires_is_verified_again_with_it() {
    invalidated_over_a_moved_base(HEAD_CHANGED, MovedBase::RequiredUpToDate);
}

#[test]
fn a_changed_head_over_a_conflicting_moved_base_stops_at_bringing_it_in() {
    invalidated_over_a_moved_base(HEAD_CHANGED, MovedBase::Conflicting);
}

#[test]
fn a_changed_gate_over_a_moved_base_the_host_merges_is_verified_again_without_it() {
    invalidated_over_a_moved_base(GATE_CHANGED, MovedBase::LeftToTheHost);
}

#[test]
fn a_changed_gate_over_a_moved_base_the_host_requires_is_verified_again_with_it() {
    invalidated_over_a_moved_base(GATE_CHANGED, MovedBase::RequiredUpToDate);
}

#[test]
fn a_changed_gate_over_a_conflicting_moved_base_stops_at_bringing_it_in() {
    invalidated_over_a_moved_base(GATE_CHANGED, MovedBase::Conflicting);
}

#[test]
fn a_changed_recorded_vocabulary_over_a_moved_base_the_host_merges_is_verified_again_without_it() {
    invalidated_over_a_moved_base(RECORDED_VOCABULARY_CHANGED, MovedBase::LeftToTheHost);
}

#[test]
fn a_changed_recorded_vocabulary_over_a_moved_base_the_host_requires_is_verified_again_with_it() {
    invalidated_over_a_moved_base(RECORDED_VOCABULARY_CHANGED, MovedBase::RequiredUpToDate);
}

#[test]
fn a_changed_recorded_vocabulary_over_a_conflicting_moved_base_stops_at_bringing_it_in() {
    invalidated_over_a_moved_base(RECORDED_VOCABULARY_CHANGED, MovedBase::Conflicting);
}

#[test]
fn a_changed_target_over_a_moved_base_the_host_merges_is_verified_again_without_it() {
    invalidated_over_a_moved_base(TARGET_CHANGED, MovedBase::LeftToTheHost);
}

#[test]
fn a_changed_target_over_a_moved_base_the_host_requires_is_verified_again_with_it() {
    invalidated_over_a_moved_base(TARGET_CHANGED, MovedBase::RequiredUpToDate);
}

#[test]
fn a_changed_target_over_a_conflicting_moved_base_stops_at_bringing_it_in() {
    invalidated_over_a_moved_base(TARGET_CHANGED, MovedBase::Conflicting);
}

#[test]
fn a_resumed_publication_waits_out_a_reclamation_of_a_run_clone_its_search_reads_and_resumes() {
    let _bound = crate::support::watchdog(
        "a_resumed_publication_waits_out_a_reclamation_of_a_run_clone_its_search_reads_and_resumes",
        crate::support::CONCURRENT_JOURNEY_BOUND,
    );
    let hosted = verified_and_red();
    // A closed session whose work never reached origin: its run clone is kept, and is
    // one of the copies the resumed publication's search of its branch reads.
    //
    // llmlint: ignore-block[tests_mirror_real_usage] what the search meets is a
    // reclamation holding that run root's occupancy lease exclusively while it decides
    // and removes it, and no verb holds one across time: each takes it, works, and drops
    // it within one command. So the lock is found by what appeared when the session was
    // opened, as `lifecycle.rs`'s reclamation journey finds it, and held exclusively — as
    // `reclaim` holds it — while the real CLI meets it.
    let before = hosted.world.locks();
    let token = hosted.change("feature/kept", "feat: keep this work");
    let opened: Vec<_> = hosted.world.locks().difference(&before).cloned().collect();
    let [lease] = opened.as_slice() else {
        panic!("opening one session takes exactly one new lease, not {opened:?}");
    };
    hosted
        .world
        .onevcs()
        .args(["session", "close", &token])
        .assert()
        .success();

    hosted.world.host_checks(&[required("success")]);
    let reclaiming = World::occupy(lease);
    let mut resuming = hosted
        .world
        .onevcs_std()
        .args([
            "publish-branch",
            BRANCH,
            "--repo",
            &hosted.checkout.to_string_lossy(),
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("the binary runs");
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert!(
        resuming
            .try_wait()
            .expect("the publication can be asked")
            .is_none(),
        "the resumed publication read a run clone while it was being reclaimed"
    );
    drop(reclaiming);
    // llmlint: ignore-end[tests_mirror_real_usage]
    let resumed = resuming
        .wait_with_output()
        .expect("the publication finishes");
    let stderr = String::from_utf8_lossy(&resumed.stderr).into_owned();
    assert!(
        resumed.status.success(),
        "the publication lands once the reclamation is over:\n{stderr}"
    );
    assert!(
        String::from_utf8_lossy(&resumed.stdout).contains("merged at"),
        "{}",
        String::from_utf8_lossy(&resumed.stdout)
    );
    assert!(
        stderr.contains("resuming the verified publication"),
        "the wait ended in a resumption rather than the whole path:\n{stderr}"
    );
    assert_eq!(hook_runs(&hosted), 1, "no local verification ran again");
    assert_eq!(
        publications(&hosted),
        1,
        "no second workspace was allocated"
    );
}

/// `test` as the draft's workflow skipped it, still listed after the lift; the run the lift
/// is made for, once it has passed; and the job beside them the draft did run.
const OLD_SKIP: &str = "test|completed|skipped|true|job|1|2026-09-30T12:00:00Z";
const RERUN: &str = "test|completed|success|true|job|2|2026-09-30T12:10:00Z";
const CHANGES: &str = "changes|completed|success|false|job|1|2026-09-30T12:00:00Z";

/// How a journey publishes its branch again: `publish-branch`, or its open session.
type Again<'a> = Vec<&'a str>;

/// A host whose workflow skips the required `test` on drafts and runs again on
/// `ready_for_review`, with that run going — and the old skip still listed — once lifted.
fn skipping_drafts(rules: &str) -> Hosted {
    let hosted = skipping_test(rules, Some(&workflow(ON_READY, BY_DRAFT)));
    counting_hook(&hosted, "the first gate");
    hosted
        .world
        .host_rows("checks.rows.after-ready", &[CHANGES, OLD_SKIP]);
    hosted.world.host_rows(
        "runs.rows.after-ready",
        &["ci|completed|success", "ci|in_progress|"],
    );
    hosted
}

fn publishing(hosted: &Hosted, again: &Again<'_>, bound: &str) -> std::process::Command {
    let mut command = hosted.world.onevcs_std();
    command
        .args(again)
        .env("ONEVCS_DRAFT_CHECKS_GRACE_SECONDS", "0.05")
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", bound);
    command
}

/// Start `command` and kill it, as a host that restarts does, once `reached` holds.
fn interrupted(mut command: std::process::Command, what: &str, reached: impl Fn() -> bool) {
    let mut running = command
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("the binary runs");
    World::until(what, || {
        let ended = running.try_wait().expect("the publication's status");
        assert!(ended.is_none(), "it ended before {what}: {ended:?}");
        reached()
    });
    running.kill().expect("kill the publication started here");
    running.wait().expect("the publication is reaped");
}

fn boundary(hosted: &Hosted) -> Value {
    let [record] = boundaries(hosted).try_into().expect("one boundary record");
    serde_json::from_str(&std::fs::read_to_string(record).expect("a record")).expect("JSON")
}

/// Publish again and answer what it said, having merged nothing.
fn stays_unmerged(hosted: &Hosted, again: &Again<'_>, bound: &str) -> String {
    let output = publishing(hosted, again, bound)
        .output()
        .expect("the binary runs");
    let said = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(!output.status.success(), "{again:?}: {output:?}");
    assert_eq!(hosted.origin_log().len(), 1, "{again:?}: merged: {said}");
    assert!(
        !hosted
            .world
            .host_calls()
            .iter()
            .any(|call| call.starts_with("pr merge ")),
        "{again:?}: the host was asked for a merge: {said}"
    );
    said
}

/// The rerun appears and passes. Its check is listed before its run ends, so a watch reading
/// between the two never finds a head with neither.
fn the_rerun_passes(hosted: &Hosted) {
    let world = &hosted.world;
    world.host_rows("checks.rows.after-ready", &[CHANGES, OLD_SKIP, RERUN]);
    world.host_rows(
        "runs.rows.after-ready",
        &["ci|completed|success", "ci|completed|success"],
    );
}

/// The rerun appears and passes, and publishing again lands the change.
fn merges_once_rerun(hosted: &Hosted, again: &Again<'_>) {
    the_rerun_passes(hosted);
    let output = publishing(hosted, again, "20")
        .output()
        .expect("the binary runs");
    assert!(output.status.success(), "{again:?}: {output:?}");
    assert_eq!(
        hosted.origin_log().len(),
        2,
        "{again:?}: the host landed it"
    );
}

fn by_branch(checkout: &str) -> Again<'_> {
    vec!["publish-branch", BRANCH, "--repo", checkout]
}

/// `skipping_drafts`, its branch published until its draft was lifted and then killed.
fn interrupted_after_the_lift(rules: &str) -> Hosted {
    let hosted = skipping_drafts(rules);
    finished_hosted_branch(&hosted, BRANCH, "feat: add the resumed thing");
    let checkout = hosted.checkout.to_string_lossy().into_owned();
    interrupted(
        publishing(&hosted, &by_branch(&checkout), "60"),
        "the draft is lifted",
        || kinds_so_far(&hosted, STREAM).contains("draft-lifted-early"),
    );
    hosted
}

/// A stream's text while its writer may still be running, or nothing before it starts.
fn kinds_so_far(hosted: &Hosted, stream: &str) -> String {
    let at = hosted
        .world
        .home()
        .join("streams")
        .join(format!("{stream}.ndjson"));
    std::fs::read_to_string(at).unwrap_or_default()
}

#[test]
// llmlint: ignore[expensive_tests_stay_behind_their_own_edge] what it drives is a whole draft publication, killed and resumed — `publish.rs`, `verified.rs`, `git.rs` and the `gh` double together — so an edge of its own would read the crate's own source and be no narrower than this tier's; its cases run side by side, one world each.
fn a_publication_interrupted_after_its_early_lift_waits_for_the_rerun_however_it_is_resumed() {
    // Resumed from its boundary; taken down the whole path, whose gate changed; and a
    // session published again: each finds the change already ready at the same head.
    side_by_side(vec!["resumed", "whole path", "session"], |how| {
        let (hosted, token) = if how == "session" {
            let hosted = skipping_drafts(AUTOMATED);
            let token = hosted.change(BRANCH, "feat: add the resumed thing");
            interrupted(
                publishing(&hosted, &vec!["publish", &token], "60"),
                "the draft is lifted",
                || kinds_so_far(&hosted, &token).contains("draft-lifted-early"),
            );
            (hosted, token)
        } else {
            (interrupted_after_the_lift(AUTOMATED), String::new())
        };
        if how == "whole path" {
            counting_hook(&hosted, "another gate");
        }
        let checkout = hosted.checkout.to_string_lossy().into_owned();
        let again = if how == "session" {
            vec!["publish", &token]
        } else {
            by_branch(&checkout)
        };

        let awaiting = boundary(&hosted)["awaiting"].clone();

        // The run is still going when the bound elapses: nothing is armed over the skip.
        let said = stays_unmerged(&hosted, &again, "1");
        assert!(said.contains("armed no merge"), "{how}: {said}");
        assert_eq!(
            said.contains("resuming the verified publication"),
            how == "resumed",
            "{how}: {said}"
        );
        // The record spells what is awaited as the contract does.
        let documented = documented_awaiting();
        assert_eq!(awaiting.as_array().map(Vec::len), Some(1), "{awaiting}");
        for field in ["name", "status", "conclusion", "required", "started_at"] {
            assert_eq!(awaiting[0][field], documented[0][field], "{how}: {field}");
        }
        assert_eq!(awaiting[0]["head"], boundary(&hosted)["tip"], "{how}");
        assert!(awaiting[0]["url"].is_string(), "{how}: {awaiting}");
        assert_eq!(boundary(&hosted)["awaiting"], awaiting, "{how}: carried");

        // Nothing is running, and the run never came.
        hosted
            .world
            .host_rows("runs.rows.after-ready", &["ci|completed|success"]);
        let said = stays_unmerged(&hosted, &again, "20");
        assert!(
            said.contains("did not re-run after its draft was lifted")
                && said.contains("Not yet run: \"test\""),
            "{how}: {said}"
        );

        merges_once_rerun(&hosted, &again);
        assert!(boundaries(&hosted).is_empty(), "{how}: it landed");
    });
}

/// The `awaiting` field `docs/contract.md` spells.
fn documented_awaiting() -> Value {
    let contract = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/contract.md"),
    )
    .expect("the contract");
    let blocks: Vec<&str> = contract
        .split("```json\n")
        .skip(1)
        .filter_map(|rest| rest.split("\n```").next())
        .filter(|block| block.starts_with("{\"awaiting\""))
        .collect();
    assert_eq!(blocks.len(), 1, "the contract spells the field once");
    serde_json::from_str::<Value>(blocks[0]).expect("JSON")["awaiting"].clone()
}

#[test]
// llmlint: ignore[expensive_tests_stay_behind_their_own_edge] what it drives is a whole draft publication, killed and resumed — `publish.rs`, `verified.rs`, `git.rs` and the `gh` double together — so an edge of its own would read the crate's own source and be no narrower than this tier's; its cases run side by side, one world each.
fn a_publication_interrupted_as_it_asks_for_the_early_lift_still_resumes_to_the_full_wait() {
    // The lift is asked for and never answered. Either the host took it all the same, or
    // the change is still the draft it was.
    side_by_side(vec![true, false], |lifted| {
        let hosted = skipping_drafts(AUTOMATED);
        finished_hosted_branch(&hosted, BRANCH, "feat: add the resumed thing");
        let checkout = hosted.checkout.to_string_lossy().into_owned();
        let again = by_branch(&checkout);
        let (asked, released) = (hosted.world.path("asked"), hosted.world.path("released"));
        let gh = hosted.world.path("bin/gh-unanswered");
        std::fs::write(
            &gh,
            format!(
                "#!/usr/bin/env bash\n\
                 if [ \"$1 $2\" = 'pr ready' ]; then\n\
                 \x20 touch '{asked}'\n\
                 \x20 for _ in $(seq 3000); do [ -e '{released}' ] && exit 1; sleep 0.02; done\n\
                 \x20 exit 1\n\
                 fi\n\
                 exec '{gh}' \"$@\"\n",
                asked = asked.display(),
                released = released.display(),
                gh = hosted.world.path("bin/gh").display(),
            ),
        )
        .expect("a host that does not answer the lift");
        std::fs::set_permissions(&gh, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .expect("permissions");
        let mut first = publishing(&hosted, &again, "60");
        first.env("ONEVCS_GH", &gh);
        interrupted(first, "the lift is asked for", || asked.exists());
        std::fs::write(&released, "").expect("the unanswered call ends");
        let left = boundary(&hosted);
        assert!(!kinds(&hosted).contains(&"draft-lifted".to_owned()));
        if lifted {
            hosted.world.on_the_host(&["pr", "ready", "1"]);
        }

        hosted
            .world
            .host_rows("runs.rows.after-ready", &["ci|completed|success"]);
        let said = stays_unmerged(&hosted, &again, "20");
        assert!(
            said.contains("did not re-run after its draft was lifted"),
            "lifted {lifted}: {said}"
        );
        assert_eq!(left["awaiting"][0]["name"], "test", "{left}");
        merges_once_rerun(&hosted, &again);
    });
}

#[test]
// llmlint: ignore[expensive_tests_stay_behind_their_own_edge] what it drives is a whole draft publication, killed and resumed — `publish.rs`, `verified.rs`, `git.rs` and the `gh` double together — so an edge of its own would read the crate's own source and be no narrower than this tier's; its cases run side by side, one world each.
fn a_record_that_awaits_nothing_or_was_written_for_another_head_holds_no_ready_change() {
    // The host lists nothing but the old skip, which it and the watch count as passed
    // wherever no lift at this head is known to await its rerun.
    side_by_side(vec!["without the field", "another head"], |case| {
        let hosted = interrupted_after_the_lift(AUTOMATED);
        let world = &hosted.world;
        if case == "another head" {
            let before = boundary(&hosted)["tip"].clone();
            world.git(&hosted.checkout, &["checkout", "-q", BRANCH]);
            world.commit_file(&hosted.checkout, "two.txt", "two\n", "feat: add a second");
            world.git(&hosted.checkout, &["checkout", "-q", "main"]);
            world.host_notices_the_push_after(0);
            assert_ne!(
                before.as_str(),
                Some(world.git(&hosted.checkout, &["rev-parse", BRANCH]).as_str())
            );
        } else {
            // llmlint: ignore-block[tests_mirror_real_usage] the record a release from
            // before the field left behind, which no verb of this build writes over a
            // lifted change. What is driven over it is the real binary.
            let [record] = boundaries(&hosted).try_into().expect("one boundary record");
            let mut written = boundary(&hosted);
            written
                .as_object_mut()
                .expect("an object")
                .remove("awaiting")
                .expect("the field was there");
            std::fs::write(record, written.to_string()).expect("a rewritten record");
            // llmlint: ignore-end[tests_mirror_real_usage]
        }
        let checkout = hosted.checkout.to_string_lossy().into_owned();
        let output = publishing(&hosted, &by_branch(&checkout), "20")
            .output()
            .expect("the binary runs");
        assert!(output.status.success(), "{case}: {output:?}");
        assert_eq!(hosted.origin_log().len(), 2, "{case}: the host landed it");
        let settled = world.events_of(STREAM, "checks-settled");
        assert_eq!(settled.len(), 1, "{case}: {settled:?}");
        assert_eq!(
            settled[0]["payload"]["verdict"], "passed-with-skipped",
            "{case}"
        );
    });
}

#[test]
// llmlint: ignore[expensive_tests_stay_behind_their_own_edge] what it drives is a whole draft publication, killed and resumed — `publish.rs`, `verified.rs`, `git.rs` and the `gh` double together — so an edge of its own would read the crate's own source and be no narrower than this tier's; its cases run side by side, one world each.
fn a_change_left_open_keeps_its_boundary_and_awaits_nothing_once_its_checks_have_rerun() {
    // `change-open` merges nothing, so the record outlives the settlement that clears it,
    // whichever publication sees the rerun: the one that lifted, or one resuming it.
    side_by_side(vec!["uninterrupted", "resumed"], |how| {
        let (hosted, output) = if how == "resumed" {
            let hosted = interrupted_after_the_lift(OPEN);
            assert_eq!(boundary(&hosted)["awaiting"][0]["name"], "test", "{how}");
            the_rerun_passes(&hosted);
            let checkout = hosted.checkout.to_string_lossy().into_owned();
            let output = publishing(&hosted, &by_branch(&checkout), "20").output();
            (hosted, output)
        } else {
            let hosted = skipping_drafts(OPEN);
            finished_hosted_branch(&hosted, BRANCH, "feat: add the resumed thing");
            let checkout = hosted.checkout.to_string_lossy().into_owned();
            let running = publishing(&hosted, &by_branch(&checkout), "60")
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .expect("the binary runs");
            World::until("the draft is lifted", || {
                kinds_so_far(&hosted, STREAM).contains("draft-lifted-early")
            });
            assert_eq!(boundary(&hosted)["awaiting"][0]["name"], "test", "{how}");
            the_rerun_passes(&hosted);
            (hosted, running.wait_with_output())
        };
        let output = output.expect("the publication ends");
        assert!(output.status.success(), "{how}: {output:?}");
        assert_eq!(hosted.origin_log().len(), 1, "{how}: left open");
        let settled = hosted.world.events_of(STREAM, "checks-settled");
        assert_eq!(settled.len(), 1, "{how}: {settled:?}");
        assert_eq!(settled[0]["payload"]["verdict"], "passed", "{how}");

        let kept = boundary(&hosted);
        assert_eq!(kept["tip"], settled[0]["payload"]["head"], "{how}: {kept}");
        assert_eq!(kept.get("awaiting"), None, "{how}: {kept}");
    });
}

#[test]
fn an_early_lift_whose_record_cannot_be_written_says_so_and_still_waits_for_the_rerun() {
    let hosted = skipping_drafts(AUTOMATED);
    std::fs::write(hosted.world.home().join("verified"), "not a directory\n").expect("a file");
    finished_hosted_branch(&hosted, BRANCH, "feat: add the resumed thing");
    let checkout = hosted.checkout.to_string_lossy().into_owned();
    let world = &hosted.world;
    the_rerun_passes(&hosted);
    let output = publishing(&hosted, &by_branch(&checkout), "20")
        .output()
        .expect("the binary runs");
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{output:?}");
    assert!(said.contains("awaits could not be recorded"), "{said}");
    let settled = world.events_of(STREAM, "checks-settled");
    assert_eq!(settled[0]["payload"]["verdict"], "passed", "{settled:?}");
}
