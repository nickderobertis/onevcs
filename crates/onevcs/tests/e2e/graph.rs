//! The project graph's decisions: which tiers a change reaches, which gate tier a
//! build owes its commit, and when a tier's cached result stands.
//!
//! The offline suite runs as Nx projects — `onevcs`, `onevcs-e2e`,
//! `onevcs-scripts-e2e`, `onevcs-graph`, `onevcs-contract`, `onevcs-compat` — each with inputs
//! naming what its tests read, so a change pays for the tiers it can reach and a
//! cached tier is replayed only while nothing it reads has moved. Those are claims
//! about `nx.json`, the `project.json` files, `scripts/nx-affected.sh`,
//! `scripts/ci-tier.sh` and the recipes CI calls, and a reading of the
//! configuration cannot make them: these journeys drive the real scripts, the real
//! recipes and the real Nx over a throwaway copy of this repository with commits of
//! their own, and read the set of tasks Nx selected.
//!
//! Selection is read from Nx's own task graph (`--graph=<file>`), which Nx writes
//! instead of running the tasks; the caching journey runs its tasks for real, with
//! the bodies of the two recipes it runs replaced by counters, because counting
//! runs is the only way to tell a replayed task from a re-run one.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::support::workspace_root;

/// Every project that carries the gate's `check` target: what the release PR's
/// sweep runs. The live `onevcs-live` tier and the `onevcs-release-pr` and
/// `onevcs-lint-llm-diff` journeys carry none; `workspace` holds the judged lint and the repo-level targets, which
/// run in jobs of their own.
const GATE_PROJECTS: [&str; 25] = [
    "github-workflows",
    "onevcs",
    "onevcs-check-watch",
    "onevcs-compat",
    "onevcs-contract",
    "onevcs-coverage-script",
    "onevcs-e2e",
    "onevcs-export-bounds",
    "onevcs-export-cancellation",
    "onevcs-export-workload",
    "onevcs-graph",
    "onevcs-history-workload",
    "onevcs-recovery",
    "onevcs-recovery-cost",
    "onevcs-pool-workload",
    "onevcs-replace-branch",
    "onevcs-scripts-e2e",
    "onevcs-sessionless-e2e",
    "onevcs-usage-action",
    "onevcs-usage-ci-fetch",
    "onevcs-usage-compaction",
    "onevcs-usage-operations",
    "onevcs-usage-recording",
    "onevcs-usage-report",
    "onevcs-usage-workload",
];

/// Copy exactly what Nx would hash — everything git would commit from here — and
/// point the copy at this checkout's own Nx install.
///
/// `node_modules` is ignored state Nx itself needs and far too large to copy, so it
/// is a symlink out to this workspace's install; every gate run provisions it
/// through `scripts/nx.sh`, and a journey that arrived without one says so rather
/// than spending a network install per copy.
fn copy_checkout(destination: &Path) {
    let source = workspace_root();
    let listing = Command::new("git")
        .args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .current_dir(&source)
        .output()
        .expect("git must be on PATH to list this checkout");
    assert!(listing.status.success(), "git ls-files must succeed");
    let listing = String::from_utf8(listing.stdout)
        .expect("every path in this checkout must be UTF-8 for a journey to copy it exactly");
    for relative in listing.split('\0').filter(|entry| !entry.is_empty()) {
        let from = source.join(relative);
        // Skipped: a tracked file deleted in this worktree (which the next commit
        // would not carry either) and anything that is not a regular file.
        if !from.is_file() {
            continue;
        }
        let to = destination.join(relative);
        std::fs::create_dir_all(to.parent().expect("a file has a parent"))
            .expect("the copy is writable");
        std::fs::copy(&from, &to).expect("a tracked file is readable");
    }

    let modules = source.join("node_modules");
    assert!(
        modules.is_dir(),
        "this workspace's Nx install must exist before these journeys copy a checkout \
         that shares it — run 'just bootstrap'"
    );
    std::os::unix::fs::symlink(&modules, destination.join("node_modules"))
        .expect("the copy can share this workspace's Nx install");
}

/// A throwaway copy of this checkout, committed once as `main` and with
/// `origin/main` pointing there, so a branch made on top of it has a merge base
/// the way a pull request's checkout does.
struct Checkout {
    /// Kept for its drop: everything below lives inside it.
    _scratch: tempfile::TempDir,
    root: PathBuf,
    /// Outside the copy, so nothing a journey writes there is an input of anything.
    outside: PathBuf,
}

impl Checkout {
    fn new() -> Self {
        let scratch = tempfile::tempdir().expect("a scratch directory for a throwaway checkout");
        let root = scratch.path().join("checkout");
        let outside = scratch.path().join("outside");
        std::fs::create_dir_all(&outside).expect("a directory beside the copy");
        copy_checkout(&root);
        let checkout = Self {
            _scratch: scratch,
            root,
            outside,
        };
        checkout.git(&["init", "-q", "-b", "main"]);
        checkout.commit("the checkout under test");
        checkout.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        checkout
    }

    /// Start a branch from `main` and commit one line appended to each of `paths`.
    fn branch_changing(&self, branch: &str, paths: &[&str]) {
        self.git(&["checkout", "-q", "-B", branch, "main"]);
        for path in paths {
            self.append(path);
        }
        self.commit(&format!("change {paths:?}"));
    }

