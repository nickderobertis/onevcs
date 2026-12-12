//! Two CI runs on one commit, whose checks share every name, read as the executions
//! they are (onevcs#632).
//!
//! A re-run, or a second trigger of one workflow, puts a second run of every check on
//! the same commit. Read by name, the two overwrote each other's reading on every poll:
//! every poll reported both as transitions, fetched every settled one's log again, and
//! the log was asked of `gh run view --log`, which GitHub refuses while any job of the
//! run is still going — so the same failing download was repeated for hours. Each
//! journey here drives the real binary through a publication or a follow read against
//! the substituted `gh`, scripting a head that carries two runs sharing check names, and
//! asserts on what the host was asked (its call log, and which reads it answered `304`)
//! and on what was recorded.
//!
//! The first journey runs at the workload of the budget `check-watch-hour-host-requests`
//! (`crates/onevcs/budgets.yaml`) and writes what the host was asked to
//! `target/budget-records/check-watch.json`, which that budget's reader turns into its
//! figure. It asserts its exact per-execution counts and no budget figure: the threshold
//! lives in the budget file alone.

// llmlint: ignore-file[e2e_not_mocked] the remote host's own decisioning — which change
// requests exist, which runs of which checks are on a commit, what each concluded and
// printed — is the one boundary an offline, credential-free gate cannot drive, and
// `world.rs` installs a program that answers it as `gh`. Nothing else is substituted:
// origins are real bare repositories, every publication is a real `git push`, and a
// merge the host performs is real git against the same origin.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::host::{Hosted, AUTOMATED};
use crate::world::World;

/// The check names each run carries, as a matrix-sized workflow carries them.
const NAMES: usize = 24;
/// Two, because the defect needs a second run of every name on one commit and no more.
const RUNS: usize = 2;
/// The budget's workload watches at least this many, so the unchanged polls it averages
/// are a sample rather than one or two.
const MIN_POLLS: u64 = 30;
/// The polls a real hour holds at the crate's default poll interval, read from where the
/// crate states it (`DEFAULT_CHECKS_POLL_SECONDS` in `src/gh.rs`, which is private), so
/// the hour the budget scales to moves with the interval rather than being restated. The
/// reader's schema carries this figure and is held to this journey's, so a moved
/// interval fails the schema's check until the schema is regenerated.
fn polls_an_hour() -> u64 {
    let source = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gh.rs"))
        .expect("the crate's gh source");
    let seconds: f64 = source
        .lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("pub const DEFAULT_CHECKS_POLL_SECONDS: f64 = ")
                .and_then(|rest| rest.strip_suffix(';'))
        })
        .expect("the crate states its default poll interval")
        .parse()
        .expect("a number of seconds");
    (3600.0 / seconds).round() as u64
}
const SLUG: &str = "acme-corp/hosted";
/// A policy that opens a change request and holds it for a person, without the draft
/// lifecycle's watch — so the session's stream holds no check reading of its own and
/// what a follow read records is its own.
const HELD: &str = "{publication: change-open, approvals: required, drafts: {disabled: true}}";

#[derive(Debug, Clone, Copy)]
struct Job {
    /// Which of the run's names, `0` being the required `gate`.
    index: usize,
    /// The run it is a job of, from 1.
    run: usize,
    status: &'static str,
    conclusion: Option<&'static str>,
}

impl Job {
    fn passed(index: usize, run: usize) -> Self {
        Self {
            index,
            run,
            status: "completed",
            conclusion: Some("success"),
        }
    }

    fn going(index: usize, run: usize) -> Self {
        Self {
            index,
            run,
            status: "in_progress",
            conclusion: None,
        }
    }

    fn failed(index: usize, run: usize) -> Self {
        Self {
            index,
            run,
            status: "completed",
            conclusion: Some("failure"),
        }
    }
}

/// The name of check `index`: `gate` is the required one.
fn name_of(index: usize) -> String {
    if index == 0 {
        "gate".to_owned()
    } else {
        format!("check-{index:02}")
    }
}

/// The row a job is in the host's rows — its job id — when every run lists `names`.
fn row_of(index: usize, run: usize, names: usize) -> usize {
    (run - 1) * names + index + 1
}

/// The shape the stand-in renders a details URL in, so an expected `url` can be named
/// without reading it back off the host.
fn job_url(run: usize, row: usize) -> String {
    format!("https://github.com/{SLUG}/actions/runs/{run}/job/{row}")
}

fn log_of(row: usize) -> String {
    format!("the log of job {row}, and of no other run\n")
}

/// The host's rows for `jobs`, ordered by row: `name|status|conclusion|required|check|run`.
fn rows(jobs: &[Job]) -> String {
    let mut ordered = jobs.to_vec();
    ordered.sort_by_key(|job| (job.run, job.index));
    ordered
        .iter()
        .map(|job| {
            format!(
                "{}|{}|{}|{}|check|{}\n",
                name_of(job.index),
                job.status,
                job.conclusion.unwrap_or(""),
                job.index == 0,
                job.run
            )
        })
        .collect()
}

fn state(world: &World, relative: &str, text: &str) {
    let path = world.path(format!("gh-state/{relative}"));
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("host state");
    std::fs::write(path, text).expect("host state");
}

