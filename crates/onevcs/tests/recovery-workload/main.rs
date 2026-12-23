//! Host-shaped recovery reads over production persistence and real Git.

#![cfg(unix)]

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use onevcs_testing::recovery::{build, Class, Fixture, Scale};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

mod boundary;
mod boundary_sanitize;
mod churn;
mod cleanliness_journeys;
mod counting;
mod decisions_journeys;
#[path = "../e2e/decisions_support.rs"]
mod decisions_support;
mod draft_hold;
mod holders;
mod host;
#[cfg(target_os = "linux")]
mod recovery_cleanup;
mod retire_hour;
#[cfg(target_os = "linux")]
mod scoped;
mod telemetry;
use counting::Counting;
use telemetry::{Build, Record, Sample, Scenario, Workload};

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn load1() -> f64 {
    std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|text| text.split_whitespace().next().and_then(|n| n.parse().ok()))
        .unwrap_or(0.0)
}
fn milliseconds(start: Instant) -> u64 {
    u64::try_from(start.elapsed().as_millis())
        .expect("elapsed time fits telemetry")
        .max(1)
}
/// One full-size workload at a time: each builds production-shaped fixtures and
/// drives the release binary over them, and the timed journey's wall clock must not
/// carry another's load. Taken before the timed journey starts its clock.
fn exclusive() -> std::fs::File {
    use fs4::fs_std::FileExt;
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/recovery-workload.lock");
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .expect("the workload lock opens");
    FileExt::lock_exclusive(&file).expect("the workload lock is taken");
    file
}
fn binary() -> std::ffi::OsString {
    std::env::var_os("ONEVCS_RECOVERY_BINARY")
        .unwrap_or_else(|| assert_cmd::cargo::cargo_bin("onevcs").into_os_string())
}
fn query(
    fixture: &Fixture,
    detail: &str,
    all: bool,
    session: Option<&str>,
    counting: Option<&Counting>,
) -> Vec<Value> {
    query_program(fixture, detail, all, session, counting, None)
}
fn query_program(
    fixture: &Fixture,
    detail: &str,
    all: bool,
    session: Option<&str>,
    counting: Option<&Counting>,
    program: Option<&std::ffi::OsStr>,
) -> Vec<Value> {
    query_launcher(
        fixture,
        &fixture.launcher,
        detail,
        all,
        session,
        counting,
        program,
    )
}
/// The CLI read of one launcher's rows. `--detail` is passed to this build and to
/// the 0.43.1 baseline, and withheld from the v0.42.0 one, which predates it.
fn query_launcher(
    fixture: &Fixture,
    launcher: &str,
    detail: &str,
    all: bool,
    session: Option<&str>,
    counting: Option<&Counting>,
    program: Option<&std::ffi::OsStr>,
) -> Vec<Value> {
    let program = program
        .map(std::ffi::OsStr::to_owned)
        .unwrap_or_else(binary);
    let mut command = if let Some(counting) = counting {
        counting.with_program(&program)
    } else {
        assert_cmd::Command::from_std(std::process::Command::new(&program))
    };
    command
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", &fixture.root)
        .env("ONEVCS_HOME", &fixture.home)
        .current_dir(&fixture.root);
    if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
        command.env("LLVM_PROFILE_FILE", profile);
    }
    // Preserve only the forwarding shim's PATH, after clearing ambient Git config.
    if let Some(counting) = counting {
        command = counting.with_program(&program);
        command
            .env("HOME", &fixture.root)
            .env("ONEVCS_HOME", &fixture.home)
            .current_dir(&fixture.root);
    }
    command.args(["recoverable", "--json"]);
    if program == binary() || Some(&program) == decision_baseline().as_ref() {
        command.args(["--detail", detail]);
    }
    if all {
        command.arg("--all");
    }
    if let Some(token) = session {
        command.args(["--session", token]);
    } else {
        command.args(["--label", &format!("launcher={launcher}")]);
    }
    let assertion = command.assert().success();
    let rows: Vec<Value> =
        serde_json::from_slice(&assertion.get_output().stdout).expect("real recovery rows");
    for row in &rows {
        assert_eq!(
            row.get("held_by").is_some(),
            row["held_by"].is_object(),
            "an absent holder is omitted, never null"
        );
    }
    rows
}
fn semantics(rows: &[Value]) -> Value {
    Value::Array(rows.iter().map(|row| json!({
        "identity":row["identity"],"branch":row["branch"]["branch"],"base":row["branch"]["base"],
        "checkout":row["checkout"],"tip":row["tip"],"landed":row["landed"],
        "held_by":row.get("held_by"),"retirement":row.get("retirement"),"session":row["session"],
        "labels":row["labels"],"recover_command":row["recover_command"]
    })).collect())
}
fn legacy_semantics(rows: &[Value], fixture: &Fixture) -> Value {
    let mut rows = semantics(rows);
    for row in rows.as_array_mut().expect("semantic rows") {
        row.as_object_mut().unwrap().remove("tip");
    }
    serde_json::from_str(
        &serde_json::to_string(&rows)
            .unwrap()
            .replace(&fixture.root.to_string_lossy().into_owned(), "<fixture>"),
    )
    .expect("normalized baseline semantics")
}