    /// Append one line to a file, in the comment syntax its kind reads as inert. A
    /// JSON file Nx reads takes a comment inside its root object, since none may
    /// follow it. A path that has left the checkout is made: Nx selects by the path alone,
    /// and these journeys are not rerun for a source file that moves.
    fn append(&self, relative: &str) {
        use std::io::Write;

        if relative.ends_with(".json") {
            let path = self.root.join(relative);
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("{relative} is in the copy: {e}"));
            std::fs::write(&path, text.replacen("{\n", "{\n  // a change\n", 1))
                .expect("the copy is writable");
            return;
        }
        let line = if relative.ends_with(".rs") || relative.ends_with(".js") {
            "// a change\n"
        } else if relative.ends_with(".md") {
            "\nA change.\n"
        } else {
            "# a change\n"
        };
        let path = self.root.join(relative);
        std::fs::create_dir_all(path.parent().expect("a file has a parent"))
            .expect("the copy is writable");
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(&path)
            .unwrap_or_else(|e| panic!("{relative} takes a line: {e}"));
        file.write_all(line.as_bytes())
            .expect("the copy is writable");
    }

    fn commit(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", message]);
    }

    fn git(&self, arguments: &[&str]) -> String {
        let output = Command::new("git")
            .args(["-c", "user.name=e2e", "-c", "user.email=e2e@invalid"])
            .args(arguments)
            .current_dir(&self.root)
            .output()
            .expect("git must be on PATH");
        assert!(
            output.status.success(),
            "git {arguments:?} failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    /// A command run in the copy with none of the CI build's own variables: this
    /// suite is itself run by CI, and an inherited `GITHUB_HEAD_REF` would move the
    /// scripts off the path a journey means to exercise.
    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command.current_dir(&self.root);
        for variable in [
            "CI",
            "ONEVCS_NX_BASE_REF",
            "ONEVCS_NX_BASE_SHA",
            "GITHUB_BASE_REF",
            "GITHUB_HEAD_REF",
            "GITHUB_EVENT_NAME",
            "NX_SKIP_NX_CACHE",
            "NX_DISABLE_NX_CACHE",
            "ONEVCS_NX_SHOW_OUTPUT",
        ] {
            command.env_remove(variable);
        }
        // No daemon, as `scripts/nx.sh` runs Nx: a journey that calls `npx nx`
        // directly would otherwise leave one resident per throwaway copy, and a daemon
        // that cannot get a file watcher (a host out of inotify instances) fails the
        // project graph outright.
        command.env("NX_DAEMON", "false");
        command
    }

    /// Run a recipe the way CI's jobs do.
    fn just(&self, arguments: &[&str], environment: &[(&str, &str)]) -> Reported {
        let mut command = self.command("just");
        command.args(arguments).envs(environment.iter().copied());
        Reported::from(
            command
                .output()
                .expect("just must be on PATH to run this repository's recipes"),
        )
    }

    /// The tasks a recipe or script handed to Nx, read from the task graph Nx
    /// writes in place of running them.
    fn selected(&self, program: &[&str], environment: &[(&str, &str)]) -> BTreeSet<String> {
        let graph = self.outside.join("graph.json");
        let _ = std::fs::remove_file(&graph);
        let mut command = self.command(program[0]);
        command
            .args(&program[1..])
            .arg(format!("--graph={}", graph.display()))
            .envs(environment.iter().copied());
        let reported = Reported::from(command.output().expect("the selecting command runs"));
        reported.succeeded();
        let text = std::fs::read_to_string(&graph)
            .unwrap_or_else(|e| panic!("Nx wrote no task graph ({e}):\n{}", reported.stderr));
        let parsed: serde_json::Value =
            serde_json::from_str(&text).expect("Nx's task graph is JSON");
        parsed["tasks"]["tasks"]
            .as_object()
            .expect("the task graph lists its tasks")
            .keys()
            .cloned()
            .collect()
    }
}