/// Every job of `RUNS` runs of `names` checks, the first run passed throughout and the
/// second as `second` says for each index.
fn two_runs(names: usize, second: impl Fn(usize) -> Job) -> Vec<Job> {
    (0..names)
        .map(|index| Job::passed(index, 1))
        .chain((0..names).map(second))
        .collect()
}

/// Every job its own text, so an artifact holding another execution's log is told from
/// its own by content alone.
fn host_logs(world: &World, names: usize) {
    for row in 1..=names * RUNS {
        state(world, &format!("log-job-{row}.txt"), &log_of(row));
    }
}

/// The two runs of the one workflow on the head, as the Actions API lists them.
fn host_workflow_runs(world: &World, at: &str, second_done: bool) {
    let second = if second_done {
        "ci|completed|success\n"
    } else {
        "ci|in_progress|\n"
    };
    state(world, at, &format!("ci|completed|success\n{second}"));
}

/// The watch's bound is raised well past any journey here, so every watch ends on a
/// verdict or a merge and never on the bound, which would end it with no verdict to
/// compare.
fn publish(world: &World, token: &str) -> std::process::Output {
    world
        .onevcs()
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "300")
        .args(["publish", token])
        .output()
        .expect("the binary runs")
}

/// One answer the host recorded in `conditional.log`: its status, the call it answered
/// (its line in the call log, from 1), the path, the `If-None-Match` sent, the `ETag`.
#[derive(Debug, Clone)]
struct Answered {
    status: u16,
    call: usize,
    path: String,
    sent: String,
    etag: String,
}

fn answered(world: &World) -> Vec<Answered> {
    std::fs::read_to_string(world.path("gh-state/conditional.log"))
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let fields: Vec<&str> = line.split('\t').collect();
            Answered {
                status: fields[0].parse().expect("a status"),
                call: fields[1].parse().expect("a call"),
                path: fields[2].to_owned(),
                sent: fields.get(3).copied().unwrap_or_default().to_owned(),
                etag: fields.get(4).copied().unwrap_or_default().to_owned(),
            }
        })
        .collect()
}

fn checks_by_url(world: &World, token: &str) -> BTreeMap<String, Vec<Value>> {
    let mut by_url: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for event in world.events_of(token, "change-check") {
        let url = event["payload"]["url"]
            .as_str()
            .expect("every execution here has an address")
            .to_owned();
        by_url.entry(url).or_default().push(event);
    }
    by_url
}