/// The released 0.43.1 binary, where a caller supplies one to compare against live
/// and to record the oracle below from.
fn decision_baseline() -> Option<std::ffi::OsString> {
    std::env::var_os("ONEVCS_DECISION_BASELINE_BINARY")
}
/// Whole rows with the disposable fixture root spelled out of them.
fn normalized(rows: &[Value], fixture: &Fixture) -> Value {
    serde_json::from_str(
        &serde_json::to_string(rows)
            .unwrap()
            .replace(&fixture.root.to_string_lossy().into_owned(), "<fixture>"),
    )
    .expect("normalized rows")
}
/// Which launcher-filtered Decision reads the 0.43.1 oracle holds at a scale: the
/// measured launcher's, unpublished and `--all`; and at the smaller workload every
/// other launcher's unpublished rows as well, so that the sessions *not* selected are
/// the ones holding every landed, retirement and holding class.
fn decision_selections(fixture: &Fixture) -> Vec<(String, bool)> {
    let mut selections = vec![
        (fixture.launcher.clone(), false),
        (fixture.launcher.clone(), true),
    ];
    if fixture.scale == Scale::One {
        selections.extend((0..4).map(|n| (format!("fixture-launcher-{n}"), false)));
    }
    selections
}
fn decision_reads(fixture: &Fixture, program: Option<&std::ffi::OsStr>) -> Value {
    Value::Array(
        decision_selections(fixture)
            .into_iter()
            .map(|(launcher, all)| {
                let rows = query_launcher(fixture, &launcher, "decision", all, None, None, program);
                // Held by digest: the rows themselves are what any 0.43.1 binary
                // prints again, and the recorded document stays small.
                let rows = normalized(&rows, fixture);
                let count = rows.as_array().map_or(0, Vec::len);
                let rows = serde_json::to_vec(&rows).expect("rows");
                json!({"launcher": launcher, "all": all, "rows": count, "sha256": digest(&rows)})
            })
            .collect(),
    )
}
/// The release-built program that times in-process reads
/// (`crates/onevcs/examples/recoverable_latency.rs`).
fn latency_program() -> std::path::PathBuf {
    std::env::var_os("ONEVCS_RECOVERY_LATENCY")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/release/examples/recoverable_latency")
        })
}
/// `calls` in-process launcher Decision reads, and the last one's rows.
fn in_process(fixture: &Fixture, mode: &str, calls: usize) -> (Vec<telemetry::Call>, Value) {
    in_process_by(&latency_program(), fixture, mode, calls)
}
/// [`in_process`], timed by `program` — this build's timing program, or another
/// build's.
fn in_process_by(
    program: &Path,
    fixture: &Fixture,
    mode: &str,
    calls: usize,
) -> (Vec<telemetry::Call>, Value) {
    assert!(
        program.is_file(),
        "the in-process timing program {} is missing: `just recoverable-journeys` builds it",
        program.display()
    );
    let mut command = std::process::Command::new(program);
    command
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", &fixture.root)
        .env("ONEVCS_HOME", &fixture.home)
        .current_dir(&fixture.root)
        .args(["--launcher", &fixture.launcher])
        .args(["--calls", &calls.to_string(), "--mode", mode]);
    if mode == "uncached" {
        // Any `GIT_*` override refuses every proof and every in-process read, so
        // this is git's own answer.
        command.env("GIT_NAMESPACE", "");
    }
    let output = command
        .output()
        .expect("the in-process timing program runs");
    assert!(
        output.status.success(),
        "in-process {mode} reads: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).expect("timing report");
    let timed: Vec<telemetry::Call> =
        serde_json::from_value(report["samples"].clone()).expect("timed calls");
    assert_eq!(timed.len(), calls, "every requested {mode} call was timed");
    (timed, report["rows"].clone())
}
/// The rows one warm in-process read (after its priming call) and one cold one (every
/// proof and index cache removed first) answer, each by count and the SHA-256 of the
/// rows with the disposable fixture root spelled out of them — through `program`.
fn matching_answers(program: &Path, fixture: &Fixture) -> Value {
    let mut answers = serde_json::Map::new();
    for mode in ["warm", "cold"] {
        let (_, rows) = in_process_by(program, fixture, mode, 1);
        let rows = normalized(rows.as_array().expect("in-process rows"), fixture);
        let count = rows.as_array().map_or(0, Vec::len);
        let rows = serde_json::to_vec(&rows).expect("rows");
        answers.insert(
            mode.to_owned(),
            json!({"rows": count, "sha256": digest(&rows)}),
        );
    }
    Value::Object(answers)
}
/// The timing program of the build before the 10x warm read's cost was cut, where a
/// caller supplies one to compare against live and to record the oracle below from.
fn matching_baseline() -> Option<std::path::PathBuf> {
    std::env::var_os("ONEVCS_MATCHING_BASELINE_LATENCY").map(std::path::PathBuf::from)
}
fn ten(calls: Vec<telemetry::Call>) -> [telemetry::Call; 10] {
    calls.try_into().expect("ten in-process calls")
}

fn class_name(class: Class) -> &'static str {
    match class {
        Class::Landed => "landed",
        Class::Retirable => "retirable",
        Class::Superseded => "superseded",
        Class::Live => "live",
        Class::No => "no",
        Class::Unknown => "unknown",
        Class::InPart => "in-part",
    }
}
/// The landing state and retirement class a fixture class declares.
fn class_outcome(class: Class) -> (&'static str, &'static str) {
    match class {
        Class::Landed => ("yes", "retirable"),
        Class::Retirable => ("unknown", "retirable"),
        Class::Superseded => ("no", "superseded-with-changes"),
        Class::Live | Class::No => ("no", "keep"),
        Class::Unknown => ("unknown", "keep"),
        Class::InPart => ("in-part", "keep"),
    }
}

