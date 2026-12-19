//! What recording costs each `gh` call, measured over the release binary and kept for the
//! budgets beside this file. Nothing here holds a figure to a threshold.
//!
//! Each call is made four ways in turn: straight to the stand-in, through the shim with
//! recording off, through it with nowhere to write, and recorded. What each adds to the one
//! before it is the process start, the reading of the debug output and the record's append.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use serde_json::json;
use time::macros::format_description;
use time::OffsetDateTime;

/// The calls timed.
const CALLS: usize = 200;
/// The peak hour's recorded calls, already in the file each new record is appended to.
const RECORDS: usize = 20_000;
const REQUEST: [&str; 2] = [
    "api",
    "repos/acme/alpha/pulls?state=closed&per_page=1&head=acme:nope",
];

/// Everything the workload runs in.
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
        let day = format_description!("[year]-[month]-[day]");
        let day = self.sent.format(day).expect("a day");
        self.store()
            .join("records")
            .join(day)
            .join(format!("{:02}.jsonl", self.sent.hour()))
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
fn each_call_through_the_shim_adds_one_record_to_a_full_hour() {
    let onevcs = std::env::var_os("ONEVCS_USAGE_WORKLOAD_BINARY")
        .map_or_else(|| assert_cmd::cargo::cargo_bin("onevcs"), PathBuf::from);
    let executable = std::fs::metadata(&onevcs).is_ok_and(|it| it.permissions().mode() & 1 != 0);
    assert!(
        onevcs.is_absolute() && executable,
        "{} is the binary timed",
        onevcs.display()
    );
    let host = Host::new(&onevcs);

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
    let kept = json!({
        "direct_ms": direct,
        "unrecorded_ms": unrecorded,
        "parsed_ms": parsed,
        "recorded_ms": recorded,
        "records_before": records_before,
        "record_bytes": record.len() + 1,
        "load1_before": load1_before,
        "load1_after": load1_after,
    });
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/budget-records");
    std::fs::create_dir_all(&directory).expect("the budgets' records");
    std::fs::write(directory.join("usage-workload.json"), format!("{kept}\n")).expect("a record");
}