/// Read through the binary rather than off the state root, so a stored log is what a
/// person reading the refusal's artifact would be shown.
fn artifact(world: &World, id: &str) -> String {
    let output = world
        .onevcs()
        .args(["artifact", "cat", id])
        .output()
        .expect("the binary runs");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn artifacts(event: &Value) -> Vec<String> {
    event["artifacts"]
        .as_array()
        .expect("an array")
        .iter()
        .map(|artifact| artifact["id"].as_str().expect("an id").to_owned())
        .collect()
}

/// Matched with the space after the path, so job 1's count is not job 10's and 11's too.
fn log_requests(calls: &[String], row: usize) -> usize {
    let wanted = format!("repos/{SLUG}/actions/jobs/{row}/logs ");
    calls.iter().filter(|call| call.contains(&wanted)).count()
}

/// Neither the name search nor `gh run view` the log used to be asked through.
fn assert_logs_asked_by_job(calls: &[String]) {
    assert!(
        calls
            .iter()
            .all(|call| !call.starts_with("run view") && !call.contains("check_name=")),
        "every log is asked of its own job: {calls:#?}"
    );
}

// llmlint: ignore[expensive_tests_stay_behind_their_own_edge] a few seconds of polls at a fast interval, and it reads the publication watch, the host transport's conditional reads and the log route together — the crate's own source through and through — so an edge of its own would be no narrower than this tier's.
#[test]
fn two_runs_sharing_check_names_are_each_reported_on_their_own_changes_and_logged_once() {
    let hosted = Hosted::new(AUTOMATED);
    let world = &hosted.world;
    // GitHub sends an `ETag` with every REST answer.
    state(world, "etags", "");
    host_logs(world, NAMES);
    // The first run's checks have all completed when the watch starts; the second run's
    // complete partway through it, a few at a time, its required `gate` last — so the
    // watch waits on the second run's `gate` while the first run's has long passed.
    let finishing: [(usize, std::ops::RangeInclusive<usize>); 5] = [
        (4, 1..=6),
        (10, 7..=12),
        (16, 13..=18),
        (22, 19..=23),
        (30, 0..=0),
    ];
    state(
        world,
        "checks.rows",
        &rows(&two_runs(NAMES, |index| Job::going(index, 2))),
    );
    host_workflow_runs(world, "runs.rows", false);
    let mut done: Vec<usize> = Vec::new();
    for (after, indices) in &finishing {
        done.extend(indices.clone());
        let jobs = two_runs(NAMES, |index| {
            if done.contains(&index) {
                Job::passed(index, 2)
            } else {
                Job::going(index, 2)
            }
        });
        state(
            world,
            &format!("timeline/{after}/checks.rows"),
            &rows(&jobs),
        );
        host_workflow_runs(
            world,
            &format!("timeline/{after}/runs.rows"),
            done.len() == NAMES,
        );
    }
    let token = hosted.change("feature/two-runs", "feat: land under two runs");

    let output = publish(world, &token);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains("merged at"),
        "{output:?}"
    );
    assert!(!stderr.contains("without its log"), "{stderr}");

    let calls = world.host_calls();
    assert_logs_asked_by_job(&calls);
    let by_url = checks_by_url(world, &token);
    assert_eq!(
        by_url.len(),
        NAMES * RUNS,
        "one execution per job: {by_url:#?}"
    );
    for run in 1..=RUNS {
        for index in 0..NAMES {
            let row = row_of(index, run, NAMES);
            // Fetched once, however many polls read it settled.
            assert_eq!(log_requests(&calls, row), 1, "job {row}'s log");
            let records = &by_url[&job_url(run, row)];
            let states: Vec<&str> = records
                .iter()
                .map(|record| record["payload"]["status"].as_str().expect("a status"))
                .collect();
            // One record per real change of this execution's own reading, and none on
            // a poll where it read as it had.
            let expected: &[&str] = if run == 1 {
                &["completed"]
            } else {
                &["in_progress", "completed"]
            };
            assert_eq!(states, expected, "job {row}: {records:#?}");
            for record in records {
                assert_eq!(record["payload"]["name"], name_of(index), "{record}");
            }
            let settled = records.last().expect("a settled record");
            let stored = artifacts(settled);
            assert_eq!(stored.len(), 1, "job {row} carries its log: {settled}");
            assert_eq!(
                artifact(world, &stored[0]),
                log_of(row),
                "job {row}'s own log"
            );
            if run == 2 {
                assert_eq!(settled["payload"]["from_status"], "in_progress");
                assert!(
                    artifacts(&records[0]).is_empty(),
                    "nothing to log while it runs"
                );
            }
        }
    }

    // Every repeated REST read carried the `ETag` its last answer came with, and a read
    // whose answer had not changed was answered `304` and nothing else.
    let answers = answered(world);
    let mut last: BTreeMap<&str, &Answered> = BTreeMap::new();
    for answer in &answers {
        match last.get(answer.path.as_str()) {
            None => assert!(
                answer.sent.is_empty(),
                "a first read is unconditional: {answer:?}"
            ),
            Some(before) => {
                assert_eq!(
                    answer.sent, before.etag,
                    "the last ETag goes back: {answer:?}"
                );
                let unchanged = answer.etag == before.etag;
                assert_eq!(
                    answer.status == 304,
                    unchanged,
                    "{answer:?} after {before:?}"
                );
            }
        }
        last.insert(&answer.path, answer);
    }

    let watch = Watch::read(&calls, &answers);
    assert!(watch.polls >= MIN_POLLS, "{watch:?}");
    assert!(watch.unchanged_polls > 0, "{watch:?}");
    // A poll on which nothing changed is answered by `304`s alone.
    assert_eq!(watch.unchanged_poll_requests, 0, "{watch:?}");
    write_record(&watch, &by_url, NAMES * RUNS, &stderr);
}

/// What one watch asked of the host, poll by poll, read off the call log and the
/// host's record of what it answered `304`.
#[derive(Debug)]
struct Watch {
    polls: u64,
    unchanged_polls: u64,
    first_read_requests: u64,
    changed_poll_requests: u64,
    unchanged_poll_requests: u64,
    log_download_requests: u64,
    not_modified: u64,
    requests: u64,
}

impl Watch {
    /// Split the calls into the reads before the first poll and one window per poll —
    /// from the change request's head read that begins it to the next one's — and
    /// count each window's requests: every call but one answered `304`. A poll on which
    /// nothing changed is one whose every call is a REST read answering as that path
    /// last answered; a log download is counted on its own and never as a poll's.
    fn read(calls: &[String], answers: &[Answered]) -> Self {
        let by_call: BTreeMap<usize, &Answered> = answers
            .iter()
            .map(|answer| (answer.call - 1, answer))
            .collect();
        let readings: Vec<usize> = calls
            .iter()
            .enumerate()
            .filter(|(_, call)| call.contains("/check-runs?per_page"))
            .map(|(at, _)| at)
            .collect();
        let starts: Vec<usize> = readings
            .iter()
            .map(|&at| {
                if at > 0 && calls[at - 1].contains(&format!("repos/{SLUG}/pulls/1 ")) {
                    at - 1
                } else {
                    at
                }
            })
            .collect();
        let counted =
            |at: usize| u64::from(by_call.get(&at).is_none_or(|answer| answer.status != 304));
        let is_log = |at: usize| calls[at].contains("/actions/jobs/");
        let mut watch = Watch {
            polls: readings.len() as u64,
            unchanged_polls: 0,
            first_read_requests: (0..starts.first().copied().unwrap_or(calls.len()))
                .map(counted)
                .sum(),
            changed_poll_requests: 0,
            unchanged_poll_requests: 0,
            log_download_requests: (0..calls.len()).filter(|&at| is_log(at)).map(counted).sum(),
            not_modified: answers.iter().filter(|answer| answer.status == 304).count() as u64,
            requests: (0..calls.len()).map(counted).sum(),
        };
        // What each path last answered before the first poll, which the first poll's
        // reads are compared against.
        let first = starts.first().copied().unwrap_or(calls.len());
        let mut previous: BTreeMap<&str, &str> = by_call
            .range(..first)
            .map(|(_, answer)| (answer.path.as_str(), answer.etag.as_str()))
            .collect();
        for (poll, &start) in starts.iter().enumerate() {
            let end = starts.get(poll + 1).copied().unwrap_or(calls.len());
            let mut unchanged = true;
            for at in start..end {
                match by_call.get(&at) {
                    Some(answer) => {
                        if previous.get(answer.path.as_str()) != Some(&answer.etag.as_str()) {
                            unchanged = false;
                        }
                        previous.insert(&answer.path, &answer.etag);
                    }
                    None => unchanged = false,
                }
            }
            let spent: u64 = (start..end).filter(|&at| !is_log(at)).map(counted).sum();
            if unchanged {
                watch.unchanged_polls += 1;
                watch.unchanged_poll_requests += spent;
            } else {
                watch.changed_poll_requests += spent;
            }
        }
        watch
    }
}