fn validate_all(fixture: &Fixture, rows: &[Value]) -> BTreeMap<String, usize> {
    assert_eq!(rows.len(), fixture.expected.len(), "all selected branches");
    let mut classes = BTreeMap::new();
    for expected in &fixture.expected {
        let row = rows
            .iter()
            .find(|row| {
                row["identity"] == expected.identity && row["branch"]["branch"] == *expected.branch
            })
            .unwrap_or_else(|| panic!("missing {} {}", expected.identity, expected.branch));
        assert_eq!(row["tip"], expected.tip.as_str());
        assert_eq!(row["session"], *expected.session);
        assert_eq!(row["labels"]["launcher"], fixture.launcher);
        let (state, retirement) = class_outcome(expected.class);
        assert_eq!(row["landed"]["state"], state, "{}", expected.branch);
        assert_eq!(
            row["retirement"]["class"], retirement,
            "{}",
            expected.branch
        );
        assert_eq!(row["held_by"].is_object(), expected.class == Class::Live);
        let actual = std::process::Command::new("git")
            .current_dir(row["checkout"].as_str().expect("checkout"))
            .args([
                "rev-parse",
                "--verify",
                &format!("refs/heads/{}", expected.branch),
            ])
            .output()
            .expect("actual Git ref");
        assert!(actual.status.success());
        assert_eq!(
            String::from_utf8(actual.stdout).expect("tip").trim(),
            expected.tip.as_str()
        );
        *classes
            .entry(class_name(expected.class).into())
            .or_insert(0) += 1;
    }
    assert_eq!(classes.len(), 7, "every recovery class is present");
    classes
}
fn clear_cache(fixture: &Fixture) {
    let path = fixture.home.join("cache/recoverable/v1");
    if path.exists() {
        std::fs::remove_dir_all(path).expect("cold cache");
    }
}
fn sample(fixture: &Fixture, expected: &[Value]) -> Sample {
    let load1 = load1();
    let start = Instant::now();
    let rows = query(fixture, "decision", false, None, None);
    let wall_ms = milliseconds(start);
    assert_eq!(
        rows, expected,
        "every timed verdict must match the correctness-validated report"
    );
    Sample {
        wall_ms,
        load1,
        rows: rows.len(),
        verdict_sha256: digest(&serde_json::to_vec(&rows).expect("verdict")),
    }
}

