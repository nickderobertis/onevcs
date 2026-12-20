//! What recording costs each `gh` call, and what a machine's recorded days cost to keep and
//! to report from, measured over the release binary and kept for the budgets beside this file.
//! Nothing here holds a figure to a threshold.
//!
//! Each call is made four ways in turn: straight to the stand-in, through the shim with
//! recording off, through it with nowhere to write, and recorded. What each adds to the one
//! before it is the process start, the reading of the debug output and the record's append.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use serde_json::{json, Value};
use time::macros::format_description;
use time::OffsetDateTime;

mod day;

const CALLS: usize = 200;
/// The peak hour's recorded calls, already in the file each new record is appended to.
const RECORDS: usize = 20_000;
/// How many days back the store's copies of the day lie: the newest is the first whose every
/// hour is old enough to compress.
const OLDER_DAYS: std::ops::RangeInclusive<i64> = 2..=29;
const REQUEST: [&str; 2] = [
    "api",
    "repos/acme/alpha/pulls?state=closed&per_page=1&head=acme:nope",
];

struct Host {
    _dir: tempfile::TempDir,
    root: PathBuf,
    sent: OffsetDateTime,
}

impl Host {
    /// A machine whose `gh` is the stand-in, with `onevcs`'s shim before it.
    fn new(onevcs: &Path) -> Self {
        let dir = tempfile::tempdir().expect("a host");
        let root = dir.path().to_owned();
        for name in ["bin", "shim", "config"] {
            std::fs::create_dir(root.join(name)).expect("a directory");
        }
        let built = Command::new("rustc")
            .args(["--edition", "2021", "-O", "-o"])
            .arg(root.join("bin/gh"))
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/usage-workload/gh.rs"))
            .output()
            .expect("rustc, of the toolchain this suite runs under");
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        let host = Self {
            _dir: dir,
            root,
            sent: OffsetDateTime::now_utc(),
        };
        host.lays_down_the_debug_output();
        std::fs::write(
            host.root.join("config/hosts.yml"),
            "github.com:\n    user: dana\n",
        )
        .expect("hosts.yml");
        let installed = host
            .command(onevcs)
            .args(["usage", "shim", "install", "--dir"])
            .arg(host.root.join("shim"))
            .output()
            .expect("onevcs runs");
        assert!(installed.status.success(), "{installed:?}");
        host
    }

    /// What real `gh` printed of one REST request, as if it was sent now.
    fn lays_down_the_debug_output(&self) {
        let captured =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/gh-debug/rest-query.txt");
        let captured = std::fs::read_to_string(captured).expect("the captured debug output");
        let seconds = format_description!("[year]-[month]-[day] [hour]:[minute]:[second]");
        let sent = self.sent.format(seconds).expect("a time");
        let reset = self.sent.unix_timestamp() + 1800;
        let shown = captured
            .replace(
                "{at}",
                &format!("{sent}.494720897 +0000 UTC m=+0.119176199"),
            )
            .replace("{date}", "Fri, 01 Jan 2100 00:00:00 GMT")
            .replace("{reset}", &reset.to_string());
        std::fs::write(self.root.join("bin/debug"), shown).expect("its debug output");
    }

    fn command(&self, program: &Path) -> Command {
        let mut command = Command::new(program);
        let inherited = std::env::var_os("PATH").unwrap_or_default();
        let path = [self.root.join("shim"), self.root.join("bin")]
            .into_iter()
            .chain(std::env::split_paths(&inherited));
        command
            .env_clear()
            .env("PATH", std::env::join_paths(path).expect("a PATH"))
            .env("HOME", &self.root)
            .env("GH_CONFIG_DIR", self.root.join("config"))
            .env(onevcs_usage::DIR_ENV, self.store())
            .current_dir(&self.root);
        command
    }

    fn store(&self) -> PathBuf {
        self.root.join("usage")
    }