/// The record `crates/onevcs/scripts/check-watch-hour-host-requests-budget.mjs` reads,
/// and nothing else writes.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u32,
    build: Build,
    /// The polls an hour holds at the real interval, which unchanged polls scale to.
    polls_an_hour: u64,
    /// Readings of the checks, one a poll.
    polls: u64,
    /// Polls on which nothing the watch reads changed.
    unchanged_polls: u64,
    /// Requests counted against the allowance before the first poll.
    first_read_requests: u64,
    /// Requests counted on polls on which something changed, log downloads aside.
    changed_poll_requests: u64,
    /// Requests counted on polls on which nothing changed.
    unchanged_poll_requests: u64,
    /// Logs downloaded, one an execution.
    log_downloads: u64,
    /// The requests those downloads took.
    log_download_requests: u64,
    /// Log fetches that did not produce a log.
    failed_log_fetches: u64,
    /// Requests GitHub answered `304`, which it does not count.
    not_modified: u64,
    /// Every request counted, from the first read to the end of the watch.
    requests: u64,
    /// Executions of checks the watch saw.
    executions: u64,
    /// `change-check` records the watch wrote.
    change_check_events: u64,
}

/// What the record was produced from: a digest of every input that decides it.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Build {
    source_sha256: String,
}

/// The inputs whose content decides the record — the crate's source, the stand-in, and
/// this journey — as the reader lists them too.
const SOURCE_INPUTS: [&str; 3] = [
    "crates/onevcs/src",
    "crates/onevcs/tests/fixtures/gh",
    "crates/onevcs/tests/e2e/check_executions.rs",
];

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// The digest of `[[path, sha256], …]` over every file under the inputs, sorted by
/// path — what the reader computes from the tree it reads the record in.
fn source_fingerprint(root: &Path) -> String {
    fn walk(root: &Path, relative: &str, files: &mut Vec<String>) {
        let path = root.join(relative);
        if path.is_dir() {
            for entry in std::fs::read_dir(&path).expect("an input directory") {
                let name = entry.expect("an entry").file_name();
                walk(
                    root,
                    &format!("{relative}/{}", name.to_string_lossy()),
                    files,
                );
            }
        } else {
            files.push(relative.to_owned());
        }
    }
    let mut files = Vec::new();
    for input in SOURCE_INPUTS {
        walk(root, input, &mut files);
    }
    files.sort();
    let pairs: Vec<(String, String)> = files
        .into_iter()
        .map(|file| {
            let digest = sha256(&std::fs::read(root.join(&file)).expect("an input"));
            (file, digest)
        })
        .collect();
    sha256(&serde_json::to_vec(&pairs).expect("a list"))
}

fn schema() -> Value {
    let mut schema = serde_json::to_value(schemars::schema_for!(Record)).expect("wire schema");
    schema["x-workload"] = json!({
        "names": NAMES,
        "runs": RUNS,
        "executions": NAMES * RUNS,
        "min_polls": MIN_POLLS,
        "polls_an_hour": polls_an_hour(),
        "source_inputs": SOURCE_INPUTS,
    });
    schema
}

fn schema_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("scripts/check-watch-hour-host-requests-budget.schema.json")
}

#[test]
fn the_check_watch_record_schema_is_the_one_its_reader_validates_against() {
    let checked: Value =
        serde_json::from_slice(&std::fs::read(schema_path()).expect("checked schema"))
            .expect("schema JSON");
    assert_eq!(
        schema(),
        checked,
        "the producer and the read-only reader share one schema; regenerate \
         crates/onevcs/scripts/check-watch-hour-host-requests-budget.schema.json from this type"
    );
}

