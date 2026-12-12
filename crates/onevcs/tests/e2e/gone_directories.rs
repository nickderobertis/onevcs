//! A session read starts no `git` in a directory that is no longer there.
//!
//! A preserved session outlives its run root: the branch is on origin, the record
//! stays, and the clone and the checkout it lent from are reclaimed. Every later read
//! of that session still asks whether its branch is held in either directory
//! (`publish::landed_and_gone`), and git cannot be asked anything in a directory
//! that is gone — a process started there dies at its `chdir` and execs nothing,
//! to answer what is already known. onepipeline's stop guard reads every preserved
//! session on every turn end, so each such read cost two empty starts per session.
//!
//! What is counted is the start itself, not the `git` it would have become: a child
//! that never reaches `exec` is invisible to a `PATH` shim (`cost::Counting`), so the
//! read runs under `strace -f` and every `chdir` into a removed directory is one
//! started process that did nothing.

// llmlint: ignore-file[e2e_not_mocked] nothing is substituted: real git, a real bare
// origin and the real binary, observed from outside by `strace`.

#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::lifecycle::{local_direct, run_root_of, Fixture};
use crate::world::{token_of, worktree_of};

/// A local identity registered from two checkouts; `other` is where sessions lend from.
struct Host {
    fixture: Fixture,
    other: PathBuf,
}

impl Host {
    fn new() -> Self {
        let fixture = Fixture::local(&local_direct());
        let other = fixture.world.clone_of(&fixture.origin, "other");
        fixture
            .world
            .onevcs()
            .args(["register", &other.to_string_lossy()])
            .assert()
            .success();
        Self { fixture, other }
    }

    /// A session lending from `other`, with one commit on `branch`.
    fn opened(&self, branch: &str) -> (String, PathBuf) {
        let assert = self
            .fixture
            .world
            .onevcs()
            .args([
                "session",
                "open",
                "project",
                "--branch",
                branch,
                "--pool",
                "0",
                "--execution-checkout",
                "other",
            ])
            .assert()
            .success();
        let stdout = assert.get_output().stdout.clone();
        let worktree = worktree_of(&stdout);
        self.fixture.world.commit_file(
            &worktree,
            "work.txt",
            "work\n",
            &format!("feat: work on {branch}"),
        );
        (token_of(&stdout), worktree)
    }

    fn preserved_and_closed(&self, token: &str, branch: &str) {
        let world = &self.fixture.world;
        world
            .onevcs()
            .args(["preserve", branch, "--repo", "project"])
            .assert()
            .success();
        world
            .onevcs()
            .args(["session", "close", token])
            .assert()
            .success();
    }

    fn record(&self, token: &str) -> Value {
        serde_json::from_str(
            &std::fs::read_to_string(
                self.fixture
                    .world
                    .home()
                    .join("sessions")
                    .join(format!("{token}.json")),
            )
            .expect("a session record"),
        )
        .expect("the record is JSON")
    }

    /// `onevcs status TOKEN --json` under `strace -f`, answering its report, every
    /// directory a process it started tried to enter, and every program it executed
    /// with its arguments.
    fn traced_status(&self, token: &str) -> (Value, Traced) {
        self.traced_status_with(token, &[])
    }

