//! The measurements the budgets beside this file are judged from: how long each read takes
//! over a host's full history, and how much more each reads when history that has nothing to
//! do with its question is added.
//!
//! Both sizes are one history: 5,400 of its sessions, none of which any read asks about, are
//! held aside while the first is measured and put back, untouched, for the second. So the
//! repositories, their refs and every stream a read asks about are the same in both, which is
//! asserted, as is that each read gives the same answer. Who holds eight repositories is
//! timed over the whole history alone.
//!
//! The set is taken once. Every process run is kept, and nothing here looks at a threshold.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use onevcs_testing::history::{HistoryBranch, HistoryShape};
use onevcs_testing::recovery::{age_host, build_host, Fixture};
use serde_json::{json, Value};

use crate::support::{said, settle, traced, Host};
use crate::{holders, status};

/// Fresh processes of each read.
const RUNS: usize = 10;
/// How long the stand-in takes to answer, as GitHub was found to from a host.
const GITHUB_MS: u64 = 570;
/// The asks the landings of 45 branches over 9 repositories are split into.
const ASKS: usize = 26;

/// The closed sessions of the whole history, and of it with the unrelated ones held aside.
const SESSIONS: usize = 6_000;
const FEWER: usize = 600;

fn history() -> Host {
    Host::of(&HistoryShape {
        repositories: 20,
        sessions: SESSIONS,
        bytes_per_session: 17_000,
        undecided_branches: 45,
        seed: 20_261_231,
    })
}

/// The commit `onevcs status` is asked about, landed by a session of the first repository.
fn landed(host: &Host) -> String {
    let base = host.checkout("github.com/synthetic/r0");
    host.git(&base, &["rev-parse", "main~3"])
}

/// History no read here asks about, held out of a state root until it is put back.
struct Aside {
    /// Where each file belongs, and where it is held.
    held: Vec<(PathBuf, PathBuf)>,
}

impl Aside {
    /// Hold aside all but [`FEWER`] of the host's sessions, and as large a share of the
    /// streams that name no branch. A session a read asks about always stays; of the rest,
    /// every so many by size does, so what stays is spread as the whole is.
    fn of(host: &Host) -> Self {
        let commit = landed(host);
        let asked: BTreeSet<&str> = host
            .history
            .undecided
            .iter()
            .map(|branch| branch.session.as_str())
            .collect();
        let (mut unrelated, mut unnamed, mut staying) = (Vec::new(), Vec::new(), 0);
        for stream in streams(host.home()) {
            let token = token(&stream);
            let text = std::fs::read_to_string(&stream).expect("a stream");
            if token.starts_with("probes-") {
                unnamed.push((text.len(), stream));
            } else if asked.contains(&*token) || text.contains(&commit) {
                staying += usize::from(token.starts_with("s-"));
            } else if token.starts_with("s-") {
                unrelated.push((text.len(), stream));
            }
        }
        assert_eq!(
            staying,
            asked.len() + 1,
            "one session landed the commit asked about"
        );
        let named = all_but(unrelated, FEWER - staying);
        assert_eq!(
            named.len(),
            SESSIONS - FEWER,
            "the unrelated sessions held aside"
        );
        let share = unnamed.len() * FEWER / SESSIONS;
        let place = host.root.join("aside");
        let mut held = Vec::new();
        for stream in named.into_iter().chain(all_but(unnamed, share)) {
            let record = host
                .home()
                .join(format!("sessions/{}.json", token(&stream)));
            for file in [stream, record] {
                // Most sessions of a history left no record.
                if file.exists() {
                    let under = file
                        .strip_prefix(host.home())
                        .expect("a file of the state root");
                    held.push((file.clone(), place.join(under)));
                }
            }
        }
        for name in ["streams", "sessions"] {
            std::fs::create_dir_all(place.join(name)).expect("a directory");
        }
        for (home, aside) in &held {
            std::fs::rename(home, aside).expect("a file held aside");
        }
        Aside { held }
    }

    /// Put it all back, and answer the streams among it.
    fn put_back(self) -> Vec<PathBuf> {
        for (home, aside) in &self.held {
            std::fs::rename(aside, home).expect("a file put back");
        }
        let homes = self.held.into_iter().map(|(home, _)| home);
        homes
            .filter(|home| home.extension().is_some_and(|kind| kind == "ndjson"))
            .collect()
    }
}

/// All of `sized` but `stay` of them, taken evenly over their sizes.
fn all_but(mut sized: Vec<(usize, PathBuf)>, stay: usize) -> Vec<PathBuf> {
    sized.sort();
    let all = sized.len();
    let stays = |at: usize| (at + 1) * stay / all > at * stay / all;
    let apart = sized.into_iter().enumerate().filter(|(at, _)| !stays(*at));
    apart.map(|(_, (_, path))| path).collect()
}

fn token(stream: &Path) -> String {
    let name = stream.file_stem().expect("a stream's name");
    name.to_string_lossy().into_owned()
}