fn write_record(
    watch: &Watch,
    by_url: &BTreeMap<String, Vec<Value>>,
    executions: usize,
    stderr: &str,
) {
    let root = workspace();
    let record = Record {
        version: 1,
        build: Build {
            source_sha256: source_fingerprint(&root),
        },
        polls_an_hour: polls_an_hour(),
        polls: watch.polls,
        unchanged_polls: watch.unchanged_polls,
        first_read_requests: watch.first_read_requests,
        changed_poll_requests: watch.changed_poll_requests,
        unchanged_poll_requests: watch.unchanged_poll_requests,
        log_downloads: by_url
            .values()
            .filter(|records| records.iter().any(|record| !artifacts(record).is_empty()))
            .count() as u64,
        log_download_requests: watch.log_download_requests,
        failed_log_fetches: stderr.matches("recorded without its log").count() as u64,
        not_modified: watch.not_modified,
        requests: watch.requests,
        executions: executions as u64,
        change_check_events: by_url.values().map(Vec::len).sum::<usize>() as u64,
    };
    eprintln!("check watch: {record:?}");
    let directory = root.join("target/budget-records");
    std::fs::create_dir_all(&directory).expect("telemetry directory");
    std::fs::write(
        directory.join("check-watch.json"),
        serde_json::to_vec_pretty(&record).expect("a record"),
    )
    .expect("the record is written");
}

/// What `ETag`s the host sends with its REST answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Etags {
    /// A digest of each body, honouring `If-None-Match` with `304`, as GitHub does.
    Sent,
    /// None at all, as a host that never sent one.
    None,
    /// One far longer than GitHub's, which this build must not send back.
    Oversized,
    /// One carrying a control character, which no `ETag` may and `gh`'s argv must not.
    Control,
}

/// A head whose second run's required `gate` turns red at the fourth reading while the
/// first run's passed, every other job of both runs passed, and the first run's
/// `check-01` log refused by the host.
fn red_in_the_second_run(hosted: &Hosted, etags: Etags) -> (String, std::process::Output) {
    const FEW: usize = 3;
    let world = &hosted.world;
    match etags {
        Etags::Sent => state(world, "etags", ""),
        Etags::Oversized => state(world, "etags", "oversized"),
        Etags::Control => state(world, "etags", "control"),
        Etags::None => {}
    }
    host_logs(world, FEW);
    state(world, &format!("log-refused-{}", row_of(1, 1, FEW)), "");
    let second = |gate: Job| {
        rows(&two_runs(FEW, |index| {
            if index == 0 {
                gate
            } else {
                Job::passed(index, 2)
            }
        }))
    };
    state(world, "checks.rows", &second(Job::going(0, 2)));
    state(world, "timeline/3/checks.rows", &second(Job::failed(0, 2)));
    let token = hosted.change("feature/red", "feat: land under a red re-run");
    let output = publish(world, &token);
    (token, output)
}

#[test]
fn a_required_check_red_in_the_second_run_refuses_with_its_own_log_whatever_the_host_sends() {
    let mut verdicts = Vec::new();
    for etags in [Etags::Sent, Etags::None, Etags::Oversized, Etags::Control] {
        let hosted = Hosted::new(AUTOMATED);
        let world = &hosted.world;
        let (token, output) = red_in_the_second_run(&hosted, etags);
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(!output.status.success(), "{output:?}");
        let failing = row_of(0, 2, 3);
        let passing = row_of(0, 1, 3);
        assert!(
            stderr.contains("required check \"gate\" concluded failure"),
            "etags {etags:?}: {stderr}"
        );
        assert!(stderr.contains(&job_url(2, failing)), "{stderr}");
        assert!(
            stderr.contains(log_of(failing).trim()),
            "the failing run's log: {stderr}"
        );
        assert!(
            !stderr.contains(log_of(passing).trim()),
            "never the passing one's: {stderr}"
        );
        assert_eq!(hosted.origin_log().len(), 1, "nothing landed");

        let calls = world.host_calls();
        assert_logs_asked_by_job(&calls);
        // The refused log was asked once, and not again on the polls after it on which
        // that execution read as it had.
        let refused = row_of(1, 1, 3);
        let polls = calls
            .iter()
            .filter(|call| call.contains("/check-runs?per_page"))
            .count();
        assert!(polls >= 4, "{calls:#?}");
        assert_eq!(log_requests(&calls, refused), 1, "{calls:#?}");
        assert!(stderr.contains("recorded without its log"), "{stderr}");
        let by_url = checks_by_url(world, &token);
        assert!(artifacts(&by_url[&job_url(1, refused)][0]).is_empty());
        assert_eq!(log_requests(&calls, failing), 1);

        let answers = answered(world);
        if etags == Etags::Sent {
            assert!(
                answers.iter().any(|answer| answer.status == 304),
                "{answers:#?}"
            );
        } else {
            // Read in full on every poll, with nothing to send back: no tag at all, or
            // one no `ETag` could be — too long, or carrying a control character — which
            // is no tag to put on `gh`'s argv.
            assert!(
                answers
                    .iter()
                    .all(|answer| answer.status == 200 && answer.sent.is_empty()),
                "{answers:#?}"
            );
            let sent_one = |answer: &Answered| match etags {
                Etags::Oversized => answer.etag.len() > 400,
                Etags::Control => answer.etag.contains('\u{1}'),
                _ => answer.etag.is_empty(),
            };
            assert!(answers.iter().all(sent_one), "{answers:#?}");
        }
        // The refusal up to the artifact it names, which each world stores under an id
        // of its own.
        let verdict = stderr
            .lines()
            .find(|line| line.contains("required check"))
            .and_then(|line| line.split(" Its whole log").next())
            .expect("the refusal")
            .to_owned();
        verdicts.push((output.status.code(), verdict));
    }
    assert!(
        verdicts.iter().all(|verdict| verdict == &verdicts[0]),
        "a 304 changes no verdict: {verdicts:#?}"
    );
}