    fn traced_status_with(&self, token: &str, env: &[(&str, &str)]) -> (Value, Traced) {
        let strace = std::process::Command::new("strace").arg("-V").output();
        assert!(
            strace.is_ok_and(|output| output.status.success()),
            "strace is missing, and this journey counts the processes a read starts through \
             it\nACTION: run `just bootstrap` (it installs strace on Linux), or \
             `sudo apt-get install -y strace`, then re-run"
        );
        let base = self.fixture.world.onevcs_std();
        let log = self.fixture.world.path(format!("strace-{token}.log"));
        let mut command = std::process::Command::new("strace");
        command
            .args(["-f", "-qq", "-s", "4096", "-e", "trace=chdir,execve", "-o"])
            .arg(&log)
            .arg(base.get_program())
            .args(base.get_args())
            .args(["status", token, "--json"])
            .env_clear();
        for (key, value) in base.get_envs() {
            if let Some(value) = value {
                command.env(key, value);
            }
        }
        command.envs(env.iter().copied());
        if let Some(directory) = base.get_current_dir() {
            command.current_dir(directory);
        }
        let output = command.output().expect("strace runs");
        assert!(
            output.status.success(),
            "status {token}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let trace = std::fs::read_to_string(&log).expect("the trace");
        assert!(
            trace.lines().any(|line| line.contains("execve(")),
            "the trace saw the binary start, so it traces what it claims to: {trace}"
        );
        let entered = trace
            .lines()
            .filter_map(|line| {
                let (_, rest) = line.split_once("chdir(\"")?;
                Some(rest.split('"').next()?.to_owned())
            })
            .collect();
        let executed = trace
            .lines()
            .filter(|line| line.contains("execve(") && !line.contains("ENOENT"))
            .map(str::to_owned)
            .collect();
        let report = serde_json::from_slice(&output.stdout).expect("`status --json` is a report");
        (report, Traced { entered, executed })
    }
}

/// What a traced read started.
struct Traced {
    /// Every directory a started process tried to enter, entered or not.
    entered: Vec<String>,
    /// Every program a started process executed, as `strace` printed the call.
    executed: Vec<String>,
}

impl Traced {
    /// Whether a `git show-ref` that ran was about `repo`, named by `--git-dir`.
    fn asked_show_ref_of(&self, repo: &Path) -> bool {
        let repo = repo.to_string_lossy();
        self.executed
            .iter()
            .any(|call| call.contains("\"show-ref\"") && call.contains(&*repo))
    }
}

fn path_of(record: &Value, field: &str) -> PathBuf {
    PathBuf::from(record[field].as_str().unwrap_or_else(|| panic!("{field}")))
}

fn entered_into<'a>(entered: &'a [String], directory: &Path) -> Vec<&'a String> {
    entered
        .iter()
        .filter(|path| Path::new(path).starts_with(directory))
        .collect()
}

#[test]
fn a_session_whose_directories_were_reclaimed_is_read_without_starting_git_in_them() {
    let host = Host::new();
    let branch = "feature/preserved";
    let (token, _) = host.opened(branch);
    host.preserved_and_closed(&token, branch);
    let record = host.record(&token);
    let clone = path_of(&record, "clone");
    let execution = path_of(&record, "execution_checkout");
    assert_eq!(
        std::fs::canonicalize(&execution).expect("the lender"),
        std::fs::canonicalize(&host.other).expect("other"),
        "the session lent from `other`"
    );

    // Reclaimed: the run root (and the clone in it) and the checkout it lent from.
    std::fs::remove_dir_all(run_root_of(&host.fixture.world, &token)).expect("run root removed");
    std::fs::remove_dir_all(&execution).expect("lender removed");
    assert!(!clone.exists() && !execution.exists());

    let (report, traced) = host.traced_status(&token);
    let entered = &traced.entered;
    let started_in_gone: Vec<&String> = [&clone, &execution]
        .into_iter()
        .flat_map(|directory| entered_into(entered, directory))
        .collect();
    assert_eq!(
        started_in_gone,
        Vec::<&String>::new(),
        "no process is started in a directory that is gone: {entered:?}"
    );
    assert_eq!(
        report["branch"]["holders"],
        Value::Array(Vec::new()),
        "the branch is still answered as held nowhere: {report}"
    );
}

#[test]
fn a_session_whose_directories_stand_is_still_asked_whether_each_holds_its_branch() {
    let host = Host::new();
    let branch = "feature/standing";
    let (token, _) = host.opened(branch);
    host.preserved_and_closed(&token, branch);
    let record = host.record(&token);
    let clone = path_of(&record, "clone");
    let execution = path_of(&record, "execution_checkout");
    assert!(clone.is_dir() && execution.is_dir());

    // An empty namespace refuses the in-process ref reads, so each question is put to
    // git itself, in the directory it is about — the path a missing directory skips.
    let (report, traced) = host.traced_status_with(&token, &[("GIT_NAMESPACE", "")]);
    assert!(
        traced.asked_show_ref_of(&clone),
        "git is still asked whether a clone that stands holds the branch: {:?}",
        traced.executed
    );
    let holders = report["branch"]["holders"].as_array().expect("holders");
    assert!(!holders.is_empty(), "the branch is held: {report}");

    // Gone from every copy here, the same reads answer that nothing holds it.
    let world = &host.fixture.world;
    for repo in [&clone, &execution] {
        if !world
            .git(repo, &["branch", "--list", branch])
            .trim()
            .is_empty()
        {
            world.git(repo, &["branch", "-D", branch]);
        }
    }
    let (report, traced) = host.traced_status_with(&token, &[("GIT_NAMESPACE", "")]);
    assert!(
        traced.asked_show_ref_of(&clone),
        "git is still asked whether a clone that stands holds the branch: {:?}",
        traced.executed
    );
    assert_eq!(
        report["branch"]["holders"],
        Value::Array(Vec::new()),
        "the branch is held nowhere: {report}"
    );
}