#[test]
fn full_workload_recovery() {
    let _exclusive = exclusive();
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/budget-records");
    std::fs::create_dir_all(&directory).expect("telemetry directory");
    let binary = binary().to_string_lossy().into_owned();
    let run_id = std::env::var("ONEVCS_RECOVERY_INVOCATION").unwrap_or_else(|_| {
        digest(format!("{} {:?}", std::process::id(), std::time::SystemTime::now()).as_bytes())
    });
    let owned_binary = directory.join("onevcs");
    std::fs::copy(&binary, &owned_binary).expect("own the producing build beside its telemetry");
    let provenance = Build {
        run_id: run_id.clone(),
        binary: "onevcs".into(),
        binary_sha256: digest(&std::fs::read(&binary).expect("current binary")),
        source_sha256: telemetry::source_fingerprint(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
        ),
    };
    let manifest = directory.join("recoverable-invocation.json");
    std::fs::write(
        &manifest,
        serde_json::to_vec(&json!({"state":"started","run_id":run_id})).unwrap(),
    )
    .expect("invalidate old invocation");
    let record_path = directory.join("recoverable.json");
    if record_path.exists() {
        std::fs::remove_file(&record_path).expect("remove stale evidence");
    }
    let start = Instant::now();
    let initial_load = load1();
    let mut preparation_ms = 0;
    let mut workloads = Vec::new();
    let mut baseline_measurements = Vec::new();
    for scale in [Scale::One, Scale::Ten] {
        let scratch = std::env::var_os("ONEPIPELINE_NODE_SCRATCH_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let root = tempfile::Builder::new()
            .prefix("recovery-workload-")
            .tempdir_in(scratch)
            .expect("empty disposable host");
        let preparation = Instant::now();
        let fixture = build(root.path(), scale).expect("production-shaped fixture");
        preparation_ms += milliseconds(preparation);
        assert!(build(root.path(), scale)
            .unwrap_err()
            .to_string()
            .contains("must be empty"));
        for (subdirectory, expected) in [
            ("sessions", scale.counts()[1]),
            ("streams", scale.counts()[3]),
        ] {
            assert_eq!(
                std::fs::read_dir(fixture.home.join(subdirectory))
                    .unwrap()
                    .count(),
                expected,
                "actual {subdirectory} files"
            );
        }
        let full = query(&fixture, "full", true, None, None);
        let decision = query(&fixture, "decision", true, None, None);
        assert_eq!(semantics(&full), semantics(&decision));
        let class_counts = validate_all(&fixture, &decision);
        let oracle_path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
            "tests/recovery-workload/oracle-{}.json",
            scale.number()
        ));
        if let Some(baseline) = std::env::var_os("ONEVCS_BASELINE_BINARY") {
            let legacy = query_program(&fixture, "full", true, None, None, Some(&baseline));
            assert_eq!(
                legacy_semantics(&legacy, &fixture),
                legacy_semantics(&full, &fixture),
                "pinned v0.42.0 label parity"
            );
            if let Some(output) = std::env::var_os("ONEVCS_BASELINE_ORACLE_DIR") {
                std::fs::write(
                    Path::new(&output).join(format!("oracle-{}.json", scale.number())),
                    serde_json::to_vec_pretty(&legacy_semantics(&legacy, &fixture)).unwrap(),
                )
                .unwrap();
            }
        }
        if oracle_path.exists() {
            let oracle: Value =
                serde_json::from_slice(&std::fs::read(&oracle_path).unwrap()).unwrap();
            assert_eq!(
                legacy_semantics(&full, &fixture),
                oracle,
                "v0.42.0 recorded oracle"
            );
        } else {
            assert!(
                std::env::var_os("ONEVCS_BASELINE_ORACLE_DIR").is_some(),
                "recorded v0.42.0 oracle is required"
            );
        }

        for class in [
            Class::Landed,
            Class::Retirable,
            Class::Superseded,
            Class::Live,
            Class::No,
            Class::Unknown,
            Class::InPart,
        ] {
            let expected = fixture
                .expected
                .iter()
                .find(|row| row.class == class)
                .expect("class session");
            let full = query(&fixture, "full", true, Some(&*expected.session), None);
            let decision = query(&fixture, "decision", true, Some(&*expected.session), None);
            assert_eq!(
                full.len(),
                1,
                "session {} selects its branch",
                expected.session
            );
            assert_eq!(semantics(&full), semantics(&decision));
            if let Some(baseline) = std::env::var_os("ONEVCS_BASELINE_BINARY") {
                assert_eq!(
                    legacy_semantics(
                        &query_program(
                            &fixture,
                            "full",
                            true,
                            Some(&*expected.session),
                            None,
                            Some(&baseline)
                        ),
                        &fixture
                    ),
                    legacy_semantics(&full, &fixture),
                    "pinned session parity"
                );
            }
        }
        let expected = query(&fixture, "decision", false, None, None);
        assert!(!expected.is_empty());
        assert_eq!(
            semantics(&query(&fixture, "full", false, None, None)),
            semantics(&expected)
        );
        let expected_rows: usize = class_counts
            .iter()
            .filter(|(class, _)| !["landed", "retirable"].contains(&class.as_str()))
            .map(|(_, count)| count)
            .sum();
        assert_eq!(expected.len(), expected_rows, "withheld-row oracle");
        clear_cache(&fixture);
        let cold = sample(&fixture, &expected);
        assert_eq!(
            query(&fixture, "decision", false, None, None),
            expected,
            "prime unchanged state"
        );
        let warm = sample(&fixture, &expected);
        let counting = Counting::installed(&fixture.root);
        clear_cache(&fixture);
        counting.clear();
        let counted = query(&fixture, "decision", false, None, Some(&counting));
        assert_eq!(counted, expected, "separate cold counting verdict");
        let cold_git = counting.calls().len();
        assert_eq!(
            query(&fixture, "decision", false, None, Some(&counting)),
            expected,
            "counting prime"
        );
        counting.clear();
        let counted = query(&fixture, "decision", false, None, Some(&counting));
        assert_eq!(counted, expected, "separate warm counting verdict");
        let warm_git = counting.calls().len();
        assert!(
            warm_git < cold_git,
            "unchanged proofs must be reused at scale {}: cold {cold_git}, warm {warm_git}",
            scale.number()
        );
        // The library call a consumer makes, in the process making it: its rows are
        // the uncached read's on every call, and that read is the CLI's.
        let (uncached, uncached_rows) = in_process(&fixture, "uncached", 1);
        assert_eq!(
            uncached_rows,
            Value::Array(expected.clone()),
            "the library and the CLI answer one launcher read"
        );
        let uncached_verdict = uncached[0].verdict_sha256.clone();
        let (warm_calls, _) = in_process(&fixture, "warm", 10);
        let cold_calls = (scale == Scale::One).then(|| in_process(&fixture, "cold", 10).0);
        for call in warm_calls.iter().chain(cold_calls.iter().flatten()) {
            assert_eq!(
                call.verdict_sha256, uncached_verdict,
                "every timed in-process call answers the uncached rows"
            );
        }
        // What `recoverable_matching` answered warm and cold before its 10x warm cost
        // was cut, recorded once from that build's timing program and compared live
        // wherever a caller supplies it: making the read cheaper changes no answer.
        let matched = matching_answers(&latency_program(), &fixture);
        let matching_oracle = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
            "tests/recovery-workload/oracle-matching-{}.json",
            scale.number()
        ));
        if let Some(before) = matching_baseline() {
            let theirs = matching_answers(&before, &fixture);
            assert_eq!(theirs, matched, "the earlier build's warm and cold rows");
            if let Some(output) = std::env::var_os("ONEVCS_BASELINE_ORACLE_DIR") {
                std::fs::write(
                    Path::new(&output).join(format!("oracle-matching-{}.json", scale.number())),
                    serde_json::to_vec_pretty(&json!({"build": "6ec1518", "answers": theirs}))
                        .unwrap(),
                )
                .unwrap();
            }
        } else {
            let oracle: Value =
                serde_json::from_slice(&std::fs::read(&matching_oracle).unwrap_or_else(|_| {
                    panic!(
                        "recorded matching oracle {} is required",
                        matching_oracle.display()
                    )
                }))
                .expect("matching oracle JSON");
            assert_eq!(
                oracle["answers"], matched,
                "the recorded earlier build's warm and cold rows"
            );
        }
        // 0.43.1's launcher-filtered Decision rows, whole: recorded once from the
        // released binary, and compared live wherever a caller supplies it.
        let decided = decision_reads(&fixture, None);
        let decision_oracle = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
            "tests/recovery-workload/oracle-decision-{}.json",
            scale.number()
        ));
        let mut baseline_cold_git = None;
        if let Some(released) = decision_baseline() {
            let theirs = decision_reads(&fixture, Some(&released));
            assert_eq!(theirs, decided, "0.43.1's launcher-filtered Decision rows");
            clear_cache(&fixture);
            counting.clear();
            let rows = query_program(
                &fixture,
                "decision",
                false,
                None,
                Some(&counting),
                Some(&released),
            );
            assert_eq!(rows, expected, "0.43.1's counted cold read");
            baseline_cold_git = Some(counting.calls().len());
            if let Some(output) = std::env::var_os("ONEVCS_BASELINE_ORACLE_DIR") {
                std::fs::write(
                    Path::new(&output).join(format!("oracle-decision-{}.json", scale.number())),
                    serde_json::to_vec(&json!({
                        "version": "0.43.1",
                        "cold_git": baseline_cold_git,
                        "reads": theirs,
                    }))
                    .unwrap(),
                )
                .unwrap();
            }
        }
        if decision_oracle.exists() || baseline_cold_git.is_none() {
            let oracle: Value =
                serde_json::from_slice(&std::fs::read(&decision_oracle).unwrap_or_else(|_| {
                    panic!(
                        "recorded 0.43.1 Decision oracle {} is required",
                        decision_oracle.display()
                    )
                }))
                .expect("Decision oracle JSON");
            assert_eq!(oracle["reads"], decided, "recorded 0.43.1 Decision rows");
            baseline_cold_git =
                baseline_cold_git.or(oracle["cold_git"].as_u64().map(|n| n as usize));
        }
        let baseline_cold_git = baseline_cold_git.expect("0.43.1's cold Git count");
        assert!(
            cold_git < baseline_cold_git,
            "a cold launcher Decision read spawns fewer Git processes than 0.43.1 at scale {}: {cold_git} against {baseline_cold_git}",
            scale.number()
        );
        eprintln!(
            "recovery scale {} cold Git {cold_git} against 0.43.1's {baseline_cold_git}",
            scale.number()
        );
        if let Some(baseline) = std::env::var_os("ONEVCS_BASELINE_BINARY") {
            let mut samples = Vec::new();
            for mode in ["cold", "warm"] {
                clear_cache(&fixture);
                let load = load1();
                let started = Instant::now();
                let rows = query_program(&fixture, "full", false, None, None, Some(&baseline));
                let wall = milliseconds(started);
                assert_eq!(
                    legacy_semantics(&rows, &fixture),
                    legacy_semantics(&expected, &fixture),
                    "baseline timed default parity"
                );
                counting.clear();
                let rows = query_program(
                    &fixture,
                    "full",
                    false,
                    None,
                    Some(&counting),
                    Some(&baseline),
                );
                assert_eq!(
                    legacy_semantics(&rows, &fixture),
                    legacy_semantics(&expected, &fixture),
                    "baseline counted parity"
                );
                samples.push(
                    json!({"mode":mode,"wall_ms":wall,"load1":load,"git":counting.calls().len()}),
                );
            }
            baseline_measurements.push(json!({"scale":scale.number(),"samples":samples}));
        }
        eprintln!(
            "recovery scale {} cold {}ms at load1 {}, {} Git; warm {}ms at load1 {}, {} Git",
            scale.number(),
            cold.wall_ms,
            cold.load1,
            cold_git,
            warm.wall_ms,
            warm.load1,
            warm_git
        );
        let slowest =
            |calls: &[telemetry::Call]| calls.iter().map(|call| call.wall_ms).fold(0.0, f64::max);
        eprintln!(
            "recovery scale {} in-process warm max {:.1}ms at load1 {}{}",
            scale.number(),
            slowest(&warm_calls),
            warm_calls[0].load1,
            cold_calls.as_ref().map_or_else(String::new, |cold| format!(
                "; cold max {:.1}ms at load1 {}",
                slowest(cold),
                cold[0].load1
            ))
        );
        workloads.push(Workload {
            scale: scale.number(),
            shape: scale.counts(),
            class_counts,
            cold,
            warm,
            cold_git,
            warm_git,
            counted_verdict_sha256: digest(&serde_json::to_vec(&counted).unwrap()),
            uncached_verdict_sha256: uncached_verdict,
            in_process_warm: ten(warm_calls),
            in_process_cold: cold_calls.map(ten),
        });
        drop(fixture);
        root.close().expect("required fixture cleanup");
    }
    if !baseline_measurements.is_empty() {
        std::fs::write(
            directory.join("baseline-v0.42.0.json"),
            serde_json::to_vec_pretty(&baseline_measurements).unwrap(),
        )
        .unwrap();
    }
    let host_root = tempfile::Builder::new()
        .prefix("recovery-host-")
        .tempdir_in(
            std::env::var_os("ONEPIPELINE_NODE_SCRATCH_DIR")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(std::env::temp_dir),
        )
        .expect("empty disposable host");
    let host_preparation = Instant::now();
    let host = host::journey(host_root.path());
    preparation_ms += milliseconds(host_preparation).min(host.build_ms);
    host_root.close().expect("required host fixture cleanup");
    let holder_root = tempfile::Builder::new()
        .prefix("recovery-holders-")
        .tempdir_in(
            std::env::var_os("ONEPIPELINE_NODE_SCRATCH_DIR")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(std::env::temp_dir),
        )
        .expect("empty disposable host");
    let holders = holders::journey(holder_root.path());
    holder_root
        .close()
        .expect("required holder fixture cleanup");
    let mut record = Record {
        version: 4,
        build: provenance.clone(),
        scenario: Scenario::LauncherDecision,
        workloads: workloads.try_into().expect("both workloads"),
        host,
        holders,
        preparation_ms,
        total_ms: milliseconds(start),
        load1: initial_load,
    };
    eprintln!(
        "recovery preparation {}ms; total {}ms; load1 {}",
        record.preparation_ms, record.total_ms, record.load1
    );
    assert_eq!(
        provenance.source_sha256,
        telemetry::source_fingerprint(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")),
        "build inputs stayed unchanged during the journey"
    );
    std::fs::write(&record_path, serde_json::to_vec_pretty(&record).unwrap())
        .expect("complete validated telemetry");
    std::fs::write(&manifest,serde_json::to_vec(&json!({"state":"complete","run_id":provenance.run_id,"binary":provenance.binary,"binary_sha256":provenance.binary_sha256,"source_sha256":provenance.source_sha256})).unwrap()).expect("matching completed invocation");
    for (reader, args) in [
        ("git-count", vec!["--scale", "1", "--cold"]),
        ("git-count", vec!["--scale", "1", "--warm"]),
        ("git-count", vec!["--scale", "10", "--cold"]),
        ("git-count", vec!["--scale", "10", "--warm"]),
        ("git-count", vec!["--journey-time"]),
        ("latency", vec!["--scale", "1", "--warm"]),
        ("latency", vec!["--scale", "10", "--warm"]),
        ("latency", vec!["--scale", "1", "--cold"]),
    ] {
        let result = directory.join("sdk-result.json");
        let status = std::process::Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
            .arg(format!("scripts/recoverable-{reader}-budget.mjs"))
            .args(args)
            .env("ONEBUDGETSPEC_RESULT", &result)
            .status()
            .expect("real read-only budget reader");
        assert!(status.success(), "journey-to-reader path");
        assert!(std::fs::metadata(&result).unwrap().len() > 0, "SDK report");
        std::fs::remove_file(result).unwrap();
    }
    record.total_ms = milliseconds(start);
    std::fs::write(&record_path, serde_json::to_vec_pretty(&record).unwrap())
        .expect("elapsed time includes reader validation and cleanup");
    eprintln!("recovery validated total {}ms", record.total_ms);
}