#[test]
fn the_stand_in_refuses_a_runs_log_while_it_is_going_and_the_per_job_log_does_not() {
    const FEW: usize = 2;
    let hosted = Hosted::new(AUTOMATED);
    let world = &hosted.world;
    host_logs(world, FEW);
    // The second run's `check-01` has finished; its `gate` is still going.
    state(
        world,
        "checks.rows",
        &rows(&two_runs(FEW, |index| {
            if index == 0 {
                Job::going(0, 2)
            } else {
                Job::passed(index, 2)
            }
        })),
    );
    let gh = |args: &[&str]| {
        std::process::Command::new(world.path("bin/gh"))
            .args(args)
            .env("ONEVCS_FAKE_GH_STATE", world.path("gh-state"))
            .output()
            .expect("the stand-in runs")
    };
    let finished = row_of(1, 2, FEW).to_string();
    let refused = gh(&["run", "view", "--repo", SLUG, "--log", "--job", &finished]);
    assert!(!refused.status.success(), "{refused:?}");
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("is still in progress"),
        "{refused:?}"
    );
    let per_job = gh(&["api", &format!("repos/{SLUG}/actions/jobs/{finished}/logs")]);
    assert!(per_job.status.success(), "{per_job:?}");
    assert_eq!(
        String::from_utf8_lossy(&per_job.stdout),
        log_of(row_of(1, 2, FEW))
    );
    // A run all of whose jobs have finished hands its log over either way.
    let first = row_of(1, 1, FEW).to_string();
    let whole = gh(&["run", "view", "--repo", SLUG, "--log", "--job", &first]);
    assert!(whole.status.success(), "{whole:?}");
}

#[test]
fn read_through_the_actions_api_alone_each_execution_keeps_its_own_jobs_log() {
    const FEW: usize = 3;
    let hosted = Hosted::new(AUTOMATED);
    let world = &hosted.world;
    // A credential refused the check runs, so the checks and their logs come from the
    // Actions API: two runs of `ci`, whose `gate` passed in the first and failed in the
    // second.
    hosted.world.answer_malformed("actions-only");
    host_logs(world, FEW);
    // The host sends `ETag`s, and the second run's `gate` is still going for the first
    // readings, so the Actions reads are repeated before it turns red.
    state(world, "etags", "");
    host_workflow_runs(world, "runs.rows", true);
    let second = |gate: Job| {
        rows(&two_runs(FEW, |index| {
            if index == 0 {
                gate
            } else {
                Job::passed(index, 2)
            }
        }))
    };
    state(world, "checks.rows", &second(Job::going(0, 2)));
    state(world, "timeline/3/checks.rows", &second(Job::failed(0, 2)));
    let token = hosted.change("feature/actions", "feat: land read through actions");

    let output = publish(world, &token);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{output:?}");
    let failing = row_of(0, 2, FEW);
    assert!(
        stderr.contains("required check \"gate\" concluded failure"),
        "{stderr}"
    );
    assert!(stderr.contains(log_of(failing).trim()), "{stderr}");
    assert!(
        !stderr.contains(log_of(row_of(0, 1, FEW)).trim()),
        "{stderr}"
    );

    // The check runs were refused, so both runs' jobs were read off the Actions API.
    let calls = world.host_calls();
    for run in 1..=RUNS {
        let jobs = format!("repos/{SLUG}/actions/runs/{run}/jobs?");
        assert!(calls.iter().any(|call| call.contains(&jobs)), "{calls:#?}");
    }
    assert_logs_asked_by_job(&calls);
    // Each Actions listing asked again carried the `ETag` it was last given, and one that
    // had not changed was answered `304`.
    let answers = answered(world);
    for listing in [
        "/actions/runs?head_sha=",
        "/actions/runs/1/jobs?",
        "/actions/runs/2/jobs?",
    ] {
        let reads: Vec<&Answered> = answers
            .iter()
            .filter(|answer| answer.path.contains(listing))
            .collect();
        assert!(reads.len() > 1, "{listing} is read again: {answers:#?}");
        for pair in reads.windows(2) {
            assert_eq!(pair[1].sent, pair[0].etag, "{listing}: {answers:#?}");
        }
        if listing != "/actions/runs/2/jobs?" {
            assert!(
                reads[1..].iter().all(|read| read.status == 304),
                "{listing} never changed: {answers:#?}"
            );
        } else {
            assert!(reads.iter().any(|read| read.status == 304), "{answers:#?}");
        }
    }
    let by_url = checks_by_url(world, &token);
    assert_eq!(by_url.len(), FEW * RUNS, "{by_url:#?}");
    for run in 1..=RUNS {
        for index in 0..FEW {
            let row = row_of(index, run, FEW);
            assert_eq!(log_requests(&calls, row), 1, "job {row}");
            let records = &by_url[&job_url(run, row)];
            // The going `gate` and the red one are two readings of the second run's
            // execution; every other execution read as it settled throughout.
            let readings = if (run, index) == (2, 0) { 2 } else { 1 };
            assert_eq!(records.len(), readings, "{records:#?}");
            let stored = artifacts(&records[readings - 1]);
            assert_eq!(stored.len(), 1, "{records:#?}");
            assert_eq!(
                artifact(world, &stored[0]),
                log_of(row),
                "job {row}'s own log"
            );
        }
    }
}

