//! The measurements the budgets beside this file are judged from: how long each read takes
//! over a host's full history, and how much more each reads when history that has nothing to
//! do with its question is added.
//!
//! The set is taken once. Every process run is kept, and nothing here looks at a threshold.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use onevcs_testing::history::HistoryShape;
use onevcs_testing::recovery::{age_host, build_host, Fixture};
use serde_json::{json, Value};

use crate::status;
use crate::support::{copied, said, settle, traced, Host};

/// Fresh processes of each read.
const RUNS: usize = 10;
/// How long the stand-in takes to answer, as GitHub was found to from a host.
const GITHUB_MS: u64 = 570;
/// The asks the landings of 45 branches over 9 repositories are split into.
const ASKS: usize = 26;

fn history(sessions: usize) -> Host {
    Host::of(&HistoryShape {
        repositories: 20,
        sessions,
        bytes_per_session: 17_000,
        undecided_branches: 45,
        seed: 20_261_231,
    })
}

/// The undecided branches as a host listing asks about them: each ask of one repository.
fn asks(host: &Host) -> Value {
    let mut by_repository: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for branch in &host.history.undecided {
        let asked = by_repository.entry(&branch.repository).or_default();
        asked.push(&branch.branch);
    }
    assert_eq!(by_repository.len(), 9, "the workload: nine repositories");
    let mut asks: Vec<(&str, Vec<&str>)> = by_repository.into_iter().collect();
    while asks.len() < ASKS {
        let most = (0..asks.len())
            .max_by_key(|at| asks[*at].1.len())
            .expect("an ask");
        let (repository, branches) = &mut asks[most];
        let rest = branches.split_off(branches.len() / 2);
        let rest = (*repository, rest);
        asks.push(rest);
    }
    asks.iter()
        .map(|(repository, branches)| {
            let mut question = vec!["landings", repository];
            question.extend(branches);
            json!(question)
        })
        .collect()
}

/// `onevcs_testing::recovery`'s host, aged, with a history's streams beside its own.
struct Recovery {
    _dir: tempfile::TempDir,
    fixture: Fixture,
    own: Vec<PathBuf>,
}

impl Recovery {
    fn new() -> Self {
        let under = std::env::var_os("ONEPIPELINE_NODE_SCRATCH_DIR")
            .map_or_else(std::env::temp_dir, PathBuf::from);
        let dir = tempfile::tempdir_in(under).expect("a directory");
        let fixture = build_host(dir.path()).expect("the recovery fixture");
        age_host(&fixture).expect("the fixture aged");
        // Every third checkout carries what large files, a submodule or a worktree's own
        // settings leave in an ordinary one.
        for at in (0..20).step_by(3) {
            let checkout = fixture.root.join(format!("checkouts/h{at}"));
            for (key, value) in [
                ("lfs.repositoryformatversion", "0"),
                ("lfs.https://lfs.example.invalid/it.access", "basic"),
                ("submodule.vendor.url", "https://example.invalid/vendor.git"),
                ("submodule.vendor.active", "true"),
                ("extensions.worktreeConfig", "true"),
            ] {
                let mut config = Command::new("git");
                config.arg("-C").arg(&checkout).args(["config", key, value]);
                said(&mut config);
            }
        }
        let own = streams(&fixture.home);
        Recovery {
            _dir: dir,
            fixture,
            own,
        }
    }

    /// Put `host`'s streams beside the fixture's own, in place of any other history's.
    fn beside(&self, host: &Host) {
        for stream in streams(&self.fixture.home) {
            if !self.own.contains(&stream) {
                std::fs::remove_file(stream).expect("a stream of another history");
            }
        }
        let from = host.home().join("streams");
        copied(&from.join("."), &self.fixture.home.join("streams"));
    }

    fn reads(&self, host: &Host) -> Command {
        let mut command = host.onevcs(&self.fixture.home, &["recoverable"]);
        command.env("HOME", &self.fixture.root);
        command
    }
}

fn streams(home: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(home.join("streams"))
        .expect("the streams")
        .map(|entry| entry.expect("a stream").path())
        .collect()
}