/// The timing program refuses what it cannot use — exit 2, naming it — and a read
/// that fails is exit 1, naming that, so a broken timing run is never a report.
#[test]
fn the_latency_program_refuses_what_it_cannot_use() {
    let program = latency_program();
    assert!(
        program.is_file(),
        "the in-process timing program {} is missing: `just recoverable-journeys` builds it",
        program.display()
    );
    let scratch = tempfile::tempdir().expect("scratch state root");
    let run = |args: &[&str], home: Option<&Path>| {
        let mut command = std::process::Command::new(&program);
        command
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", scratch.path())
            .args(args);
        if let Some(home) = home {
            command.env("ONEVCS_HOME", home);
        }
        let output = command.output().expect("the timing program runs");
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
            output.stdout.is_empty(),
        )
    };
    let home = scratch.path().join("home");
    for (args, refusal) in [
        (
            vec!["--launcher", "x", "--calls", "0", "--mode", "warm"],
            "is not a positive count",
        ),
        (
            vec!["--launcher", "x", "--calls", "1", "--mode", "hot"],
            "is not warm, cold, uncached or once",
        ),
        (
            vec![
                "--launcher",
                "x",
                "--selection",
                "host",
                "--calls",
                "1",
                "--mode",
                "once",
            ],
            "are alternatives",
        ),
        (
            vec![
                "--launcher",
                "x",
                "--holders",
                "r",
                "--calls",
                "1",
                "--mode",
                "once",
            ],
            "are alternatives",
        ),
        (
            vec!["--launcher", "a\nb", "--calls", "1", "--mode", "warm"],
            "is not a label value",
        ),
        (
            vec![
                "--launcher",
                "x",
                "--calls",
                "1",
                "--mode",
                "warm",
                "--retain-kib",
                "0",
            ],
            "is not a count from 1 to",
        ),
        (
            vec!["--calls", "1", "--mode", "warm"],
            "--launcher is required",
        ),
    ] {
        let (code, stderr, silent) = run(&args, Some(&home));
        assert_eq!(code, Some(2), "{args:?}: {stderr}");
        assert!(
            stderr.contains(refusal),
            "{args:?} names {refusal:?}: {stderr}"
        );
        assert!(silent, "{args:?} prints no report");
    }
    let (code, stderr, _) = run(&["--launcher", "x", "--calls", "1", "--mode", "warm"], None);
    assert_eq!(code, Some(2), "{stderr}");
    assert!(
        stderr.contains("ONEVCS_HOME names no state root"),
        "{stderr}"
    );
    let (code, stderr, silent) = run(
        &["--launcher", "x", "--calls", "1", "--mode", "cold"],
        Some(&home),
    );
    assert_eq!(code, Some(2), "{stderr}");
    assert!(stderr.contains("is not a directory"), "{stderr}");
    assert!(silent, "a missing state root prints no report");
    // A state root whose registry is not a document is a read that failed.
    std::fs::create_dir_all(&home).expect("state root");
    std::fs::write(home.join("registry.json"), "{broken").expect("broken registry");
    let (code, stderr, silent) = run(
        &["--launcher", "x", "--calls", "1", "--mode", "warm"],
        Some(&home),
    );
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("recoverable_matching failed"), "{stderr}");
    assert!(silent, "a failed read prints no report");
    let (code, stderr, silent) = run(
        &["--holders", "r", "--calls", "1", "--mode", "once"],
        Some(&home),
    );
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("session_holders failed"), "{stderr}");
    assert!(silent, "a failed holder read prints no report");

    // A cold read answers from nothing a read left behind, its decision records included;
    // a warm one keeps both. The clearing comes before the read this state root fails.
    let left = [
        home.join("cache/recoverable/v1/left.json"),
        home.join("decisions/v1/identity/branch.json"),
    ];
    let leave = || {
        for file in &left {
            std::fs::create_dir_all(file.parent().expect("a parent")).expect("directories");
            std::fs::write(file, "{}").expect("what a read left");
        }
    };
    leave();
    run(
        &["--launcher", "x", "--calls", "1", "--mode", "warm"],
        Some(&home),
    );
    assert!(left.iter().all(|file| file.exists()), "warm keeps them");
    for mode in ["cold", "uncached"] {
        leave();
        run(
            &["--launcher", "x", "--calls", "1", "--mode", mode],
            Some(&home),
        );
        for file in &left {
            assert!(!file.exists(), "{mode} leaves {}", file.display());
        }
    }
}