/// A change request a session here opened and holds for review, carrying `jobs` on its
/// head once it is open: its session's token, its URL and its head. The session's own
/// watch saw no checks, so what a follow read records is the follow read's own.
fn followed(hosted: &Hosted, jobs: &[Job]) -> (String, String, String) {
    let token = hosted.change("feature/followed", "feat: hold it for review");
    let output = publish(&hosted.world, &token);
    assert!(output.status.success(), "{output:?}");
    assert!(hosted.world.events_of(&token, "change-check").is_empty());
    state(&hosted.world, "checks.rows", &rows(jobs));
    let head = hosted
        .branch_on_origin("feature/followed")
        .expect("the branch was pushed");
    (token, format!("https://github.com/{SLUG}/pull/1"), head)
}

/// One `onevcs change follow-checks` of `change` at `head`: how many records it appended.
fn follow(world: &World, change: &str, head: &str) -> u64 {
    let output = world
        .onevcs()
        .args([
            "change",
            "follow-checks",
            &format!("github.com/{SLUG}"),
            "--root",
            "main",
            "--change",
            &format!("{change}={head}"),
            "--json",
        ])
        .output()
        .expect("the binary runs");
    assert!(output.status.success(), "{output:?}");
    let read: Value = serde_json::from_slice(&output.stdout).expect("JSON");
    read["changes"][0]["recorded"].as_u64().expect("a count")
}

#[test]
fn a_follow_read_of_two_same_named_executions_records_each_once_however_often_it_is_read() {
    const FEW: usize = 3;
    let hosted = Hosted::new(HELD);
    let _reviews = hosted.world.serve_reviews(SLUG);
    let (token, change, head) = followed(&hosted, &two_runs(FEW, |index| Job::passed(index, 2)));

    let recorded: Vec<u64> = (0..3)
        .map(|_| follow(&hosted.world, &change, &head))
        .collect();
    assert_eq!(recorded, [(FEW * RUNS) as u64, 0, 0], "the first read only");
    let by_url = checks_by_url(&hosted.world, &token);
    assert_eq!(by_url.len(), FEW * RUNS, "{by_url:#?}");
    assert!(
        by_url.values().all(|records| records.len() == 1),
        "{by_url:#?}"
    );
}

/// Carry the `change-check` records 0.23.0 wrote — a real session's stream, committed as
/// `tests/golden/stream-v0.23.0.ndjson`, from before a record carried `url` or
/// `started_at` — onto the end of `token`'s stream, as they would stand on a host that ran
/// that build and then this one. Each keeps its payload, phase and stamp byte for byte;
/// only the stream it names and its place in the series are this session's, because the
/// reader refuses a line naming another stream. Answers the names they record.
fn carry_earlier_records(world: &World, token: &str) -> Vec<String> {
    let golden = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/stream-v0.23.0.ndjson"),
    )
    .expect("the earlier build's stream");
    let path = world.home().join("streams").join(format!("{token}.ndjson"));
    let mut text = std::fs::read_to_string(&path).expect("the session's stream");
    let mut seq = text
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|line| line["seq"].as_u64())
        .max()
        .unwrap_or(0);
    let mut names = Vec::new();
    for line in golden.lines() {
        let mut record: Value = serde_json::from_str(line).expect("a record");
        if record["kind"] != "change-check" {
            continue;
        }
        assert!(
            record["payload"].get("url").is_none(),
            "0.23.0 recorded no address: {record}"
        );
        seq += 1;
        record["stream"] = json!(token);
        record["seq"] = json!(seq);
        record["labels"]["session"] = json!(token);
        names.push(
            record["payload"]["name"]
                .as_str()
                .expect("a name")
                .to_owned(),
        );
        text.push_str(&format!("{record}\n"));
    }
    // llmlint: ignore[tests_mirror_real_usage] the records are the input under test: what an earlier build left under this host's state root, in a shape no interface of this build writes, taken from the committed stream that build wrote. Every read of them goes through the real binary.
    std::fs::write(&path, text).expect("the stream is writable");
    names
}