/// The six reads, each as the command one process of it is.
fn reads(host: &Host, recovery: &Recovery) -> Vec<(&'static str, Command)> {
    let (open, url) = status::open(host);
    let idle = &host.history.undecided[1].branch;
    let base = host.checkout("github.com/synthetic/r0");
    let landed = host.git(&base, &["rev-parse", "main~3"]);
    let status = |reference: &str| host.onevcs(host.home(), &["status", reference]);
    vec![
        ("recoverable", recovery.reads(host)),
        ("status of a branch with nothing open", status(idle)),
        ("status of a branch with an open change", status(&open)),
        ("status of a change's address", status(&url)),
        ("status of a landed commit", status(&landed)),
        (
            "landings of 45 branches",
            host.asks(host.home(), &asks(host)),
        ),
    ]
}

/// One process of `command`: its seconds, and its CPU seconds, as the shell that waited for
/// it accounts them.
fn timed(command: &Command) -> (f64, f64) {
    let mut shell = Command::new("bash");
    shell
        .args([
            "-c",
            "TIMEFORMAT='%R %U %S'; time \"$@\" >/dev/null",
            "timed",
        ])
        .arg(command.get_program())
        .args(command.get_args())
        .env_clear()
        .envs(
            command
                .get_envs()
                .filter_map(|(key, value)| Some((key, value?))),
        );
    if let Some(directory) = command.get_current_dir() {
        shell.current_dir(directory);
    }
    let ran = shell.output().expect("bash");
    let said = String::from_utf8_lossy(&ran.stderr).into_owned();
    assert!(ran.status.success(), "{:?}: {said}", command.get_args());
    // The shell writes its account after whatever the read itself said.
    let taken: Vec<f64> = said
        .lines()
        .last()
        .expect("the shell's account")
        .split_whitespace()
        .map(|number| number.parse().expect("seconds"))
        .collect();
    (taken[0], taken[1] + taken[2])
}

fn load1() -> f64 {
    let said = std::fs::read_to_string("/proc/loadavg").expect("the load");
    let first = said.split(' ').next().expect("a load");
    first.parse().expect("a load")
}

/// Every read run once, so each has written what it keeps, and everything it read settled.
fn warmed(reads: &[(&'static str, Command)]) {
    for _ in 0..2 {
        settle();
        for (_, command) in reads {
            timed(command);
        }
    }
}

fn read(reads: &[(&'static str, Command)], host: &Host) -> Value {
    reads
        .iter()
        .map(|(name, command)| {
            host.github.asked();
            let traced = traced(command);
            let asked = host.github.asked().len();
            let counted = json!({
                "bytes": traced.bytes, "opens": traced.opened(), "git": traced.git.len(),
                "github_requests": asked,
            });
            ((*name).to_owned(), counted)
        })
        .collect::<serde_json::Map<String, Value>>()
        .into()
}

#[test]
fn measures_the_reads_over_a_full_history_and_over_a_tenth_of_it() {
    let recovery = Recovery::new();
    let small = history(600);
    small.github.takes(0);
    recovery.beside(&small);
    let over_small = reads(&small, &recovery);
    warmed(&over_small);
    let before = read(&over_small, &small);

    let full = history(6_000);
    full.github.takes(0);
    recovery.beside(&full);
    let over_full = reads(&full, &recovery);
    warmed(&over_full);
    let after = read(&over_full, &full);

    full.github.takes(GITHUB_MS);
    let load_before = load1();
    let taken: serde_json::Map<String, Value> = over_full
        .iter()
        .map(|(name, command)| {
            let runs: Vec<(f64, f64)> = (0..RUNS).map(|_| timed(command)).collect();
            let seconds: Vec<f64> = runs.iter().map(|(seconds, _)| *seconds).collect();
            let cpu: Vec<f64> = runs.iter().map(|(_, cpu)| *cpu).collect();
            (
                (*name).to_owned(),
                json!({"seconds": seconds, "cpu_seconds": cpu}),
            )
        })
        .collect();
    let bytes_of = |host: &Host| -> u64 {
        let sizes = streams(host.home());
        sizes
            .iter()
            .map(|path| path.metadata().expect("a size").len())
            .sum()
    };
    let record = json!({
        "runs": taken, "small": before, "full": after, "github_ms": GITHUB_MS,
        "stream_bytes": {"small": bytes_of(&small), "full": bytes_of(&full)},
        "load1_before": load_before, "load1_after": load1(),
    });
    let kept = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/budget-records/history-workload.json");
    std::fs::create_dir_all(kept.parent().expect("a parent")).expect("a directory");
    std::fs::write(kept, format!("{record:#}\n")).expect("the record");
}