/// Reads made before any window is measured. Resident memory climbs steeply through
/// them while the allocator fills its per-thread arenas, which is not retention.
const WARM_UP_READS: usize = 200;
/// Reads in each of the equal windows after the warm-up.
const WINDOW_READS: usize = 50;
const WINDOWS: usize = 5;
/// What a read must add in every window to count as retaining. Not zero, because the
/// arenas still creep after the warm-up: over ten healthy processes of 1,000 to 1,800
/// reads, the slowest of any four consecutive steps was at most 7 KiB a read, and with
/// a single arena resident memory was flat.
const RETAINED_KIB_PER_READ: u64 = 32;

/// The median resident memory of each window after the warm-up.
fn resident_windows(resident_kib: &[u64]) -> Vec<u64> {
    resident_kib[WARM_UP_READS..]
        .chunks_exact(WINDOW_READS)
        .map(|window| {
            let mut window = window.to_vec();
            window.sort_unstable();
            window[WINDOW_READS / 2]
        })
        .collect()
}

/// Whether memory kept rising: every window above the one before it by what a
/// retaining read adds. Settling, however large its steps, has a window that does not.
fn keeps_rising(windows: &[u64]) -> bool {
    // llmlint: ignore[tests_hold_no_nonfunctional_thresholds] The repeated-read check detects a leak (resident memory that keeps rising across equal windows after warm-up), a behaviour of the recovery read rather than a cost budget.
    let step = RETAINED_KIB_PER_READ * WINDOW_READS as u64;
    windows.windows(2).all(|pair| pair[1] >= pair[0] + step)
}