/// Everything the reads ask about, as it stands: each undecided branch as the history names
/// it, where it is, where it left its base and what its session recorded, and every ref of
/// every repository and its origin, the recovery fixture's among them.
#[derive(Debug, PartialEq)]
struct Queried {
    branches: Vec<(HistoryBranch, [String; 3], Vec<u8>)>,
    landed: String,
    refs: BTreeMap<PathBuf, String>,
}

impl Queried {
    fn now(host: &Host, recovery: &Recovery) -> Self {
        let branches = host.history.undecided.iter().map(|branch| {
            let checkout = host.checkout(&branch.repository);
            let graph = [
                host.git(&checkout, &["rev-parse", &branch.branch]),
                host.git(&checkout, &["merge-base", "main", &branch.branch]),
                host.git(&checkout, &["rev-parse", "main"]),
            ];
            let recorded = std::fs::read(host.stream(&branch.session)).expect("its stream");
            (branch.clone(), graph, recorded)
        });
        let mut refs = BTreeMap::new();
        for root in [&host.root.join("history"), &recovery.fixture.root] {
            for kind in ["checkouts", "origins"] {
                for entry in std::fs::read_dir(root.join(kind)).expect("the repositories") {
                    let repository = entry.expect("a repository").path();
                    let listed = host.git(&repository, &["for-each-ref"]);
                    refs.insert(repository, listed);
                }
            }
        }
        Queried {
            branches: branches.collect(),
            landed: landed(host),
            refs,
        }
    }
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
        Recovery { _dir: dir, fixture }
    }

    /// Add `streams` of a history beside the ones already here.
    fn beside(&self, streams: &[PathBuf]) {
        for stream in streams {
            let name = stream.file_name().expect("a stream's name");
            std::fs::copy(stream, self.fixture.home.join("streams").join(name))
                .expect("a copied stream");
        }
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
    let landed = landed(host);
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

/// What one process of each read opens and reads, and what each answers.
fn read(reads: &[(&'static str, Command)], host: &Host) -> (Value, Vec<String>) {
    let mut counted = serde_json::Map::new();
    let mut answers = Vec::new();
    for (name, command) in reads {
        host.github.asked();
        let traced = traced(command);
        let asked = host.github.asked().len();
        let counts = json!({
            "bytes": traced.bytes, "opens": traced.opened(), "proc_reads": traced.proc_reads,
            "git": traced.git.len(), "github_requests": asked,
        });
        counted.insert((*name).to_owned(), counts);
        answers.push(traced.said);
    }
    (counted.into(), answers)
}

/// The closed sessions the host's streams record, and the bytes of all its streams.
fn size(host: &Host) -> (usize, u64) {
    let streams = streams(host.home());
    let sessions = streams
        .iter()
        .filter(|stream| token(stream).starts_with("s-"));
    let bytes = streams
        .iter()
        .map(|path| path.metadata().expect("a size").len());
    (sessions.count(), bytes.sum())
}

#[test]
fn measures_the_reads_over_a_full_history_and_over_a_tenth_of_it() {
    let recovery = Recovery::new();
    let host = history();
    holders::leave_records(&host);
    host.github.takes(0);
    let unrelated = Aside::of(&host);
    recovery.beside(&streams(host.home()));
    // The same commands over the same places, both times.
    let mut reads = reads(&host, &recovery);
    warmed(&reads);
    let (small, answered) = read(&reads, &host);
    let (queried, fewer) = (Queried::now(&host, &recovery), size(&host));
    assert_eq!(queried.branches.len(), 45, "the workload");
    assert_eq!(fewer.0, FEWER, "the workload");

    recovery.beside(&unrelated.put_back());
    reads.push((
        "holders of eight repositories",
        host.asks(host.home(), &holders::of_eight()),
    ));
    warmed(&reads);
    let (full, again) = read(&reads, &host);
    let whole = size(&host);
    assert_eq!(whole.0, SESSIONS, "the workload");
    // Not `assert_eq`, which would print every stream asked about.
    assert!(
        queried == Queried::now(&host, &recovery),
        "only unrelated history may change between the two: a queried branch, its stream or a \
         repository's refs did"
    );
    assert_eq!(
        answered,
        again[..answered.len()],
        "unrelated history changes no answer"
    );

    host.github.takes(GITHUB_MS);
    let load_before = load1();
    let taken: serde_json::Map<String, Value> = reads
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
    let record = json!({
        "runs": taken, "small": small, "full": full, "github_ms": GITHUB_MS,
        "sessions": {"small": fewer.0, "full": whole.0},
        "stream_bytes": {"small": fewer.1, "full": whole.1},
        "load1_before": load_before, "load1_after": load1(),
    });
    let kept = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/budget-records/history-workload.json");
    std::fs::create_dir_all(kept.parent().expect("a parent")).expect("a directory");
    std::fs::write(kept, format!("{record:#}\n")).expect("the record");
}