    /// How long one call of `program` takes, in milliseconds.
    fn takes(&self, program: &str, env: &[(&str, &str)]) -> f64 {
        let mut command = self.command(&self.root.join(program));
        command
            .args(REQUEST)
            .envs(env.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let began = Instant::now();
        let ended = command.status().expect("the call is made");
        let taken = began.elapsed().as_secs_f64() * 1000.0;
        assert!(ended.success(), "{program} {env:?}: {ended}");
        taken
    }

    /// The one file every record of this run is in, the hour being the stand-in's.
    fn records(&self) -> PathBuf {
        self.hour_at(self.sent)
    }

    fn hour_at(&self, at: OffsetDateTime) -> PathBuf {
        let day = format_description!("[year]-[month]-[day]");
        let day = at.format(day).expect("a day");
        self.store()
            .join("records")
            .join(day)
            .join(format!("{:02}.jsonl", at.hour()))
    }

    fn lines(&self) -> Vec<String> {
        let text = std::fs::read_to_string(self.records()).expect("the hour's records");
        text.lines().map(str::to_owned).collect()
    }
}

fn load1() -> String {
    let load = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    load.split(' ')
        .next()
        .filter(|it| !it.is_empty())
        .unwrap_or("unknown")
        .to_owned()
}

#[test]
fn the_recording_of_a_call_and_a_machine_s_recorded_days_are_measured() {
    let onevcs = std::env::var_os("ONEVCS_USAGE_WORKLOAD_BINARY")
        .map_or_else(|| assert_cmd::cargo::cargo_bin("onevcs"), PathBuf::from);
    let executable = std::fs::metadata(&onevcs).is_ok_and(|it| it.permissions().mode() & 1 != 0);
    assert!(
        onevcs.is_absolute() && executable,
        "{} is the binary timed",
        onevcs.display()
    );
    let calls = each_call_through_the_shim_adds_one_record_to_a_full_hour(&onevcs);
    let store = a_day_beside_older_compressed_ones_says_where_its_peak_hour_went(&onevcs);
    let Value::Object(mut kept) = calls else {
        unreachable!("the calls' figures are an object")
    };
    kept.insert("store".to_owned(), store);
    let kept = Value::Object(kept);
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/budget-records");
    std::fs::create_dir_all(&directory).expect("the budgets' records");
    std::fs::write(directory.join("usage-workload.json"), format!("{kept}\n")).expect("a record");
}

fn each_call_through_the_shim_adds_one_record_to_a_full_hour(onevcs: &Path) -> Value {
    let host = Host::new(onevcs);

    // One call records what each of the hour's others looked like, and has `gh` asked for its
    // token, which no later call does.
    host.takes("shim/gh", &[]);
    let record = host.lines().pop().expect("the first call's record");
    assert!(record.contains("\"outcome\":\"answered\""), "{record}");
    std::fs::write(host.records(), format!("{record}\n").repeat(RECORDS)).expect("a full hour");
    let unrecorded = [(onevcs_usage::DISABLE_ENV, "1")];
    let parsed = [(onevcs_usage::DIR_ENV, "")];
    for env in [&[][..], &unrecorded, &parsed] {
        host.takes("bin/gh", env);
        host.takes("shim/gh", env);
    }
    let records_before = host.lines().len();

    let load1_before = load1();
    let mut taken = [const { Vec::new() }; 4];
    for _ in 0..CALLS {
        taken[0].push(host.takes("bin/gh", &[]));
        taken[1].push(host.takes("shim/gh", &unrecorded));
        taken[2].push(host.takes("shim/gh", &parsed));
        taken[3].push(host.takes("shim/gh", &[]));
    }
    let load1_after = load1();

    let lines = host.lines();
    assert_eq!(
        lines.len(),
        records_before + CALLS,
        "one record a call, and none lost"
    );
    assert!(lines[records_before..].iter().all(|line| *line == record));
    let [direct, unrecorded, parsed, recorded] = taken;
    json!({
        "direct_ms": direct,
        "unrecorded_ms": unrecorded,
        "parsed_ms": parsed,
        "recorded_ms": recorded,
        "records_before": records_before,
        "record_bytes": record.len() + 1,
        "load1_before": load1_before,
        "load1_after": load1_after,
    })
}

/// How long `command` takes to its end, in milliseconds, and what it printed.
fn timed(mut command: Command) -> (f64, String) {
    let began = Instant::now();
    let ended = command.output().expect("the binary runs");
    let taken = began.elapsed().as_secs_f64() * 1000.0;
    assert!(ended.status.success(), "{command:?}: {ended:?}");
    (taken, String::from_utf8(ended.stdout).expect("UTF-8"))
}

fn lines_in(bytes: &[u8]) -> usize {
    bytes.iter().filter(|byte| **byte == b'\n').count()
}

/// One day's plain hours, and before them [`OLDER_DAYS`] compressed by `onevcs usage compact`: the
/// latest window the machine ran out of, reported from that.
fn a_day_beside_older_compressed_ones_says_where_its_peak_hour_went(onevcs: &Path) -> Value {
    let host = Host::new(onevcs);
    let store = host.store();
    let hour = host.sent.unix_timestamp().div_euclid(3600) * 3600;
    let ended = OffsetDateTime::from_unix_timestamp(hour).expect("an hour");
    std::env::set_var(onevcs_usage::DIR_ENV, &store);
    day::write(ended);
    // Whose token it is was asked once, long ago.
    let owners = store.join("owners");
    std::fs::create_dir_all(&owners).expect("a directory");
    let known = json!({
        "schema_version": 1, "state": "known", "account": {"id": 1, "login": "dana"},
        "attempts": 1, "last_attempt_at": "2026-01-01T00:00:00.000Z",
    });
    let owner = owners.join(format!("{}.json", day::FINGERPRINT));
    std::fs::write(owner, format!("{known}\n")).expect("its account");

    let of_the_day = day::hours(&store);
    let newest = *OLDER_DAYS.start();
    let (mut plain_bytes, mut recorded) = (0, 0);
    for (date, file) in &of_the_day {
        let lines = std::fs::read_to_string(file).expect("an hour's records");
        plain_bytes += lines.len();
        recorded += lines_in(lines.as_bytes());
        let copy = day::moved(&store, *date, file, newest);
        std::fs::write(copy, day::earlier(&lines, *date, newest)).expect("an older hour");
    }
    assert_eq!(recorded, day::RECORDS, "every call is recorded");

    let mut compact = host.command(onevcs);
    compact.args(["usage", "compact"]);
    let (compacted_ms, said) = timed(compact);
    assert_eq!(
        said,
        format!(
            "hours compressed: {}; days deleted: 0; CI artifacts deleted: 0\n",
            of_the_day.len()
        )
    );
    let is_compressed = |file: &Path| file.extension().is_some_and(|kind| kind == "gz");
    let after = day::hours(&store);
    let (mut compressed_bytes, mut compressed) = (0, 0);
    for (date, file) in after.iter().filter(|(_, file)| is_compressed(file)) {
        let packed = std::fs::read(file).expect("a compressed hour");
        compressed_bytes += packed.len();
        let mut lines = Vec::new();
        std::io::Read::read_to_end(
            &mut flate2::read::GzDecoder::new(packed.as_slice()),
            &mut lines,
        )
        .expect("its lines");
        compressed += lines_in(&lines);
        for days in OLDER_DAYS.skip(1) {
            let older = day::moved(&store, *date, file, days - newest);
            std::fs::write(older, &packed).expect("an older hour");
        }
    }
    assert_eq!(compressed, day::RECORDS, "and none is lost compressed");
    let compressed_hours = day::hours(&store)
        .iter()
        .filter(|(_, file)| is_compressed(file))
        .count();
    assert_eq!(compressed_hours, of_the_day.len() * OLDER_DAYS.count());
    for (date, file) in &of_the_day {
        assert!(file.exists(), "an hour under 48 past stays plain");
        assert!(!day::moved(&store, *date, file, newest).exists());
    }

    let report = |store: &Path, window: &str, resource: Option<&str>| {
        let mut report = host.command(onevcs);
        report
            .env(onevcs_usage::DIR_ENV, store)
            .args(["usage", "report", "--json", "--window", window]);
        report.args(resource.into_iter().flat_map(|name| ["--resource", name]));
        timed(report)
    };
    let reset = day::exhausted_reset(ended);
    let load1_before = load1();
    let mut asked = host.command(onevcs);
    asked.args(["usage", "report", "--window", "last-exhausted"]);
    let (report_ms, human) = timed(asked);
    let load1_after = load1();
    assert!(human.contains(&format!("resetting at {reset}")), "{human}");
    let nowhere = host.root.join("nothing-recorded");
    let (start_ms, _) = report(&nowhere, &reset.to_string(), None);
    // Every record of the window read and sorted, and none of them in the answer.
    let (read_ms, _) = report(&store, &reset.to_string(), Some("search"));
    let (answered_ms, answer) = report(&store, &reset.to_string(), Some("core"));
    let answer: Value = serde_json::from_str(&answer).expect("a report");
    let section = &answer["windows"][0]["sections"][0];
    assert_eq!(section["total"]["used"], 5_000);
    assert_eq!(
        section["rate_limited"]["primary"]["calls"],
        u64::try_from(day::REFUSED).expect("a count")
    );
    // The window's hour, the one before it and the one after.
    let span = reset - 7200..reset + 3600;
    let records_read: usize = (0..3)
        .map(|nth| OffsetDateTime::from_unix_timestamp(span.start + nth * 3600).expect("an hour"))
        .map(|at| {
            let file = host.hour_at(at);
            lines_in(&std::fs::read(file).expect("an hour's records"))
        })
        .sum();
    assert!(records_read > day::PEAK);

    json!({
        "records": recorded,
        "plain_bytes": plain_bytes,
        "compressed_bytes": compressed_bytes,
        "compacted_ms": compacted_ms,
        "report_ms": report_ms,
        "start_ms": start_ms,
        "read_ms": read_ms,
        "answered_ms": answered_ms,
        "records_read": records_read,
        "load1_before": load1_before,
        "load1_after": load1_after,
    })
}