/// Repeats the warm read in one process given `extra` arguments, and answers what the
/// repeated reads left behind, or nothing where they left nothing.
fn left_by_repeated_reads(extra: &[&str]) -> Option<String> {
    let _exclusive = exclusive();
    let scratch = std::env::var_os("ONEPIPELINE_NODE_SCRATCH_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let root = tempfile::Builder::new()
        .prefix("recovery-repeated-")
        .tempdir_in(scratch)
        .expect("empty disposable host");
    let fixture = build(root.path(), Scale::One).expect("production-shaped fixture");
    let program = latency_program();
    assert!(
        program.is_file(),
        "the in-process timing program {} is missing: `just recoverable-journeys` builds it",
        program.display()
    );
    let reads = WARM_UP_READS + WINDOWS * WINDOW_READS;
    let output = std::process::Command::new(&program)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", &fixture.root)
        .env("ONEVCS_HOME", &fixture.home)
        .current_dir(&fixture.root)
        .args(["--launcher", &fixture.launcher, "--mode", "warm"])
        .args(["--calls", &reads.to_string()])
        .args(extra)
        .output()
        .expect("the timing program runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).expect("timing report");
    let verdicts: std::collections::BTreeSet<&str> = report["samples"]
        .as_array()
        .expect("samples")
        .iter()
        .map(|sample| sample["verdict_sha256"].as_str().expect("verdict"))
        .collect();
    assert_eq!(
        verdicts.len(),
        1,
        "every repeated read answers the same rows"
    );
    let (resident, threads): (Vec<u64>, Vec<u64>) = report["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .map(|after| {
            (
                after["rss_kib"].as_u64().expect("resident memory"),
                after["threads"].as_u64().expect("thread count"),
            )
        })
        .unzip();
    assert_eq!(resident.len(), reads, "every read reported what it left");
    let threads: std::collections::BTreeSet<u64> = threads.into_iter().collect();
    assert_eq!(
        threads.len(),
        1,
        "no read leaves a thread behind: {threads:?}"
    );
    let windows = resident_windows(&resident);
    assert_eq!(windows.len(), WINDOWS, "every window was read");
    let figures = format!(
        "{reads} reads in one process: median resident KiB per {WINDOW_READS} reads after {WARM_UP_READS} warm-up reads {windows:?}; threads {threads:?}"
    );
    eprintln!("{figures}");
    drop(fixture);
    root.close().expect("required fixture cleanup");
    keeps_rising(&windows).then_some(figures)
}

/// A long-lived caller repeats this read for hours, so one process making it hundreds
/// of times holds its threads and, once warm, its memory: every repository a read opens
/// is closed inside that read, and no work is left behind for a later one.
#[test]
fn repeating_the_read_in_one_process_keeps_memory_and_threads_bounded() {
    let left = left_by_repeated_reads(&[]);
    assert!(
        left.is_none(),
        "resident memory rose in every window: {left:?}"
    );
}

/// The check above, over a process that does retain memory on every read.
#[test]
fn a_process_retaining_memory_on_every_read_is_caught() {
    // Past the size malloc serves from its arenas, whose already resident free memory
    // would hide the first of what is kept.
    let retained = (8 * RETAINED_KIB_PER_READ).to_string();
    let left = left_by_repeated_reads(&["--retain-kib", &retained]);
    assert!(
        left.is_some(),
        "{retained} KiB retained on every read was not caught"
    );
}

#[test]
fn memory_that_settles_is_not_retention_and_memory_that_keeps_rising_is() {
    let reads = WARM_UP_READS + WINDOWS * WINDOW_READS;
    // The rise that failed a healthy process when the baseline was its first reads,
    // then one more arena filling long after the warm-up.
    let settling: Vec<u64> = (0..reads)
        .map(|read| match read {
            0..WARM_UP_READS => 60_088 + 44 * read as u64,
            _ if read < WARM_UP_READS + 2 * WINDOW_READS => 68_872,
            _ => 68_872 + 3 * 1024,
        })
        .collect();
    assert!(!keeps_rising(&resident_windows(&settling)));

    let retaining: Vec<u64> = settling
        .iter()
        .enumerate()
        .map(|(read, resident)| resident + RETAINED_KIB_PER_READ * read as u64)
        .collect();
    assert!(keeps_rising(&resident_windows(&retaining)));
}