/// The projects a set of `project:target` task ids runs `target` for.
fn projects_running(tasks: &BTreeSet<String>, target: &str) -> BTreeSet<String> {
    tasks
        .iter()
        .filter_map(|task| task.strip_suffix(&format!(":{target}")))
        .map(str::to_owned)
        .collect()
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// What a run said.
struct Reported {
    status: std::process::ExitStatus,
    stdout: String,
    stderr: String,
}

impl From<Output> for Reported {
    fn from(output: Output) -> Self {
        Self {
            status: output.status,
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }
}

impl Reported {
    #[track_caller]
    fn succeeded(&self) -> &Self {
        assert!(
            self.status.success(),
            "expected success, got {}:\n--- stdout ---\n{}\n--- stderr ---\n{}",
            self.status,
            self.stdout,
            self.stderr
        );
        self
    }

    #[track_caller]
    fn answered(&self, answer: &str) -> &Self {
        assert_eq!(
            self.stdout.trim(),
            answer,
            "stdout is read by CI as the answer; stderr was:\n{}",
            self.stderr
        );
        self
    }
}

/// A pull request's build against `main`, as GitHub describes one to a job.
fn pull_request(head: &str) -> [(&'static str, &str); 4] {
    [
        ("CI", "true"),
        ("GITHUB_EVENT_NAME", "pull_request"),
        ("GITHUB_BASE_REF", "main"),
        ("GITHUB_HEAD_REF", head),
    ]
}

#[test]
fn a_change_confined_to_scripts_npm_or_workflows_reaches_the_tiers_that_read_them_alone() {
    let checkout = Checkout::new();
    // The recovery tier measures its journeys under coverage, so it reads the
    // coverage script too; nothing else outside the crate reaches it.
    for (path, tiers) in [
        (
            "scripts/coverage.sh",
            &[
                "onevcs-check-watch",
                "onevcs-contract",
                "onevcs-coverage-script",
                "onevcs-export-bounds",
                "onevcs-export-cancellation",
                "onevcs-graph",
                "onevcs-recovery",
                "onevcs-recovery-cost",
                "onevcs-replace-branch",
                "onevcs-scripts-e2e",
                "onevcs-sessionless-e2e",
                "onevcs-usage-ci-fetch",
                "onevcs-usage-compaction",
                "onevcs-usage-operations",
                "onevcs-usage-recording",
                "onevcs-usage-report",
            ][..],
        ),
        (
            "npm/onevcs/bin/onevcs.js",
            &["github-workflows", "onevcs-contract", "onevcs-scripts-e2e"][..],
        ),
        (
            ".github/workflows/ci.yml",
            &[
                "github-workflows",
                "onevcs-contract",
                "onevcs-graph",
                "onevcs-scripts-e2e",
            ][..],
        ),
        (
            "scripts/nx-affected.sh",
            &["onevcs-contract", "onevcs-graph", "onevcs-scripts-e2e"][..],
        ),
    ] {
        checkout.branch_changing("change", &[path]);
        let tasks = checkout.selected(
            &["bash", "scripts/nx-affected.sh", "-t", "test"],
            &[("ONEVCS_NX_BASE_REF", "main")],
        );
        assert_eq!(
            projects_running(&tasks, "test"),
            set(tiers),
            "a change to {path} selected {tasks:?}"
        );
    }
}

#[test]
fn host_scale_cost_follows_its_own_inputs_without_unrelated_export_work() {
    let checkout = Checkout::new();
    for (path, expected) in [
        ("crates/onevcs/tests/e2e/cost.rs", true),
        ("crates/onevcs/src/recovery_cache.rs", true),
        ("crates/onevcs/src/git.rs", true),
        ("crates/onevcs/tests/e2e/cli.rs", false),
        ("crates/onevcs/src/export/extract.rs", false),
        ("crates/onevcs-testing/src/export_fixtures.rs", false),
        (
            "crates/onevcs/tests/recovery-workload/export/main.rs",
            false,
        ),
    ] {
        checkout.branch_changing("change", &[path]);
        let tasks = checkout.selected(
            &["bash", "scripts/nx-affected.sh", "-t", "test"],
            &[("ONEVCS_NX_BASE_REF", "main")],
        );
        assert_eq!(
            projects_running(&tasks, "test").contains("onevcs-recovery-cost"),
            expected,
            "a change to {path} selected {tasks:?}"
        );
    }
}

#[test]
fn export_bounds_only_follow_the_files_their_journeys_read() {
    let checkout = Checkout::new();
    for (path, expected) in [
        ("crates/onevcs/tests/e2e/export.rs", true),
        ("crates/onevcs/tests/e2e/boundary.rs", true),
        ("crates/onevcs/tests/e2e/cli.rs", false),
        ("crates/onevcs-testing/src/recovery.rs", false),
        ("crates/onevcs-testing/src/boundary.rs", false),
        ("crates/onevcs/src/retire.rs", false),
        ("crates/onevcs/src/publish.rs", true),
    ] {
        checkout.branch_changing("change", &[path]);
        let tasks = checkout.selected(
            &["bash", "scripts/nx-affected.sh", "-t", "test"],
            &[("ONEVCS_NX_BASE_REF", "main")],
        );
        assert_eq!(
            projects_running(&tasks, "test").contains("onevcs-export-bounds"),
            expected,
            "a change to {path} selected {tasks:?}"
        );
    }
}

#[test]
fn the_recording_journeys_follow_what_they_drive_and_not_other_commands_or_suites() {
    let checkout = Checkout::new();
    // Beside each path, whether the shim's journeys follow it, and whether those of this
    // crate's own operations do.
    for (path, recording, operations) in [
        ("crates/onevcs/src/usage/shim.rs", true, true),
        ("crates/onevcs/src/gh.rs", true, true),
        ("crates/onevcs/src/publish.rs", true, true),
        ("crates/onevcs-usage/src/store.rs", true, true),
        (
            "crates/onevcs/tests/fixtures/gh-debug/rest-query.txt",
            true,
            true,
        ),
        ("crates/onevcs/tests/e2e/usage/desk.rs", true, true),
        // The local report alone is read behind the shim, and no job's records are fetched.
        ("crates/onevcs-usage-report/src/window.rs", true, false),
        ("crates/onevcs-usage-report/src/ci.rs", false, false),
        ("crates/onevcs/tests/e2e/usage/unix.rs", true, false),
        (
            "crates/onevcs/tests/fixtures/gh-debug/pr-checks.txt",
            true,
            false,
        ),
        // A session and its publication are the operations' alone.
        ("crates/onevcs/src/workspace.rs", false, true),
        ("crates/onevcs/src/retire.rs", false, true),
        ("crates/onevcs/tests/e2e/world.rs", false, true),
        ("crates/onevcs/tests/e2e/request_labels.rs", false, true),
        ("crates/onevcs/tests/e2e/usage/operations.rs", false, true),
        (
            "crates/onevcs/tests/fixtures/gh-debug/README.md",
            false,
            false,
        ),
        ("crates/onevcs/tests/e2e/usage_store.rs", false, false),
        ("crates/onevcs/tests/e2e/cli.rs", false, false),
        (
            "crates/onevcs/tests/usage-workload/budgets.yaml",
            false,
            false,
        ),
        ("crates/onevcs/src/import.rs", false, false),
        ("crates/onevcs-testing/src/recovery.rs", false, false),
    ] {
        checkout.branch_changing("change", &[path]);
        let tasks = checkout.selected(
            &["bash", "scripts/nx-affected.sh", "-t", "test"],
            &[("ONEVCS_NX_BASE_REF", "main")],
        );
        let running = projects_running(&tasks, "test");
        assert_eq!(
            (
                running.contains("onevcs-usage-recording"),
                running.contains("onevcs-usage-operations"),
            ),
            (recording, operations),
            "a change to {path} selected {tasks:?}"
        );
    }
}

#[test]
fn the_replacement_journeys_follow_what_a_replacement_reads_and_no_other_command() {
    let checkout = Checkout::new();
    for (path, expected) in [
        ("crates/onevcs/src/replace_branch.rs", true),
        ("crates/onevcs/src/git.rs", true),
        ("crates/onevcs/src/boundary/screen.rs", true),
        ("crates/onevcs/src/publish.rs", true),
        ("crates/onevcs/tests/e2e/replace_branch.rs", true),
        ("crates/onevcs/tests/fixtures/gh", true),
        ("crates/onevcs/src/retire.rs", false),
        ("crates/onevcs/src/history.rs", false),
        ("crates/onevcs/tests/e2e/cli.rs", false),
        ("crates/onevcs-usage-report/src/window.rs", false),
        ("crates/onevcs-testing/src/recovery.rs", false),
        ("docs/contract.md", false),
    ] {
        checkout.branch_changing("change", &[path]);
        let tasks = checkout.selected(
            &["bash", "scripts/nx-affected.sh", "-t", "test"],
            &[("ONEVCS_NX_BASE_REF", "main")],
        );
        assert_eq!(
            projects_running(&tasks, "test").contains("onevcs-replace-branch"),
            expected,
            "a change to {path} selected {tasks:?}"
        );
    }
}

#[test]
fn the_usage_report_s_project_follows_the_report_and_not_the_cli_s_other_commands() {
    let checkout = Checkout::new();
    for (path, expected) in [
        ("crates/onevcs-usage-report/src/window.rs", true),
        ("crates/onevcs-usage/src/store.rs", true),
        ("crates/onevcs/src/usage.rs", true),
        ("crates/onevcs/tests/e2e/usage_store.rs", true),
        (
            "crates/onevcs/tests/fixtures/usage-windows/artifact.json",
            true,
        ),
        // What `gh` prints of a request is read by the CI fetch's journeys alone.
        (
            "crates/onevcs/tests/fixtures/gh-debug/rest-query.txt",
            false,
        ),
        ("crates/onevcs/tests/e2e/usage/desk.rs", false),
        ("docs/contract.md", true),
        ("docs/inferred-surface.md", false),
        // Nor is the registry read where no CI job's records are asked for.
        ("crates/onevcs/src/registry.rs", false),
        ("crates/onevcs/src/workspace.rs", false),
        ("crates/onevcs/tests/e2e/cli.rs", false),
        ("crates/onevcs/src/retire.rs", false),
        ("crates/onevcs-testing/src/recovery.rs", false),
    ] {
        checkout.branch_changing("change", &[path]);
        let tasks = checkout.selected(
            &["bash", "scripts/nx-affected.sh", "-t", "test"],
            &[("ONEVCS_NX_BASE_REF", "main")],
        );
        assert_eq!(
            projects_running(&tasks, "test").contains("onevcs-usage-report"),
            expected,
            "a change to {path} selected {tasks:?}"
        );
    }
}

#[test]
fn the_usage_action_follows_what_its_job_runs_and_the_cross_jobs_follow_the_action() {
    let checkout = Checkout::new();
    for (path, expected) in [
        ("actions/github-usage/src/post.mjs", true),
        ("crates/onevcs-usage/src/store.rs", true),
        ("crates/onevcs/src/usage/shim.rs", true),
        ("crates/onevcs/src/gh.rs", true),
        ("crates/onevcs/release/npm-build.mjs", true),
        ("crates/onevcs-usage-report/src/render.rs", true),
        // Its copy of what the contract, below, says of a job's names.
        ("crates/onevcs/tests/fixtures/usage-ci-job.json", true),
        // A job's summary asks for no other job's records.
        ("crates/onevcs-usage-report/src/ci.rs", false),
        ("crates/onevcs/src/publish.rs", false),
        ("crates/onevcs/tests/e2e/usage_store.rs", false),
        ("crates/onevcs/tests/usage-workload/budgets.yaml", false),
        ("docs/contract.md", false),
    ] {
        assert!(checkout.root.join(path).is_file(), "{path} is there");
        checkout.branch_changing("change", &[path]);
        let tasks = checkout.selected(
            &["bash", "scripts/nx-affected.sh", "-t", "check"],
            &[("ONEVCS_NX_BASE_REF", "main")],
        );
        for target in ["onevcs-usage-action:test", "onevcs-usage-action:budgets"] {
            assert_eq!(
                tasks.contains(target),
                expected,
                "a change to {path} selected {tasks:?}"
            );
        }
    }
    // The action's test is required on Windows and macOS too, where CI runs what this allows.
    checkout.branch_changing("change", &["actions/github-usage/action.yml"]);
    checkout
        .just(&["affected-rust"], &[("ONEVCS_NX_BASE_REF", "main")])
        .succeeded()
        .answered("true");
    let quick = checkout.selected(
        &["bash", "scripts/nx.sh", "run-many", "-t", "test-quick"],
        &[],
    );
    assert!(
        quick.contains("onevcs-usage-action:test-quick"),
        "{quick:?}"
    );
}

#[test]
fn the_usage_action_s_journeys_run_again_for_what_they_read_and_not_for_its_budget_or_its_prose() {
    let checkout = Checkout::new();
    // llmlint: ignore-block[e2e_not_mocked,tests_mirror_real_usage] what is under test is the
    // cache key Nx makes of the target's declared inputs, and the journeys themselves would
    // take a release build and a registry to say nothing more of it. The declarations,
    // `nx.json`, `scripts/nx.sh`, Nx and its cache are the real ones; only the recipe bodies
    // are counters.
    let journeys = checkout.outside.join("action-runs");
    count_runs_of(&checkout, "_usage-action-test", &journeys);
    count_runs_of(
        &checkout,
        "_usage-action-bootstrap",
        &checkout.outside.join("bootstrap-runs"),
    );
    // llmlint: ignore-end[e2e_not_mocked,tests_mirror_real_usage]
    let ran = || {
        Reported::from(
            checkout
                .command("bash")
                .args(["scripts/nx.sh", "run", "onevcs-usage-action:test"])
                .output()
                .expect("the tier runs"),
        )
        .succeeded();
        runs(&journeys)
    };
    assert_eq!(ran(), 1, "a cold cache runs them");
    assert_eq!(ran(), 1, "an unchanged tree replays them");
    for (path, reads) in [
        ("action.yml", true),
        ("build.mjs", true),
        ("dist/artifact.cjs", true),
        ("package-lock.json", true),
        ("src/post.mjs", true),
        ("test/services.mjs", true),
        ("budgets.yaml", false),
        ("requests-budget.mjs", false),
        ("AGENTS.md", false),
    ] {
        let path = format!("actions/github-usage/{path}");
        assert!(checkout.root.join(&path).is_file(), "{path} is there");
        let before = runs(&journeys);
        checkout.append(&path);
        assert_eq!(
            ran(),
            before + usize::from(reads),
            "after a change to {path}"
        );
    }
}

#[test]
fn the_history_workload_follows_what_its_reads_run_and_no_other_command() {
    let checkout = Checkout::new();
    for (path, expected) in [
        ("crates/onevcs/src/status/addresses.rs", true),
        ("crates/onevcs/src/vcs.rs", true),
        ("crates/onevcs-testing/src/history.rs", true),
        ("scripts/ensure-released-onevcs.sh", true),
        ("crates/onevcs/src/export.rs", false),
        ("crates/onevcs/src/replace_branch.rs", false),
        ("crates/onevcs-testing/src/remote.rs", false),
        ("crates/onevcs/tests/history-workload/budgets.yaml", false),
    ] {
        assert!(checkout.root.join(path).is_file(), "{path} is there");
        checkout.branch_changing("change", &[path]);
        let tasks = checkout.selected(
            &["bash", "scripts/nx-affected.sh", "-t", "test"],
            &[("ONEVCS_NX_BASE_REF", "main")],
        );
        assert_eq!(
            projects_running(&tasks, "test").contains("onevcs-history-workload"),
            expected,
            "a change to {path} selected {tasks:?}"
        );
    }
}

#[test]
fn the_compaction_journeys_follow_the_store_and_what_writes_it_and_no_other_command() {
    let checkout = Checkout::new();
    for (path, expected) in [
        ("crates/onevcs/src/usage/compact.rs", true),
        ("crates/onevcs/src/lock.rs", true),
        ("crates/onevcs-usage/src/store.rs", true),
        ("crates/onevcs-usage-report/src/select.rs", true),
        ("crates/onevcs/tests/e2e/usage_store/held.rs", true),
        ("crates/onevcs-usage-report/src/render.rs", false),
        ("crates/onevcs/src/workspace.rs", false),
        ("crates/onevcs/tests/e2e/cli.rs", false),
        ("crates/onevcs/tests/usage-workload/budgets.yaml", false),
    ] {
        assert!(checkout.root.join(path).is_file(), "{path} is there");
        checkout.branch_changing("change", &[path]);
        let tasks = checkout.selected(
            &["bash", "scripts/nx-affected.sh", "-t", "test"],
            &[("ONEVCS_NX_BASE_REF", "main")],
        );
        assert_eq!(
            projects_running(&tasks, "test").contains("onevcs-usage-compaction"),
            expected,
            "a change to {path} selected {tasks:?}"
        );
    }
}

#[test]
fn the_ci_fetch_journeys_follow_the_two_captures_they_replay_and_no_other() {
    const CAPTURES: &str = "crates/onevcs/tests/fixtures/gh-debug";
    let checkout = Checkout::new();
    let replayed = ["rest-query.txt", "download.txt"].map(|name| format!("{CAPTURES}/{name}"));
    let others: Vec<String> = std::fs::read_dir(checkout.root.join(CAPTURES))
        .expect("the captures")
        .map(|entry| entry.expect("a capture").file_name())
        .map(|name| format!("{CAPTURES}/{}", name.to_str().expect("a name")))
        .filter(|path| !replayed.contains(path))
        .collect();
    assert!(others.len() > 1, "{others:?}");
    // What lays a capture out for them to replay.
    let harness = ["crates/onevcs/tests/e2e/usage/desk.rs".to_owned()];
    for (paths, expected) in [
        (&replayed[..1], true),
        (&replayed[1..], true),
        (&harness[..], true),
        (&others[..], false),
    ] {
        let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
        checkout.branch_changing("change", &paths);
        let tasks = checkout.selected(
            &["bash", "scripts/nx-affected.sh", "-t", "test"],
            &[("ONEVCS_NX_BASE_REF", "main")],
        );
        assert_eq!(
            projects_running(&tasks, "test").contains("onevcs-usage-ci-fetch"),
            expected,
            "a change to {paths:?} selected {tasks:?}"
        );
    }
}

/// The hash Nx's last run in `checkout` gave each of its tasks.
fn hashes(checkout: &Checkout) -> std::collections::BTreeMap<String, String> {
    let run = checkout.root.join(".nx/cache/run.json");
    let run = std::fs::read_to_string(&run)
        .unwrap_or_else(|e| panic!("Nx keeps what it ran in {}: {e}", run.display()));
    let run: serde_json::Value = serde_json::from_str(&run).expect("Nx's run is JSON");
    run["tasks"]
        .as_array()
        .expect("a run lists its tasks")
        .iter()
        .map(|task| {
            let text = |key: &str| task[key].as_str().expect("text").to_owned();
            (text("taskId"), text("hash"))
        })
        .collect()
}

#[test]
fn the_usage_budgets_telemetry_is_made_again_for_recording_s_sources_and_not_for_a_threshold_or_another_command(
) {
    const WORKLOAD: &str = "onevcs-usage-workload:test";
    const CI_FETCH: &str = "onevcs-usage-ci-fetch:test";
    let checkout = Checkout::new();
    // llmlint: ignore-block[e2e_not_mocked,tests_mirror_real_usage] what is under test is the
    // hash Nx gives each target's declared inputs, and the journeys those targets run would
    // take a release build apiece to say nothing more of it. The declarations, `nx.json`,
    // `scripts/nx.sh`, Nx and its cache are the real ones; only the recipe bodies are counters.
    let workload = checkout.outside.join("workload-runs");
    let ci_fetch = checkout.outside.join("ci-fetch-runs");
    count_runs_of(&checkout, "_usage-workload-test", &workload);
    count_runs_of(&checkout, "_usage-ci-fetch-test", &ci_fetch);
    // llmlint: ignore-end[e2e_not_mocked,tests_mirror_real_usage]
    let ran = || {
        Reported::from(
            checkout
                .command("bash")
                .args(["scripts/nx.sh", "run-many", "-t", "test", "-p"])
                .args(["onevcs-usage-workload", "onevcs-usage-ci-fetch"])
                .output()
                .expect("the tiers run"),
        )
        .succeeded();
        let hashes = hashes(&checkout);
        let counted = (runs(&workload), runs(&ci_fetch));
        (
            (hashes[WORKLOAD].clone(), hashes[CI_FETCH].clone()),
            counted,
        )
    };
    let (mut before, counted) = ran();
    assert_eq!(counted, (1, 1), "a cold cache runs both");
    assert_eq!(
        ran(),
        (before.clone(), (1, 1)),
        "an unchanged tree replays both"
    );

    // The shim is what the workload times, and no part of a report's fetch, whose journeys
    // record a job's calls through `onevcs gh` itself.
    for (path, fetches) in [
        ("crates/onevcs/src/gh.rs", true),
        ("crates/onevcs/src/usage/recording.rs", true),
        ("crates/onevcs/src/usage/shim.rs", false),
        ("crates/onevcs/src/usage/processes.rs", true),
        ("crates/onevcs-usage/src/store.rs", true),
    ] {
        assert!(
            checkout.root.join(path).is_file(),
            "{path} is there to change"
        );
        checkout.append(path);
        let earlier = (runs(&workload), runs(&ci_fetch));
        let (after, counted) = ran();
        assert_ne!(after.0, before.0, "{path} moves {WORKLOAD}'s hash");
        assert_eq!(after.1 != before.1, fetches, "{path} and {CI_FETCH}'s hash");
        let expected = (earlier.0 + 1, earlier.1 + usize::from(fetches));
        assert_eq!(counted, expected, "what moved runs again for {path}");
        before = after;
    }
    // What judges the figures is read by `budgets` alone, so a threshold times nothing again.
    for path in [
        "crates/onevcs/src/release.rs",
        "crates/onevcs/tests/e2e/cli.rs",
        "crates/onevcs/tests/usage-workload/budgets.yaml",
        "crates/onevcs/tests/usage-workload/usage-budget.mjs",
    ] {
        checkout.append(path);
        assert_eq!(ran(), (before.clone(), (6, 5)), "{path} is neither's input");
    }
}

#[test]
fn the_usage_budgets_wait_on_the_two_journeys_they_read_and_coverage_runs_no_usage_workload() {
    let checkout = Checkout::new();
    let budgets = checkout.selected(&["npx", "nx", "run", "onevcs-usage-workload:budgets"], &[]);
    assert_eq!(
        budgets,
        set(&[
            "onevcs-usage-ci-fetch:test",
            "onevcs-usage-workload:budgets",
            "onevcs-usage-workload:test",
        ])
    );
    let coverage = checkout.selected(&["npx", "nx", "run", "onevcs:coverage"], &[]);
    assert!(
        coverage.contains("onevcs-usage-ci-fetch:test"),
        "{coverage:?}"
    );
    assert!(
        !coverage
            .iter()
            .any(|task| task.starts_with("onevcs-usage-workload:")),
        "{coverage:?}"
    );
}

#[test]
fn full_size_export_and_recovery_workloads_have_independent_edges() {
    let checkout = Checkout::new();
    for (path, export, recovery) in [
        ("crates/onevcs/tests/recovery-workload/main.rs", false, true),
        (
            "crates/onevcs/tests/recovery-workload/export/main.rs",
            true,
            false,
        ),
        (
            "crates/onevcs/scripts/export-wall-time-budget.mjs",
            true,
            false,
        ),
        ("crates/onevcs/src/retire.rs", false, true),
        ("crates/onevcs/src/cli.rs", false, true),
    ] {
        checkout.branch_changing("change", &[path]);
        let tasks = checkout.selected(
            &["bash", "scripts/nx-affected.sh", "-t", "test"],
            &[("ONEVCS_NX_BASE_REF", "main")],
        );
        let projects = projects_running(&tasks, "test");
        assert_eq!(
            projects.contains("onevcs-export-workload"),
            export,
            "{path}: {tasks:?}"
        );
        assert_eq!(
            projects.contains("onevcs-recovery"),
            recovery,
            "{path}: {tasks:?}"
        );
    }
}

#[test]
fn lfs_cancellation_follows_its_own_inputs_without_unrelated_commands() {
    let checkout = Checkout::new();
    for (path, expected) in [
        ("crates/onevcs/tests/e2e/export_lfs_gate.rs", true),
        ("crates/onevcs/src/publish.rs", true),
        ("crates/onevcs/src/retire.rs", false),
        ("crates/onevcs/tests/e2e/cli.rs", false),
    ] {
        checkout.branch_changing("change", &[path]);
        let tasks = checkout.selected(
            &["bash", "scripts/nx-affected.sh", "-t", "test"],
            &[("ONEVCS_NX_BASE_REF", "main")],
        );
        assert_eq!(
            projects_running(&tasks, "test").contains("onevcs-export-cancellation"),
            expected,
            "{path}: {tasks:?}"
        );
    }
}

#[test]
fn a_change_under_crates_reaches_the_crate_and_every_tier_that_reads_it() {
    let checkout = Checkout::new();
    checkout.branch_changing("change", &["crates/onevcs/src/lib.rs"]);
    let tasks = checkout.selected(
        &["bash", "scripts/nx-affected.sh", "-t", "test"],
        &[("ONEVCS_NX_BASE_REF", "main")],
    );
    assert_eq!(
        projects_running(&tasks, "test"),
        set(&GATE_PROJECTS)
            .into_iter()
            .filter(|project| {
                ![
                    "github-workflows",
                    "onevcs-coverage-script",
                    "onevcs-graph",
                    "onevcs-pool-workload",
                    "onevcs-usage-action",
                    "onevcs-usage-ci-fetch",
                    "onevcs-usage-compaction",
                    "onevcs-usage-workload",
                ]
                .contains(&project.as_str())
            })
            .collect(),
        "a change to the crate's source selected {tasks:?}"
    );
}

#[test]
fn any_rust_project_affected_runs_the_rust_artifact_jobs_and_none_affected_skips_them() {
    // CI's `cross`, `msrv`, `deny` and `install` jobs run when `just
    // affected-rust` says `true`. A change confined to a test file of a split
    // tier — here the compatibility project's, which reaches no other project — is
    // still a Rust change those jobs exist to build.
    let checkout = Checkout::new();
    checkout.branch_changing("tests-only", &["compat/tests/verdicts.rs"]);
    checkout
        .just(&["affected-rust"], &[("ONEVCS_NX_BASE_REF", "main")])
        .succeeded()
        .answered("true");

    // And a change no Rust project reads leaves them off.
    checkout.branch_changing("prose-only", &["DESIGN.md"]);
    checkout
        .just(&["affected-rust"], &[("ONEVCS_NX_BASE_REF", "main")])
        .succeeded()
        .answered("false");
}

#[test]
fn the_release_pull_request_gets_the_sweep_and_an_ordinary_one_the_affected_tier() {
    // One change, reaching three tiers; what the build runs is decided by whose pull
    // request it is.
    let checkout = Checkout::new();
    checkout.branch_changing("change", &["scripts/coverage.sh"]);

    let release = pull_request("release-plz-2026-10-06T12-00-00Z");
    checkout
        .just(&["ci-tier", "select"], &release)
        .succeeded()
        .answered("sweep");
    let swept = checkout.selected(&["just", "ci-tier", "run", "-t", "check"], &release);
    assert_eq!(
        projects_running(&swept, "check"),
        set(&GATE_PROJECTS),
        "the release PR's sweep selected {swept:?}"
    );
    for live in [
        "onevcs-live",
        "onevcs-release-pr",
        "onevcs-lint-llm-diff",
        "workspace",
    ] {
        assert!(
            !swept
                .iter()
                .any(|task| task.starts_with(&format!("{live}:"))),
            "the sweep reached {live}: {swept:?}"
        );
    }

    let ordinary = pull_request("feature/scripts");
    checkout
        .just(&["ci-tier", "select"], &ordinary)
        .succeeded()
        .answered("affected");
    let scoped = checkout.selected(&["just", "ci-tier", "run", "-t", "check"], &ordinary);
    assert_eq!(
        projects_running(&scoped, "check"),
        set(&[
            "onevcs-check-watch",
            "onevcs-contract",
            "onevcs-coverage-script",
            "onevcs-export-bounds",
            "onevcs-export-cancellation",
            "onevcs-graph",
            "onevcs-recovery",
            "onevcs-recovery-cost",
            "onevcs-replace-branch",
            "onevcs-scripts-e2e",
            "onevcs-sessionless-e2e",
            "onevcs-usage-ci-fetch",
            "onevcs-usage-compaction",
            "onevcs-usage-operations",
            "onevcs-usage-recording",
            "onevcs-usage-report"
        ]),
        "an ordinary pull request's affected tier selected {scoped:?}"
    );
}

#[test]
fn an_unknown_tier_command_is_refused_naming_it_and_a_valid_one() {
    let refused = Reported::from(
        Command::new("bash")
            .args(["scripts/ci-tier.sh", "sweep"])
            .current_dir(crate::support::workspace_root())
            .output()
            .expect("bash must be on PATH"),
    );
    assert_eq!(refused.status.code(), Some(2), "{}", refused.stderr);
    for needle in [
        "'sweep' is not a command; it takes 'select' or 'run'",
        "ACTION: e.g. 'scripts/ci-tier.sh select'",
    ] {
        assert!(
            refused.stderr.contains(needle),
            "expected {needle:?}:\n{}",
            refused.stderr
        );
    }
}

/// The cross-platform legs run the recovery tier as `test-quick`, whose test binary
/// is `#![cfg(unix)]`: on Windows it holds no tests, and nextest refuses an empty run
/// by default. The recipe tells nextest an empty run passes there and fails
/// everywhere the journeys exist, so a filter that stopped matching them is still a
/// finding on Linux and macOS.
#[test]
fn the_recovery_tier_accepts_an_empty_run_only_where_its_journeys_do_not_compile() {
    let planned = Reported::from(
        Command::new("just")
            .args(["--dry-run", "_recovery-quick"])
            .current_dir(crate::support::workspace_root())
            .output()
            .expect("just must be on PATH to run this repository's recipes"),
    );
    assert!(planned.status.success(), "{}", planned.stderr);
    let expected = if cfg!(unix) {
        "--no-tests=fail"
    } else {
        "--no-tests=pass"
    };
    let nextest = planned
        .stderr
        .lines()
        .find(|line| line.contains("cargo nextest run") && line.contains("recovery-workload"))
        .unwrap_or_else(|| panic!("the recipe runs the workload binary:\n{}", planned.stderr));
    assert!(
        nextest.trim_end().ends_with(expected),
        "expected {expected} on this platform: {nextest}"
    );
}

/// Replace one test recipe in the copy's justfile, dependency and body, with a counter.
fn count_runs_of(checkout: &Checkout, recipe: &str, counter: &Path) {
    let justfile = checkout.root.join("justfile");
    let text = std::fs::read_to_string(&justfile).expect("the copy has a justfile");
    let opening = format!("\n{recipe}:");
    let at = text
        .find(&opening)
        .unwrap_or_else(|| panic!("the justfile has no {recipe} recipe"));
    let lines = text[at + 1..].split_inclusive('\n');
    let length: usize = lines
        .enumerate()
        .take_while(|(number, line)| *number == 0 || line.starts_with(' '))
        .map(|(_, line)| line.len())
        .sum();
    // Up to the newline the next recipe, or a blank line, follows.
    let end = at + length;
    let replaced = format!(
        "{}\n{recipe}:\n    @echo ran >> '{}'{}",
        &text[..at],
        counter.display(),
        &text[end..]
    );
    std::fs::write(&justfile, replaced).expect("the copy's justfile is writable");
}

fn runs(counter: &Path) -> usize {
    std::fs::read_to_string(counter)
        .map(|text| text.lines().count())
        .unwrap_or(0)
}

#[test]
fn a_tier_runs_again_for_a_change_to_what_it_reads_and_is_replayed_otherwise() {
    let checkout = Checkout::new();
    // llmlint: ignore-block[e2e_not_mocked,tests_mirror_real_usage] what is under
    // test is Nx's cache keyed on each tier's declared inputs, and telling a
    // replayed task from a re-run one means counting runs — no command a user runs
    // reports that difference in a form a test can read, and the real tiers' bodies
    // would spend minutes per run proving nothing more about the key. The target
    // declarations, `nx.json`, `scripts/nx.sh`, Nx and its cache are all the real
    // ones; only the two recipe bodies are counters.
    let unit = checkout.outside.join("onevcs-runs");
    let contract = checkout.outside.join("onevcs-contract-runs");
    count_runs_of(&checkout, "_unit-test", &unit);
    count_runs_of(&checkout, "_contract-test", &contract);
    // llmlint: ignore-end[e2e_not_mocked,tests_mirror_real_usage]
    let run = || {
        checkout
            .command("bash")
            .args([
                "scripts/nx.sh",
                "run-many",
                "-t",
                "test",
                "-p",
                "onevcs",
                "onevcs-contract",
            ])
            .output()
            .map(Reported::from)
            .expect("the tiers run")
            .succeeded()
            .status
    };

    run();
    assert_eq!(
        (runs(&unit), runs(&contract)),
        (1, 1),
        "a cold cache runs both"
    );
    run();
    assert_eq!(
        (runs(&unit), runs(&contract)),
        (1, 1),
        "an unchanged tree replays both"
    );

    // A workflow is the contract tier's input and not the unit tier's.
    checkout.append(".github/workflows/ci.yml");
    run();
    assert_eq!(
        (runs(&unit), runs(&contract)),
        (1, 2),
        "a workflow change reruns the contract tier alone"
    );

    // Prose neither tier reads.
    checkout.append("DESIGN.md");
    run();
    assert_eq!(
        (runs(&unit), runs(&contract)),
        (1, 2),
        "a change outside both tiers' inputs reruns neither"
    );

    // The crate's source is both tiers' input.
    checkout.append("crates/onevcs/src/lib.rs");
    run();
    assert_eq!(
        (runs(&unit), runs(&contract)),
        (2, 3),
        "a crate change reruns both"
    );
}

#[test]
fn pool_workload_is_absent_from_every_check_graph_and_present_only_when_requested() {
    let checkout = Checkout::new();
    let all = checkout.selected(&["npx", "nx", "run-many", "-t", "check"], &[]);
    assert!(projects_running(&all, "workload").is_empty());
    for (branch, path) in [
        ("maintenance-only", "crates/onevcs/src/pool/maintain.rs"),
        ("workload-only", "crates/onevcs/tests/pool-workload/main.rs"),
    ] {
        checkout.branch_changing(branch, &[path]);
        let selected = checkout.selected(
            &["npx", "nx", "affected", "-t", "check", "--base", "main"],
            &[],
        );
        assert!(
            projects_running(&selected, "workload").is_empty(),
            "{selected:?}"
        );
    }
    let workloads = checkout.selected(&["npx", "nx", "run-many", "-t", "workload"], &[]);
    assert_eq!(
        projects_running(&workloads, "workload"),
        set(&["onevcs-pool-workload"])
    );
}

#[test]
fn pool_maintenance_budget_is_absent_from_every_per_change_graph_and_run_by_the_release_sweep() {
    // The measurement builds the repository twice, so no per-change path may reach
    // it: neither `check` over every project, nor the cross-platform tier, nor the
    // affected run over a change to the crate, the measurement or the project graph.
    let pool = |tasks: &BTreeSet<String>| -> BTreeSet<String> {
        tasks
            .iter()
            .filter(|task| task.starts_with("pool-maintenance:"))
            .cloned()
            .collect()
    };
    let checkout = Checkout::new();
    for program in [
        &["npx", "nx", "run-many", "-t", "check"][..],
        &[
            "npx",
            "nx",
            "run-many",
            "-t",
            "format-check,lint,test-quick",
        ][..],
    ] {
        let tasks = checkout.selected(program, &[]);
        assert!(pool(&tasks).is_empty(), "{program:?} selected {tasks:?}");
    }
    for (branch, path) in [
        ("source-only", "crates/onevcs/src/lib.rs"),
        ("measurement-only", "pool-maintenance/measure.sh"),
        ("budget-only", "pool-maintenance/budgets.yaml"),
        ("project-only", "pool-maintenance/project.json"),
        ("declaration-only", "onevcs.toml"),
        ("graph-only", "nx.json"),
    ] {
        checkout.branch_changing(branch, &[path]);
        let tasks = checkout.selected(
            &["bash", "scripts/nx-affected.sh", "-t", "check"],
            &[("ONEVCS_NX_BASE_REF", "main")],
        );
        assert!(
            pool(&tasks).is_empty(),
            "a change to {path} selected {tasks:?}"
        );
    }

    // Asked for by name, the recipe the release sweep runs selects the measurement.
    let requested = checkout.selected(&["npx", "nx", "run", "pool-maintenance:budgets-host"], &[]);
    assert_eq!(requested, set(&["pool-maintenance:budgets-host"]));
    let recipe = checkout
        .just(&["--dry-run", "pool-maintenance-budget"], &[])
        .stderr;
    assert!(
        recipe.contains("run pool-maintenance:budgets-host"),
        "the recipe runs the project's budget check:\n{recipe}"
    );

    // And the release sweep runs that recipe after its quality gate, and is the only
    // CI job that does.
    let workflow: serde_json::Value = serde_saphyr::from_str(
        &std::fs::read_to_string(checkout.root.join(".github/workflows/ci.yml"))
            .expect("CI's workflow is in the copy"),
    )
    .expect("CI's workflow is YAML");
    let jobs = workflow["jobs"].as_object().expect("the workflow has jobs");
    let runs = |job: &serde_json::Value| -> Vec<String> {
        job["steps"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|step| step["run"].as_str().map(str::trim).map(str::to_owned))
            .collect()
    };
    let budgeted: Vec<&String> = jobs
        .iter()
        .filter(|(_, job)| {
            runs(job)
                .iter()
                .any(|run| run == "just pool-maintenance-budget")
        })
        .map(|(name, _)| name)
        .collect();
    assert_eq!(budgeted, ["sweep"], "jobs running the budget: {budgeted:?}");
    let sweep = runs(&jobs["sweep"]);
    let gate = sweep
        .iter()
        .position(|run| run == "just ci-tier run -t check");
    let budget = sweep
        .iter()
        .position(|run| run == "just pool-maintenance-budget");
    assert!(
        matches!((gate, budget), (Some(gate), Some(budget)) if gate < budget),
        "the sweep runs its gate, then the budget: {sweep:?}"
    );
    assert_eq!(
        jobs["sweep"]["if"].as_str(),
        Some("needs.changes.outputs.tier == 'sweep'"),
        "the sweep is the release pull request's alone"
    );
}