#[test]
fn records_an_earlier_build_wrote_with_and_without_an_address_still_read_and_hold_their_readings() {
    let hosted = Hosted::new(HELD);
    let _reviews = hosted.world.serve_reviews(SLUG);
    // The first run's `gate` passed; a follow read records it with its address, in the
    // shape every build since `url` was added writes (`tests/golden/change-check-times.json`).
    let (token, change, head) = followed(&hosted, &[Job::passed(0, 1)]);
    assert_eq!(follow(&hosted.world, &change, &head), 1);
    // Then the records 0.23.0 wrote, without one — of `gate` and of `coverage-comment`.
    let carried = carry_earlier_records(&hosted.world, &token);
    assert_eq!(carried, ["gate", "coverage-comment"]);

    // A second run of `gate` appears. The stream reads without error; the first run's
    // `gate`, read as its own record says, is no transition, and the second's — which no
    // record with its address names, and whose start 0.23.0 did not record — is one.
    state(
        &hosted.world,
        "checks.rows",
        &rows(&[Job::passed(0, 1), Job::passed(0, 2)]),
    );
    assert_eq!(follow(&hosted.world, &change, &head), 1);
    let appended = hosted
        .world
        .events_of(&token, "change-check")
        .last()
        .cloned()
        .expect("a record");
    assert_eq!(
        appended["payload"]["url"],
        job_url(2, row_of(0, 2, 1)),
        "{appended}"
    );
    // Nothing changed since, so the next read records nothing.
    assert_eq!(follow(&hosted.world, &change, &head), 0);
    assert_eq!(follow(&hosted.world, &change, &head), 0);
}

#[test]
fn a_recorded_address_that_is_not_one_is_warned_about_and_records_nothing() {
    let hosted = Hosted::new(HELD);
    let _reviews = hosted.world.serve_reviews(SLUG);
    let (token, change, head) = followed(&hosted, &[Job::passed(0, 1)]);
    assert_eq!(follow(&hosted.world, &change, &head), 1);
    // The record that follow read wrote, its address damaged on disk.
    let path = hosted
        .world
        .home()
        .join("streams")
        .join(format!("{token}.ndjson"));
    let text = std::fs::read_to_string(&path).expect("the session's stream");
    let damaged = text.replace(&job_url(1, 1), "not an address");
    assert_ne!(damaged, text, "the record carried its address");
    // llmlint: ignore[tests_mirror_real_usage] damaged state is the input under test: no interface writes a change-check whose url is not an address, and a stream on disk can still hold one. The read of it goes through the real binary.
    std::fs::write(&path, damaged).expect("the stream is writable");

    // The read itself stands: what it says about the change is still answered, and
    // only the recording is declined, on stderr, naming the record it could not key.
    let output = hosted
        .world
        .onevcs()
        .args([
            "change",
            "follow-checks",
            &format!("github.com/{SLUG}"),
            "--root",
            "main",
            "--change",
            &format!("{change}={head}"),
            "--json",
        ])
        .output()
        .expect("the binary runs");
    assert!(output.status.success(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("are not recorded"), "{stderr}");
    assert!(stderr.contains("\"not an address\""), "{stderr}");
    let read: Value = serde_json::from_slice(&output.stdout).expect("JSON");
    assert_eq!(read["changes"][0]["recorded"], 0, "{read}");
    assert_eq!(hosted.world.events_of(&token, "change-check").len(), 1);
}

#[test]
fn an_address_0_23_0_did_not_record_stands_for_its_name_when_the_reading_is_the_same() {
    // A host reporting no start, so the reading a record of 0.23.0's carries — which
    // recorded neither an address nor a start — is the reading the host gives now.
    let hosted = Hosted::new(HELD);
    hosted.world.answer_malformed("zero-start");
    let _reviews = hosted.world.serve_reviews(SLUG);
    let (token, change, head) = followed(&hosted, &[Job::passed(0, 1)]);
    let carried = carry_earlier_records(&hosted.world, &token);
    assert_eq!(carried, ["gate", "coverage-comment"]);

    // `gate` now carries its address, which no record names; the record 0.23.0 wrote of
    // that name says what it reads now, so it is no transition.
    assert_eq!(follow(&hosted.world, &change, &head), 0);
    assert_eq!(
        hosted.world.events_of(&token, "change-check").len(),
        carried.len()
    );
}

#[test]
fn two_checks_an_integration_links_to_one_page_are_two_executions() {
    // Two commit statuses an integration posted under one dashboard URL: one address,
    // two checks, so the address alone is not which execution a reading is about.
    let hosted = Hosted::new(HELD);
    let _reviews = hosted.world.serve_reviews(SLUG);
    let (token, change, head) = followed(&hosted, &[Job::passed(0, 1)]);
    state(&hosted.world, "statuses-share-url", "");
    state(
        &hosted.world,
        "checks.rows",
        "lint|completed|success|false|status|1\nfmt|completed|success|false|status|1\n",
    );

    assert_eq!(follow(&hosted.world, &change, &head), 2);
    let recorded = hosted.world.events_of(&token, "change-check");
    let dashboard = format!("https://ci.example.com/{SLUG}/dashboard");
    let mut named: Vec<&str> = recorded
        .iter()
        .map(|event| {
            assert_eq!(event["payload"]["url"], dashboard.as_str(), "{event}");
            event["payload"]["name"].as_str().expect("a name")
        })
        .collect();
    named.sort_unstable();
    assert_eq!(named, ["fmt", "lint"]);
    assert_eq!(follow(&hosted.world, &change, &head), 0);
}
