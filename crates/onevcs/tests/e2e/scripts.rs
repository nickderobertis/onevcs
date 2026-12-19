//! The wrapper scripts whose *diagnostics are the deliverable*.
//!
//! `scripts/nx-affected.sh` fails closed: whenever it cannot derive a merge base
//! it widens the scope and says so, because affected selection is a speed
//! optimisation and one that can silently skip a check is a correctness hole.
//! `crates/onevcs/release/retry-install.sh` retries a post-publish install until the index a
//! user resolves from actually serves it, and reports each attempt.
//! `crates/onevcs/release/publish-crates.sh` decides whether a version is already live before it
//! publishes anything, and decides it by reading a path derived from the crate's
//! name — crates.io's sharding rule, restated in shell because nothing can be
//! asked for it. That derivation is gated below, for every class of the rule.
//!
//! `scripts/release-probe.sh` answers what a public registry serves for one
//! artifact this repository publishes, and its three answers — a version, no
//! release yet, and not answered — are what a consumer sequences a release
//! behind. Its journeys are the one set here that spawns a script *directly*
//! rather than through `bash`, because that is how the release-target contract
//! says a probe is run.
//!
//! `scripts/report-workflow-failure.sh` is what a workflow with no pull request
//! to turn red announces a failure through: one issue in this repository, and a
//! comment on that same issue at each further failure. Which of those two it does
//! is a decision with two branches and a wrong answer that is worse than silence
//! — a second issue nobody reads, or a comment on somebody else's — so both are
//! driven below against a stubbed `gh`.
//!
//! `scripts/screenshots-normalize.awk` is the odd one out, and it is here because
//! its deliverable is the files it writes rather than what it printed: it rewrites
//! every per-run value in a screenshot capture to a fixed placeholder, and the
//! property screencomp gates is that two captures of one build come out
//! byte-identical. So its journeys compare the normalized bytes of two captures
//! that differ only in what a re-capture differs in.
//!
//! In those five, what the script printed *is* the behaviour — a run that widened
//! its scope, retried an install, skipped a version already live, found no
//! release, or filed a failure is indistinguishable from one that did not, except
//! for what it printed and, for the reporter, the argv it invoked. So these
//! journeys assert the message rather than merely the exit status, driving each
//! script the way its caller does.
//!
//! `scripts/release-pr-carry.sh` is what keeps a release pull request's
//! `compat/Cargo.lock` at the version release-plz bumped: it reads release-plz's
//! JSON, and pushes one bot-authored commit onto the release PR's branch when
//! `scripts/release-pr-lockfiles.sh` changes anything there. Its journeys run both
//! scripts for real against a scratch `origin`, because the branch it pushed and
//! what that branch then locks are the behaviour; `scripts/release-pr-check.sh`,
//! which cuts a release PR's tree with the real `release-plz`, is driven here only
//! up to its refusals, and in full by `tests/release_pr/` — its own binary, run with
//! the pinned `release-plz` by CI's `release-pr` job, which installs it.
//!
//! Unix only, like `smoke.rs` beside it: `nx-affected.sh` runs on the Linux
//! `changes` and `gate` jobs alone, and the platform-specific half of
//! `retry-install.sh`'s job — that a real `pip`/`npm install` resolves on this
//! runner — is what `release.yml`'s own matrix proves. What is under test here is
//! the script's decisions, which are the same shell either way.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::support::workspace_root;

/// One script run, with the environment a journey needs and nothing inherited
/// that would change its answer.
///
/// `CI`, the base variables and the event variables are cleared on every run: this
/// suite is itself executed by CI, and an inherited `GITHUB_BASE_REF` or
/// `GITHUB_HEAD_REF` would silently move `nx-affected.sh` or `ci-tier.sh` off the
/// path the journey means to exercise.
struct Run {
    command: Command,
}

impl Run {
    fn script(relative: &str) -> Self {
        let root = workspace_root();
        let script = root.join(relative);
        assert!(script.is_file(), "{} must exist", script.display());

        let mut command = Command::new("bash");
        command
            .arg(script)
            .current_dir(&root)
            .env_remove("CI")
            .env_remove("ONEVCS_NX_BASE_REF")
            .env_remove("ONEVCS_NX_BASE_SHA")
            .env_remove("GITHUB_BASE_REF")
            .env_remove("GITHUB_HEAD_REF")
            .env_remove("GITHUB_EVENT_NAME");
        Self { command }
    }

    fn arg(mut self, arg: impl AsRef<std::ffi::OsStr>) -> Self {
        self.command.arg(arg);
        self
    }

    fn args<I: IntoIterator<Item = S>, S: AsRef<std::ffi::OsStr>>(mut self, args: I) -> Self {
        self.command.args(args);
        self
    }

    fn env(mut self, key: &str, value: impl AsRef<std::ffi::OsStr>) -> Self {
        self.command.env(key, value);
        self
    }

    /// Run from `dir` rather than this workspace's root.
    fn current_dir(mut self, dir: &Path) -> Self {
        self.command.current_dir(dir);
        self
    }

    /// Put `dir` ahead of the inherited `PATH`, so a stub in it wins.
    fn path_prefix(mut self, dir: &Path) -> Self {
        let mut path = std::ffi::OsString::from(dir);
        path.push(":");
        path.push(std::env::var_os("PATH").unwrap_or_default());
        self.command.env("PATH", path);
        self
    }

    fn output(mut self) -> Reported {
        let output = self
            .command
            .output()
            .expect("bash must be available to run this repository's scripts");
        Reported::from(output)
    }
}

/// What a script said, as a reader of the terminal sees it.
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
    fn failed(&self) -> &Self {
        assert!(
            !self.status.success(),
            "expected a non-zero exit:\n--- stdout ---\n{}\n--- stderr ---\n{}",
            self.stdout,
            self.stderr
        );
        self
    }

    #[track_caller]
    fn said(&self, fragment: &str) -> &Self {
        assert!(
            self.stderr.contains(fragment),
            "stderr does not report {fragment:?}:\n{}",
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

    #[track_caller]
    fn printed(&self, fragment: &str) -> &Self {
        assert!(
            self.stdout.contains(fragment),
            "stdout does not report {fragment:?}:\n{}",
            self.stdout
        );
        self
    }
}

/// A remote-tracking ref pointing at `HEAD`, so a journey that needs a derivable
/// merge base has one wherever it runs.
///
/// It cannot rely on `origin/main`: the `cross` matrix checks out shallow with no
/// remote-tracking refs at all, and a journey that quietly took the no-merge-base
/// path there would assert nothing while still passing.
struct TrackingRef {
    name: String,
}

impl TrackingRef {
    fn at_head(name: &str) -> Self {
        let this = Self {
            name: name.to_owned(),
        };
        this.git(&["update-ref", &this.qualified(), "HEAD"]);
        this
    }

    fn qualified(&self) -> String {
        format!("refs/remotes/origin/{}", self.name)
    }

    fn git(&self, args: &[&str]) {
        let status = Command::new("git")
            .args(args)
            .current_dir(workspace_root())
            .status()
            .expect("git must be available to prepare this journey's base ref");
        assert!(status.success(), "git {args:?} failed");
    }
}

impl Drop for TrackingRef {
    fn drop(&mut self) {
        // Best-effort: a panicking journey must report its own failure, not a
        // cleanup one on top of it.
        let _ = Command::new("git")
            .args(["update-ref", "-d", &self.qualified()])
            .current_dir(workspace_root())
            .status();
    }
}

/// A directory holding one executable stub, first on `PATH`.
fn stub(name: &str, body: &str) -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("a temporary directory for the stub");
    let path = dir.path().join(name);
    std::fs::write(&path, body).expect("the stub must be writable");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
        .expect("the stub must be executable");
    dir
}

/// A command that fails `failures` times and then succeeds, for driving the
/// retry loop the way a racing registry does.
fn flaky_command(failures: u32) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("a temporary directory for the flaky command");
    let script = dir.path().join("install.sh");
    std::fs::write(
        &script,
        format!(
            r#"#!/usr/bin/env bash
set -eu
counter="$(dirname "$0")/attempts"
attempts=$(( $(cat "$counter" 2>/dev/null || echo 0) + 1 ))
printf '%s' "$attempts" >"$counter"
if [ "$attempts" -le {failures} ]; then
  echo "ERROR: No matching distribution found for onevcs-cli==9.9.9"
  exit 1
fi
echo "Successfully installed onevcs-cli-9.9.9"
"#
        ),
    )
    .expect("the flaky command must be writable");
    (dir, script)
}

#[test]
fn a_build_with_no_base_branch_counts_every_project_as_affected() {
    // A push build is *on* the base branch, so there is no base to scope against
    // and no honest answer but "everything".
    Run::script("scripts/nx-affected.sh")
        .args(["--affects", "onevcs"])
        .env("CI", "1")
        .output()
        .succeeded()
        .answered("true")
        .said("not a pull-request build")
        // The lever, on the same line as the fact.
        .said("ONEVCS_NX_BASE_REF")
        .said("'onevcs' counts as affected");
}

#[test]
fn a_base_reference_that_is_not_a_branch_name_is_rejected_at_the_boundary() {
    // It reaches `git fetch` as a refspec, so its shape is validated rather than
    // trusted — and a rejected ref still fails closed rather than scoping to
    // nothing.
    Run::script("scripts/nx-affected.sh")
        .args(["--affects", "onevcs"])
        .env("ONEVCS_NX_BASE_REF", "not a branch; rm -rf /")
        .output()
        .succeeded()
        .answered("true")
        .said("is not a usable branch name")
        .said("'onevcs' counts as affected");
}

#[test]
fn a_project_counts_as_affected_when_nx_cannot_answer() {
    // Nx failing to list the affected projects is not "nothing is affected". The
    // stub breaks the one interpreter Nx runs on, which is how a broken install
    // presents.
    let base = TrackingRef::at_head("e2e-nx-cannot-answer");
    // The layer under test is nx-affected.sh's decision, and it is driven for real; Nx
    // is the dependency whose failure is this branch's precondition. A working Nx cannot
    // be asked to fail, and the alternative — breaking the checkout's own node_modules —
    // would take every other journey down with it.
    // llmlint: ignore[e2e_not_mocked] see the note directly above.
    let broken_node = stub("node", "#!/bin/sh\nexit 1\n");

    Run::script("scripts/nx-affected.sh")
        .args(["--affects", "onevcs"])
        .env("ONEVCS_NX_BASE_REF", &base.name)
        .path_prefix(broken_node.path())
        .output()
        .succeeded()
        .answered("true")
        .said("Nx could not list the affected projects")
        // Reproducible by hand: the reader gets the command, not just the verdict.
        .said("just nx show projects --affected");
}

#[test]
fn a_run_with_no_merge_base_runs_every_project_rather_than_the_affected_ones() {
    // The other mode of the same fail-closed decision: not an answer about one
    // project, but a target actually dispatched over the whole graph. Asserting
    // Nx's own success line is what proves it delegated to `run-many` instead of
    // scoping to a base it never had.
    Run::script("scripts/nx-affected.sh")
        .args(["-t", "e2e-no-such-target"])
        .env("ONEVCS_NX_BASE_REF", "not a branch")
        .output()
        .succeeded()
        .said("no merge base, so every project runs")
        .printed("nx: requested targets succeeded");
}

#[test]
fn affected_selection_needs_something_to_select() {
    Run::script("scripts/nx-affected.sh")
        .arg("--affects")
        .output()
        .failed()
        .said("--affects needs a project name");
}

/// This checkout's `HEAD`, as the full commit id a push event names.
fn head_commit() -> String {
    let output = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(workspace_root())
        .output()
        .expect("git must be available to read HEAD");
    assert!(output.status.success(), "git rev-parse HEAD failed");
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

#[test]
fn a_push_build_scopes_to_the_commit_the_push_replaced() {
    // A push to main is *on* the base branch, so CI names the commit the push
    // replaced (`github.event.before`) instead. Named as `HEAD` itself, nothing
    // lies between the two, so no project is affected — an answer only a scoped
    // run can give, where the push build without a base answers "everything".
    let before = head_commit();
    Run::script("scripts/nx-affected.sh")
        .args(["--affects", "tag:lang:rust"])
        .env("CI", "1")
        .env("ONEVCS_NX_BASE_SHA", &before)
        .output()
        .succeeded()
        .answered("false");
    // And the run mode dispatches `nx affected` against it rather than widening.
    let run = Run::script("scripts/nx-affected.sh")
        .args(["-t", "e2e-no-such-target"])
        .env("CI", "1")
        .env("ONEVCS_NX_BASE_SHA", &before)
        .output();
    run.succeeded().printed("nx: requested targets succeeded");
    assert!(
        !run.stderr.contains("every project runs"),
        "a push build with a base widened anyway:\n{}",
        run.stderr
    );
}

#[test]
fn a_named_base_commit_takes_precedence_over_a_base_branch() {
    // The branch here is not even a usable name; the commit decides alone, so the
    // branch is never read, let alone refused.
    let reported = Run::script("scripts/nx-affected.sh")
        .args(["--affects", "tag:lang:rust"])
        .env("ONEVCS_NX_BASE_SHA", head_commit())
        .env("ONEVCS_NX_BASE_REF", "not a branch")
        .output();
    reported.succeeded().answered("false");
    assert!(
        !reported.stderr.contains("not a usable branch name"),
        "the branch was read although a commit was named:\n{}",
        reported.stderr
    );
}

#[test]
fn a_named_base_commit_that_does_not_resolve_fails_closed_naming_the_variable() {
    // GitHub's `before` for the first push of a branch is all zeros, and a
    // force-push can name a commit this checkout never fetched: neither is a base,
    // so everything is affected — and the variable that carried it is named.
    for unresolvable in ["0000000000000000000000000000000000000000", "HEAD; rm -rf /"] {
        Run::script("scripts/nx-affected.sh")
            .args(["--affects", "tag:lang:rust"])
            .env("CI", "1")
            .env("ONEVCS_NX_BASE_SHA", unresolvable)
            .output()
            .succeeded()
            .answered("true")
            .said(&format!(
                "ONEVCS_NX_BASE_SHA '{unresolvable}' is not a commit"
            ))
            .said("counts as affected");
        Run::script("scripts/nx-affected.sh")
            .args(["-t", "e2e-no-such-target"])
            .env("CI", "1")
            .env("ONEVCS_NX_BASE_SHA", unresolvable)
            .output()
            .succeeded()
            .said(&format!(
                "ONEVCS_NX_BASE_SHA '{unresolvable}' is not a commit"
            ))
            .said("no merge base, so every project runs")
            .printed("nx: requested targets succeeded");
    }
}

#[test]
fn a_push_build_with_no_named_base_runs_every_project() {
    // Neither a commit nor a branch: a push build fails closed to the full sweep.
    Run::script("scripts/nx-affected.sh")
        .args(["-t", "e2e-no-such-target"])
        .env("CI", "1")
        .output()
        .succeeded()
        .said("not a pull-request build")
        .said("no merge base, so every project runs")
        .printed("nx: requested targets succeeded");
}

#[test]
fn an_install_that_needed_a_second_attempt_reports_the_first_one() {
    // `-- COMMAND` is this script's documented interface, not a collaborator standing in
    // for one: the retry loop, its budget arithmetic, and its reporting all run for real.
    // No registry can be asked to withhold a version and then serve it, which is the race
    // the loop exists for.
    // llmlint: ignore[e2e_not_mocked] see the note directly above.
    let (_dir, script) = flaky_command(1);

    Run::script("crates/onevcs/release/retry-install.sh")
        .args(["--budget", "60", "--first-delay", "1", "--max-delay", "1"])
        .args(["--label", "onevcs-cli 9.9.9 from the test registry"])
        .arg("--")
        .args(["bash".as_ref(), script.as_os_str()])
        .output()
        .succeeded()
        .printed("onevcs-cli 9.9.9 from the test registry: installed on attempt 2")
        .said("attempt 1 failed after")
        // Both halves on one line: what happened, and that it is being retried.
        .said("No matching distribution found")
        .said("retrying in 1s");
}

#[test]
fn an_install_the_registry_never_serves_fails_with_the_last_attempt_in_full() {
    // Same as the journey above: the command is the script's own operand, and a real
    // install that never converges would spend the ten-minute production budget to prove
    // it.
    // llmlint: ignore[e2e_not_mocked] see the note directly above.
    let (_dir, script) = flaky_command(u32::MAX);

    // The bounds are chosen so that the *count* is decided by the arithmetic rather
    // than by how loaded the machine is: after the second failure `SECONDS + delay`
    // is over the budget however fast the attempts were, and the first attempt has
    // three seconds of room before it could exhaust it on its own.
    Run::script("crates/onevcs/release/retry-install.sh")
        .args(["--budget", "5", "--first-delay", "2", "--max-delay", "4"])
        .args(["--label", "onevcs-cli 9.9.9 from the test registry"])
        .args(["--action", "check that the release job published it"])
        .arg("--")
        .args(["bash".as_ref(), script.as_os_str()])
        .output()
        .failed()
        // The attempt that exhausted the budget says so without promising another.
        .said("attempt 2 failed after")
        // Then the tool's own words, not this script's summary of them.
        .said("--- last attempt's output ---")
        .said("No matching distribution found for onevcs-cli==9.9.9")
        .said("::error::onevcs-cli 9.9.9 from the test registry: still not installable after 2 attempts")
        .said("ACTION: check that the release job published it");
}

#[test]
fn a_budget_that_is_not_a_number_of_seconds_is_rejected_before_anything_runs() {
    Run::script("crates/onevcs/release/retry-install.sh")
        .args(["--budget", "ten minutes", "--", "true"])
        .output()
        .failed()
        .said("--budget needs a whole number of seconds, not 'ten minutes'")
        .said("ACTION: run 'retry-install.sh");
}

// llmlint: ignore-block[e2e_not_mocked] the two programs stubbed here are the script's
// external boundaries, and neither can be driven for real by a suite: no registry can be
// asked to withhold a version and then serve it, which is the whole decision under test,
// and a `cargo publish` that ran would push this workspace to crates.io from a test. What
// the script itself decides — the index path, the skip, the order, the refusals — runs
// unstubbed, and the derivation is also driven with no stubs at all in
// `the_index_path_a_publish_reads_is_derived_from_the_crates_name` below.
/// A directory of stubs put ahead of `PATH`, so a journey can drive
/// `publish-crates.sh` without a registry and without publishing anything.
///
/// `curl` and `cargo` are the script's two collaborators, and both are the
/// external boundary rather than a step of the script: one is the registry, and
/// the other is the publish this suite must never actually perform. Everything the
/// script decides — the index path it reads, whether the version it found is
/// already live, what it says, and whether it goes on to publish — runs for real.
struct Registry {
    dir: tempfile::TempDir,
}

impl Registry {
    /// A registry whose index answers `status` — and, for a 200, `body` — for
    /// whatever is asked of it, and a `cargo` that records what it was asked to do
    /// instead of doing it.
    fn answering(status: &str, body: &str) -> Self {
        let dir = tempfile::tempdir().expect("a temporary directory for the stubs");
        let asked = dir.path().join("asked");
        let published = dir.path().join("published");
        // The body goes through a file rather than into the stub's text: an index
        // document is one JSON record per *line*, and a body embedded in a shell
        // string cannot carry a newline the script would read as one.
        let served = dir.path().join("served");
        std::fs::write(&served, body).expect("a body the stub registry can serve");
        // The registry is the boundary: a public service across the network, and
        // this tier is offline and credential-free by rule — which is what lets
        // `just check` need neither. tests/smoke/releases.rs drives the real three.
        // llmlint: ignore[e2e_not_mocked] see the note directly above.
        write_stub(
            &dir.path().join("curl"),
            &format!(
                "#!/usr/bin/env bash\n\
                 set -eu\n\
                 out=\"\"\n\
                 while [ $# -gt 0 ]; do\n\
                 \x20 case \"$1\" in\n\
                 \x20   -o) out=\"$2\"; shift 2 ;;\n\
                 \x20   https://*) printf '%s\\n' \"$1\" >>\"{asked}\"; shift ;;\n\
                 \x20   *) shift ;;\n\
                 \x20 esac\n\
                 done\n\
                 [ -z \"$out\" ] || cat \"{served}\" >\"$out\"\n\
                 printf '%s' {status:?}\n",
                asked = asked.display(),
                served = served.display(),
            ),
        );
        write_stub(
            &dir.path().join("cargo"),
            &format!(
                "#!/usr/bin/env bash\n\
                 set -eu\n\
                 if [ \"${{1:-}}\" = \"pkgid\" ]; then\n\
                 \x20 case \"${{3:-}}\" in\n\
                 \x20   {PKGID}\n\
                 \x20   *) echo \"error: package ID specification \\`${{3:-}}\\` did not \
                 match any packages\" >&2; exit 101 ;;\n\
                 \x20 esac\n\
                 \x20 exit 0\n\
                 fi\n\
                 printf '%s\\n' \"$*\" >>\"{published}\"\n",
                published = published.display(),
            ),
        );
        Self { dir }
    }

    /// A registry serving nothing: every crate reads as not yet published.
    fn serving_nothing() -> Self {
        Self::answering("404", "")
    }

    fn run(&self) -> Run {
        Run::script("crates/onevcs/release/publish-crates.sh").path_prefix(self.dir.path())
    }

    fn asked(&self) -> Vec<String> {
        read_lines(&self.dir.path().join("asked"))
    }

    fn published(&self) -> Vec<String> {
        read_lines(&self.dir.path().join("published"))
    }
}

/// A sparse-index document in the registry's own shape: one JSON record per line,
/// oldest first, each carrying the crate's `name`, its `vers`, and dependencies that
/// state a `req` rather than a `vers` of their own.
///
/// The last line is the version the journeys declare, so this is a crate the index
/// already serves.
const INDEX_SERVING_9_9_9: &str = concat!(
    r#"{"name":"onevcs","vers":"9.9.8","deps":[{"name":"serde","req":"^9.9.9"}],"yanked":false}"#,
    "\n",
    r#"{"name":"onevcs","vers":"9.9.9","deps":[],"yanked":false}"#,
    "\n",
);

/// The same document one release earlier: every record is a version other than the
/// one being published, and one of them names `9.9.9` as a dependency's `req`.
const INDEX_WITHOUT_9_9_9: &str = concat!(
    r#"{"name":"onevcs","vers":"9.9.7","deps":[],"yanked":true}"#,
    "\n",
    r#"{"name":"onevcs","vers":"9.9.8","deps":[{"name":"serde","req":"=9.9.9"}],"yanked":false}"#,
    "\n",
);

/// What the stub `cargo pkgid` answers for this workspace's published crates,
/// at versions no release has ever cut, so nothing here can match a real one.
///
/// Cargo spells a package id two ways — `<source>#<version>` when the package name
/// is its directory's, and `<source>#<name>@<version>` when it is not — so each is
/// here, and both parses are driven by the journeys below.
const PKGID: &str = "onevcs-usage) printf 'path+file:///w/crates/onevcs-usage#7.7.7\\n' ;;\n\
                     \x20   onevcs-usage-report) \
                     printf 'path+file:///w/crates/onevcs-usage-report#6.6.6\\n' ;;\n\
                     \x20   onevcs) printf 'path+file:///w/crates/onevcs#9.9.9\\n' ;;\n\
                     \x20   onevcs-testing) \
                     printf 'path+file:///w/crates/x#onevcs-testing@8.8.8\\n' ;;";

fn read_lines(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn write_stub(path: &Path, body: &str) {
    std::fs::write(path, body).expect("a stub must be writable");
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = std::fs::metadata(path)
        .expect("a written stub")
        .permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(path, permissions).expect("an executable stub");
}
// llmlint: ignore-end[e2e_not_mocked]

#[test]
fn the_index_path_a_publish_reads_is_derived_from_the_crates_name() {
    // crates.io shards its sparse index by the length of the name. The rule is the
    // registry's, restated in shell, so every class of it is driven here — a wrong
    // shard reads a path that 404s, and a 404 reads as "not published yet", which
    // would re-publish a live version on every release.
    for (name, path) in [
        ("a", "1/a"),
        ("ab", "2/ab"),
        ("abc", "3/a/abc"),
        ("abcd", "ab/cd/abcd"),
        ("onevcs", "on/ev/onevcs"),
        ("onevcs-testing", "on/ev/onevcs-testing"),
        ("onevcs-usage", "on/ev/onevcs-usage"),
        // Asked in whatever case, answered in the one the index is keyed by.
        ("OneVCS", "on/ev/onevcs"),
    ] {
        Run::script("crates/onevcs/release/publish-crates.sh")
            .args(["--index-path", name])
            .output()
            .succeeded()
            .answered(path);
    }

    let workflow = std::fs::read_to_string(workspace_root().join(".github/workflows/release.yml"))
        .expect("the release workflow is readable");
    assert!(
        workflow.contains(
            "bash crates/onevcs/release/publish-crates.sh onevcs-usage onevcs-usage-report onevcs onevcs-testing"
        ),
        "the release must publish every crate through this script, in dependency order"
    );
}

#[test]
fn a_version_the_index_already_serves_is_skipped_rather_than_republished() {
    // A registry cannot be asked to withhold a version and then serve it, and a `cargo
    // publish` that ran would push this workspace to crates.io from a test. Both are
    // stubbed; the script's own decisions run unstubbed. See the note on `Registry`.
    // llmlint: ignore[e2e_not_mocked] see the note directly above.
    let registry = Registry::answering("200", INDEX_SERVING_9_9_9);

    registry
        .run()
        .arg("onevcs")
        .output()
        .succeeded()
        .printed("onevcs 9.9.9 is already on crates.io; nothing to publish.");

    assert_eq!(
        registry.asked(),
        vec!["https://index.crates.io/on/ev/onevcs"],
        "the version is looked for at the path derived from the name"
    );
    assert!(
        registry.published().is_empty(),
        "a version already live is a no-op, so a re-run after a partial failure is safe"
    );
}

#[test]
fn a_crate_the_index_knows_at_other_versions_is_published_at_this_one() {
    // The index answers for the crate, in full, and this version is simply not among
    // the records — which is what it looks like the moment before a release. The
    // decision is per record, so a `req` of `9.9.9` on some *other* version's
    // dependency cannot be read as `9.9.9` itself being live.
    //
    // The index and `cargo publish` are stubbed because neither can be asked for this
    // from a test, and a publish that ran would push this workspace to crates.io. The
    // script's own decisions run unstubbed. See the note on `Registry`.
    // llmlint: ignore[e2e_not_mocked] see the note directly above.
    let registry = Registry::answering("200", INDEX_WITHOUT_9_9_9);

    registry
        .run()
        .arg("onevcs")
        .output()
        .succeeded()
        .printed("onevcs 9.9.9 published to crates.io.");

    assert_eq!(
        registry.published(),
        vec!["publish --quiet --locked --package onevcs"]
    );
}

#[test]
fn a_version_the_index_does_not_serve_is_published_in_the_order_given() {
    // The index answers nothing for any crate, which is what it does before a
    // release: all are published, and in the order the release asks for, because
    // one names a version of another.
    //
    // A registry cannot be asked to withhold a version and then serve it, and a `cargo
    // publish` that ran would push this workspace to crates.io from a test. Both are
    // stubbed; the script's own decisions run unstubbed. See the note on `Registry`.
    // llmlint: ignore[e2e_not_mocked] see the note directly above.
    let registry = Registry::serving_nothing();

    registry
        .run()
        .args([
            "onevcs-usage",
            "onevcs-usage-report",
            "onevcs",
            "onevcs-testing",
        ])
        .output()
        .succeeded()
        // Quiet on success: one line per crate, and none of cargo's progress.
        .printed("onevcs-usage 7.7.7 published to crates.io.")
        .printed("onevcs-usage-report 6.6.6 published to crates.io.")
        .printed("onevcs 9.9.9 published to crates.io.")
        .printed("onevcs-testing 8.8.8 published to crates.io.");

    assert_eq!(
        registry.asked(),
        vec![
            "https://index.crates.io/on/ev/onevcs-usage",
            "https://index.crates.io/on/ev/onevcs-usage-report",
            "https://index.crates.io/on/ev/onevcs",
            "https://index.crates.io/on/ev/onevcs-testing",
        ]
    );
    assert_eq!(
        registry.published(),
        vec![
            "publish --quiet --locked --package onevcs-usage",
            "publish --quiet --locked --package onevcs-usage-report",
            "publish --quiet --locked --package onevcs",
            "publish --quiet --locked --package onevcs-testing",
        ],
        "the crate a sibling names is published before the sibling that names it"
    );
}

#[test]
fn a_crate_this_workspace_does_not_hold_is_refused_before_anything_is_published() {
    // A registry cannot be asked to withhold a version and then serve it, and a `cargo
    // publish` that ran would push this workspace to crates.io from a test. Both are
    // stubbed; the script's own decisions run unstubbed. See the note on `Registry`.
    // llmlint: ignore[e2e_not_mocked] see the note directly above.
    let registry = Registry::serving_nothing();

    registry
        .run()
        .arg("onevcs-imaginary")
        .output()
        .failed()
        .said("cargo names no package 'onevcs-imaginary' in this workspace")
        .said("ACTION: check the crate is a member of this workspace");

    assert!(registry.published().is_empty());
}

#[test]
fn publish_crates_called_with_nothing_to_publish_says_how_to_call_it() {
    Run::script("crates/onevcs/release/publish-crates.sh")
        .output()
        .failed()
        .said("no crate was named, so there is nothing to publish")
        .said(
            "ACTION: name every crate to publish, in dependency order: \
             'publish-crates.sh onevcs-usage onevcs-usage-report onevcs onevcs-testing'",
        );
    Run::script("crates/onevcs/release/publish-crates.sh")
        .arg("--index-path")
        .output()
        .failed()
        .said("--index-path takes exactly one crate name, and was given 0")
        .said("ACTION: run 'publish-crates.sh --index-path NAME'");
}

#[test]
fn a_name_that_is_not_a_crate_name_is_refused_before_it_reaches_cargo_or_the_index() {
    // The name becomes an argument to cargo and a segment of the index URL this
    // script reads. Cargo's grammar has no path separator, no `.` that could climb
    // out of a shard, and no leading `-` a command would read as an option, so
    // anything outside it is refused before it is either of those things.
    //
    // A registry cannot be asked to withhold a version and then serve it, and a `cargo
    // publish` that ran would push this workspace to crates.io from a test. Both are
    // stubbed; the script's own decisions run unstubbed. See the note on `Registry`.
    // llmlint: ignore[e2e_not_mocked] see the note directly above.
    let registry = Registry::serving_nothing();

    for name in ["one.cs", "onevcs\\|onevcs-testing", ".*", "one vcs", ""] {
        registry
            .run()
            .arg(name)
            .output()
            .failed()
            .said("ACTION: pass the name as it appears in its Cargo.toml [package]");
    }
    // A leading `-` is refused as an option rather than read as one.
    registry
        .run()
        .arg("-onevcs")
        .output()
        .failed()
        .said("names an option rather than a crate");

    assert!(
        registry.published().is_empty(),
        "a name nothing could resolve publishes nothing"
    );
    assert!(
        registry.asked().is_empty(),
        "and asks the registry nothing, because it never got that far"
    );
}

#[test]
fn an_index_that_will_not_answer_stops_the_release_rather_than_republishing() {
    // A registry that did not answer is not an absent version. Reading a 500 as
    // "not published yet" is what would send a live version back to crates.io on
    // every re-run of the job.
    //
    // The index and `cargo publish` are stubbed because neither can be asked for this
    // from a test, and a publish that ran would push this workspace to crates.io. The
    // script's own decisions run unstubbed. See the note on `Registry`.
    // llmlint: ignore[e2e_not_mocked] see the note directly above.
    let registry = Registry::answering("503", "");

    registry
        .run()
        .arg("onevcs")
        .output()
        .failed()
        .said("the crates.io index answered 503")
        .said("cannot say whether 9.9.9 is live")
        .said("ACTION: re-run this job once the registry answers; nothing was published");

    assert!(registry.published().is_empty());
}

#[test]
fn an_index_answering_200_with_something_else_stops_the_release_too() {
    // The other half of the same decision, and the one a status code cannot catch: a
    // proxy or a captive portal answers 200 with a page. Deciding on text found
    // anywhere in that body would read "not published yet" from an error page — and a
    // page that happened to quote the version would read the opposite. Neither is the
    // registry answering, so neither may publish.
    for body in [
        // An error page, which is what a proxy in front of the index serves.
        "<html><body>503 Backend unavailable</body></html>",
        // The page a caching proxy serves, quoting a record verbatim. Deciding on text
        // found anywhere in the body would read this as "already live" and skip the
        // publish the release exists to perform.
        r#"<html><body>cached: {"name":"onevcs","vers":"9.9.9"} (index unavailable)</body></html>"#,
        // Index-shaped but naming no crate, so nothing says which crate it answers for.
        r#"{"vers":"9.9.9"}"#,
        // Two records where one is not an object, which is a body truncated mid-write.
        "{\"name\":\"onevcs\",\"vers\":\"9.9.8\"}\n{\"name\":\"onevcs\",\"vers\"",
        // The same truncation one character later, stopping *inside* the version. It
        // opens exactly like a whole record, and reading it as one would call this
        // release `9.9` — a version the index does not hold — and publish over `9.9.9`.
        "{\"name\":\"onevcs\",\"vers\":\"9.9",
    ] {
        // The index and `cargo publish` are stubbed because neither can be asked for
        // this from a test, and a publish that ran would push this workspace to
        // crates.io. The script's own decisions run unstubbed. See the note on
        // `Registry`.
        // llmlint: ignore[e2e_not_mocked] see the note directly above.
        let registry = Registry::answering("200", body);

        registry
            .run()
            .arg("onevcs")
            .output()
            .failed()
            .said("with something that is not an index document")
            .said("ACTION: re-run this job once the registry answers; nothing was published");

        assert!(
            registry.published().is_empty(),
            "a body the script cannot read is not a version it may publish over"
        );
    }

    // And an empty 200 is the same refusal by its own name, because it is the shape a
    // truncated response takes rather than a crate the index has never heard of.
    // llmlint: ignore[e2e_not_mocked] see the note directly above.
    let empty = Registry::answering("200", "");
    empty
        .run()
        .arg("onevcs")
        .output()
        .failed()
        .said("with an empty document");
    assert!(empty.published().is_empty());
}

#[test]
fn an_index_answering_about_another_crate_stops_the_release_by_saying_so() {
    // A shard derived wrongly answers 200 with a perfectly well-formed index document —
    // for something else. Its versions say nothing about this crate's, so reading one as
    // this crate's would either skip a publish that must happen or repeat one that
    // already did. The refusal names the crate that was asked for, because that is what
    // an operator needs to tell the two apart.
    //
    // The document served here is this workspace's own sibling, and it names `onevcs` in
    // its dependencies — which is why the record's *opening* is what identifies it. The
    // two crates dev-depend on each other, so looking for the name anywhere in the line
    // would accept each one's index as the other's.
    //
    // The index and `cargo publish` are stubbed because neither can be asked for this
    // from a test, and a publish that ran would push this workspace to crates.io. The
    // script's own decisions run unstubbed. See the note on `Registry`.
    // llmlint: ignore[e2e_not_mocked] see the note directly above.
    let registry = Registry::answering(
        "200",
        concat!(
            r#"{"name":"onevcs-testing","vers":"9.9.9","#,
            r#""deps":[{"name":"onevcs","req":"^9.9.9","kind":"normal"}],"yanked":false}"#,
            "\n",
        ),
    );

    registry
        .run()
        .arg("onevcs")
        .output()
        .failed()
        .said("with a record that is not about onevcs")
        .said("ACTION: re-run this job once the registry answers for the crate that was asked for");

    assert!(
        registry.published().is_empty(),
        "a document about another crate decides nothing about this one"
    );
}

/// A real bash with `mapfile` and `readarray` taken away, which is the shell macOS
/// ships: both are bash 4 builtins and bash 3.2 has neither.
///
/// They are shadowed by exported *functions* rather than by substituting the shell,
/// because bash looks a function up before a builtin and carries an exported one
/// through the environment into the child it `exec`s — so the script under test runs
/// in an ordinary bash that answers "command not found" to exactly what bash 3.2
/// answers it to, with nothing else about the run altered.
const WITHOUT_BASH_FOUR_BUILTINS: &str = concat!(
    r#"mapfile() { echo "bash: mapfile: command not found" >&2; return 127; }; "#,
    r#"readarray() { echo "bash: readarray: command not found" >&2; return 127; }; "#,
    r#"export -f mapfile readarray; exec bash "$@""#,
);

fn without_bash_four_builtins(script: &Path, args: &[&str]) -> Reported {
    let output = Command::new("bash")
        .args(["-c", WITHOUT_BASH_FOUR_BUILTINS, "_"])
        .arg(script)
        .args(args)
        .current_dir(workspace_root())
        .output()
        .expect("bash must be available to run this repository's scripts");
    Reported::from(output)
}

#[test]
fn a_script_the_macos_legs_run_still_reports_where_the_shell_has_no_bash_four_builtins() {
    // `mapfile` is a bash 4 builtin, macOS ships bash 3.2, and a script that reaches
    // for one there aborts on that line — *before* the message it exists to print.
    // Which is how this repository's macOS job went red on a run every Linux job
    // called green. `retry-install.sh` is the script most exposed to it: the opt-in
    // macOS diagnostic in `published-smoke.yml` runs it on `macos-latest`, so that
    // shell is where a red diagnostic is read from.
    //
    // Proved by running the committed script in a shell that has neither builtin,
    // rather than by reading the script for them.
    let scratch = tempfile::tempdir().expect("a scratch directory");

    // First that the shell really is missing them — otherwise everything below is a
    // green test of nothing.
    let canary = scratch.path().join("canary.sh");
    std::fs::write(
        &canary,
        "#!/usr/bin/env bash\nset -euo pipefail\n\
         mapfile -t lines < <(printf 'one\\n')\nprintf 'read %s\\n' \"${#lines[@]}\"\n",
    )
    .expect("a canary script");
    without_bash_four_builtins(&canary, &[])
        .failed()
        .said("mapfile: command not found");

    // …then that the script's refusal reaches the operator there anyway, rather than
    // the shell's own abort standing where the argument error should be.
    let script = workspace_root().join("crates/onevcs/release/retry-install.sh");
    without_bash_four_builtins(&script, &["--budget", "ten minutes", "--", "true"])
        .failed()
        .said("--budget needs a whole number of seconds, not 'ten minutes'")
        .said("ACTION: run 'retry-install.sh");

    // …and that the loop itself runs to a verdict there, which is the path a green
    // verify leg takes: a command that installs first time, reported as one line.
    without_bash_four_builtins(
        &script,
        &[
            "--budget",
            "60",
            "--label",
            "onevcs-cli 9.9.9 from the test registry",
            "--",
            "true",
        ],
    )
    .succeeded()
    .printed("onevcs-cli 9.9.9 from the test registry: installed on attempt 1");
}

/// Every shell script this repository runs, so a construct is caught wherever one
/// is added rather than only in the file where one was found.
fn shell_scripts(under: &Path, found: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(under).expect("scripts/ is part of this repository");
    for entry in entries {
        let path = entry.expect("a readable directory entry").path();
        if path.is_dir() {
            shell_scripts(&path, found);
        } else if path.extension().is_some_and(|it| it == "sh") {
            found.push(path);
        }
    }
}

fn is_word_char(character: char) -> bool {
    character.is_alphanumeric() || matches!(character, '_' | '-' | '.')
}

fn names_word(line: &str, word: &str) -> bool {
    line.match_indices(word).any(|(at, _)| {
        !line[..at].chars().next_back().is_some_and(is_word_char)
            && !line[at + word.len()..]
                .chars()
                .next()
                .is_some_and(is_word_char)
    })
}

/// `${name^^}` and `${name,,}`, distinguished from the expansions bash 3.2 does
/// have — a case conversion is the operator immediately before the closing brace,
/// applied to a name or a subscript, which `${v%,}` and `${v//,/;}` are not.
fn converts_case(line: &str) -> bool {
    line.match_indices("${").any(|(at, _)| {
        let rest = &line[at + 2..];
        let Some(close) = rest.find('}') else {
            return false;
        };
        let inner = &rest[..close];
        let name = inner.trim_end_matches(['^', ',']);
        name.len() < inner.len()
            && name
                .chars()
                .next_back()
                .is_some_and(|it| it.is_alphanumeric() || it == '_' || it == ']')
    })
}

/// What this line reaches for that bash 3.2 has no answer to, and what to write
/// instead — the message is read by whoever added the line.
fn bash_four_only(line: &str) -> Option<&'static str> {
    for builtin in ["mapfile", "readarray"] {
        if names_word(line, builtin) {
            return Some("a bash 4 builtin — fill the array with `while IFS= read -r line; do a+=(\"$line\"); done < <(…)`");
        }
    }
    for spelling in ["declare -A", "local -A", "typeset -A"] {
        if line.contains(spelling) {
            return Some("an associative array, which is bash 4 — key a sorted `name<TAB>value` stream instead");
        }
    }
    converts_case(line).then_some(
        "`${v^^}`/`${v,,}` case conversion, which is bash 4 — use `shopt -s nocasematch` or `tr`",
    )
}

#[test]
fn no_script_reaches_for_something_the_shell_macos_ships_does_not_have() {
    // The runtime journey above proves one script on one path. This holds the whole
    // tree to the same bar, including the constructs no run would fail loudly on:
    // `${v^^}` fails at *expansion* time under bash 3.2, so what it guards silently
    // becomes nothing rather than stopping.
    //
    // A comment naming one of these is the warning, not the use, so only what bash
    // would execute is read.
    let mut scripts = Vec::new();
    shell_scripts(&workspace_root().join("scripts"), &mut scripts);
    shell_scripts(
        &workspace_root().join("crates/onevcs/release"),
        &mut scripts,
    );
    assert!(
        scripts.len() > 1,
        "the scan found no scripts, so it is asserting nothing"
    );

    let mut reached_for = Vec::new();
    for script in &scripts {
        let body = std::fs::read_to_string(script).expect("a readable script");
        for (offset, line) in body.lines().enumerate() {
            if line.trim_start().starts_with('#') {
                continue;
            }
            if let Some(what) = bash_four_only(line) {
                let relative = script.strip_prefix(workspace_root()).unwrap_or(script);
                reached_for.push(format!(
                    "{}:{}: {what}\n  {}",
                    relative.display(),
                    offset + 1,
                    line.trim()
                ));
            }
        }
    }
    assert!(
        reached_for.is_empty(),
        "macOS ships bash 3.2, where a script that reaches for one of these aborts \
         before the diagnostic it exists to print:\n{}",
        reached_for.join("\n")
    );
}

// `scripts/release-probe.sh` answers what a public registry serves for one artifact this
// repository publishes, and its three answers are the contract: a version on
// stdout, an empty stdout, and a non-zero exit carrying its reason. The middle
// one and the last one are what a consumer must never confuse — it holds
// indefinitely on "not answered" and must never read it as evidence that no
// release happened — so every journey below asserts stdout and the exit status
// together, never one of them.
//
// The registry is the boundary and is stubbed; everything the script decides —
// which URL it reads, what it recognises, what it reads out of a body, and which
// of the three answers it gives — runs for real. The real registries are driven
// by `crates/onevcs/tests/smoke/releases.rs`, which is the tier that is allowed
// to reach them.

/// One `scripts/release-probe.sh` run, spawned the way the release-target
/// contract says a probe is spawned: as a **direct subprocess with no shell
/// interposed**, from the repository root, under an environment carrying only
/// `PATH` and `HOME` and no credential of any kind.
///
/// `Run` above runs a script through `bash`, which is right for the wrappers CI
/// invokes that way. This one is not invoked that way by anybody, so running it
/// through a shell here would leave its executable bit and its shebang — the two
/// things that make a direct spawn work at all — asserted by nothing.
struct ProbeRun {
    registry: tempfile::TempDir,
    home: tempfile::TempDir,
    /// A checkout of this repository's probe carrying a declaration of its own,
    /// where a journey is about what the script does with one. `None` runs the
    /// real checkout, which is the declaration this repository actually has.
    checkout: Option<tempfile::TempDir>,
    /// Whether anything on this run's `PATH` records the URLs the script read, so
    /// that [`Self::asked`] is an answer rather than an empty file. A run with no
    /// registry of its own records nothing, and asserting "nothing was asked" of it
    /// would assert nothing at all.
    records_urls: bool,
}

impl ProbeRun {
    /// A probe whose registry answers `status` to whatever URL is asked of it,
    /// serving `body` with it.
    ///
    /// The registry is the boundary rather than a step of the script: it is a
    /// public service on the other side of the network, and this tier is offline
    /// and credential-free by rule, which is why `just check` needs neither. The
    /// real crates.io, PyPI, and npm registry are driven by
    /// `tests/smoke/releases.rs`, the tier that is allowed to reach them.
    /// Everything the script decides runs for real here.
    fn answering(status: &str, body: &str) -> Self {
        let registry = tempfile::tempdir().expect("a temporary directory for the stub registry");
        let served = registry.path().join("served");
        // Through a file rather than into the stub's text: a registry document is
        // JSON with quoting of its own, and one embedded in a shell string would be
        // a body this suite escaped rather than the one a registry sends.
        std::fs::write(&served, body).expect("a body the stub registry can serve");
        // The registry is the boundary: a public service across the network, and
        // this tier is offline and credential-free by rule — which is what lets
        // `just check` need neither. tests/smoke/releases.rs drives the real three.
        // llmlint: ignore[e2e_not_mocked] see the note directly above.
        write_stub(
            &registry.path().join("curl"),
            &format!(
                "#!/usr/bin/env bash\n\
                 set -eu\n\
                 printf '%s\\n' \"$@\" >>\"{arguments}\"\n\
                 env >>\"{environment}\"\n\
                 for arg in \"$@\"; do\n\
                 \x20 case \"$arg\" in https://*) printf '%s\\n' \"$arg\" >>\"{asked}\" ;; esac\n\
                 done\n\
                 cat \"{served}\"\n\
                 printf '\\n%s' {status:?}\n",
                arguments = registry.path().join("arguments").display(),
                environment = registry.path().join("environment").display(),
                asked = registry.path().join("asked").display(),
                served = served.display(),
            ),
        );
        Self {
            registry,
            home: tempfile::tempdir().expect("a temporary HOME"),
            checkout: None,
            records_urls: true,
        }
    }

    /// A probe with **nothing standing in for a registry at all** — not a stub, not
    /// a tripwire, nothing on `PATH` but the real tools the script runs.
    ///
    /// For the answers the script settles *before* it reaches a registry, which is
    /// what most of the journeys below are about. Those need no registry, and the
    /// refusal they assert is its own proof that none was read: `fetch` is reached
    /// only after the declaration has matched, so a run that says an identifier is
    /// not declared cannot have asked anybody about it. The answers that need a
    /// registry to have answered are `tests/smoke/releases.rs`, against the real
    /// three.
    ///
    /// It still needs a real `curl` and `grep` on `PATH`, because the script names
    /// its missing tool before it reads anything — which is the one thing this
    /// spelling cannot cover, and what `answering` is still there for.
    fn without_a_registry() -> Self {
        Self {
            registry: tempfile::tempdir().expect("a temporary directory for an empty PATH entry"),
            home: tempfile::tempdir().expect("a temporary HOME"),
            checkout: None,
            records_urls: false,
        }
    }

    /// The same probe, run out of a checkout carrying `declaration` as its
    /// `release-targets.toml` — or, for `None`, carrying none at all.
    ///
    /// That file is the one declaration and the script resolves it from its own
    /// location, so giving it another checkout is the only way a journey can ask
    /// what it does with a declaration this repository would never commit. The
    /// script is symlinked rather than copied, because what is under test is this
    /// repository's probe and a copy would be a second one to drift. Every journey
    /// that reaches for one is about a refusal the script makes before any registry
    /// is read, so it runs [`Self::without_a_registry`] and nothing stands in for
    /// one.
    fn declaring(declaration: Option<&str>) -> Self {
        let checkout = tempfile::tempdir().expect("a temporary checkout");
        std::fs::create_dir(checkout.path().join("scripts")).expect("a scripts directory");
        std::os::unix::fs::symlink(
            workspace_root().join("scripts/release-probe.sh"),
            checkout.path().join("scripts/release-probe.sh"),
        )
        .expect("this repository's own probe, in another checkout");
        if let Some(declaration) = declaration {
            std::fs::write(checkout.path().join("release-targets.toml"), declaration)
                .expect("a declaration the probe will read");
        }
        Self {
            checkout: Some(checkout),
            ..Self::without_a_registry()
        }
    }

    /// The probe this run drives: this repository's, however it is reached.
    fn script(&self) -> PathBuf {
        match &self.checkout {
            Some(checkout) => checkout.path().join("scripts/release-probe.sh"),
            None => workspace_root().join("scripts/release-probe.sh"),
        }
    }

    /// A registry that never answered at all — the shape a network failure or a
    /// timeout wears, which is the one that must not read as "no release".
    fn unreachable() -> Self {
        let probe = Self::answering("000", "");
        // A network that fails is not one this suite can arrange, and the offline
        // tier may not reach one to try. What is under test is which of the three
        // answers the script gives when its one request comes back with nothing.
        // llmlint: ignore[e2e_not_mocked] see the note directly above.
        write_stub(
            &probe.registry.path().join("curl"),
            "#!/usr/bin/env bash\nset -eu\necho 'curl: (28) Operation timed out' >&2\nexit 28\n",
        );
        probe
    }

    fn ask(&self, identifier: &str) -> Reported {
        self.spawn(&[identifier])
    }

    /// The probe, run directly with whatever argv a journey means to give it. The
    /// stub registry goes ahead of an inherited `PATH` rather than replacing it:
    /// what is under test is which registry the probe reads, not whether a shell
    /// can find its own tools.
    fn spawn(&self, arguments: &[&str]) -> Reported {
        let mut path = std::ffi::OsString::from(self.registry.path());
        path.push(":");
        path.push(std::env::var_os("PATH").unwrap_or_default());
        let mut command = Command::new(self.script());
        command
            .args(arguments)
            .current_dir(workspace_root())
            .env_clear()
            .env("PATH", path)
            .env("HOME", self.home.path());
        Reported::from(
            command
                .output()
                .expect("scripts/release-probe.sh must be executable to be spawned directly"),
        )
    }

    /// Every URL the probe read, so a journey can assert that one it refused to
    /// answer for was never asked about.
    fn asked(&self) -> Vec<String> {
        assert!(
            self.records_urls,
            "this run has no registry of its own and records nothing, so asking what it read \
             would answer an empty list whatever the script did"
        );
        read_lines(&self.registry.path().join("asked"))
    }

    fn arguments(&self) -> Vec<String> {
        read_lines(&self.registry.path().join("arguments"))
    }

    /// The names of the variables the probe passed on to the registry read.
    fn environment_names(&self) -> Vec<String> {
        read_lines(&self.registry.path().join("environment"))
            .iter()
            .filter_map(|line| line.split_once('=').map(|(name, _)| name.to_owned()))
            .collect()
    }
}

/// Where a tool this host has is installed, so a journey can hand the probe a
/// `PATH` carrying some of what it runs and not the rest.
fn tool_path(name: &str) -> PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").expect("this suite runs with a PATH"))
        .map(|directory| directory.join(name))
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| panic!("{name} must be on PATH to run this repository's scripts"))
}

/// crates.io's crate document, whose `max_stable_version` is the version the
/// registry serves — what `cargo add` resolves, with yanked versions and
/// prereleases already excluded by the registry itself.
const CRATE_SERVING_9_9_9: &str = concat!(
    r#"{"crate":{"id":"onevcs","name":"onevcs","versions":[3097072,3082388],"#,
    r#""max_version":"9.9.9","newest_version":"9.9.9","max_stable_version":"9.9.9"},"#,
    r#""versions":[]}"#,
);

/// The PyPI project document, whose `info.version` is the release `pip install`
/// resolves — carrying the two keys that *end* in the one being read, which is
/// what the match is anchored against.
const PYPI_SERVING_9_9_9: &str = concat!(
    r#"{"info":{"name":"onevcs-cli","requires_python":">=3.9","summary":"a CLI",""#,
    r#"version":"9.9.9","yanked":false},"urls":[{"filename":"onevcs_cli-9.9.9.whl","#,
    r#""python_version":"py3","requires_python":">=3.9"}]}"#,
);

/// npm's `latest` dist-tag document — the version `npm install` resolves — with
/// the registry's own `_npmVersion` beside it for the same reason.
const NPM_SERVING_9_9_9: &str = concat!(
    r#"{"name":"onevcs-cli","dist":{"shasum":"9bb7d5a8"},"_npmVersion":"10.9.8","#,
    r#""_nodeVersion":"22.23.2","_id":"onevcs-cli@9.9.9","version":"9.9.9"}"#,
);

/// The three declared targets that reach a registry read, each with the document
/// its own registry serves and the URL the probe has to have read to get it.
const SERVING_9_9_9: [(&str, &str, &str); 3] = [
    (
        "crate:onevcs",
        CRATE_SERVING_9_9_9,
        "https://crates.io/api/v1/crates/onevcs",
    ),
    (
        "pypi:onevcs-cli",
        PYPI_SERVING_9_9_9,
        "https://pypi.org/pypi/onevcs-cli/json",
    ),
    (
        "npm:onevcs-cli",
        NPM_SERVING_9_9_9,
        "https://registry.npmjs.org/onevcs-cli/latest",
    ),
];

#[test]
fn a_probe_answers_the_version_its_own_registry_serves() {
    // One line on stdout and exit 0 is the answer "this is what is released now",
    // and each registry states it in a document of its own shape. The URL is
    // asserted with it: a probe that answered the right version having read some
    // other artifact's document would be indistinguishable here otherwise.
    for (identifier, body, url) in SERVING_9_9_9 {
        let probe = ProbeRun::answering("200", body);
        probe.ask(identifier).succeeded().answered("9.9.9");
        assert_eq!(
            probe.asked(),
            [url],
            "{identifier} read a URL that is not the one its registry serves it at"
        );
    }
}

#[test]
fn a_registry_with_no_release_answers_nothing_at_all_rather_than_a_version() {
    // 404 is the one answer that means "there is no release of this yet", and the
    // way the probe says so is an empty stdout with exit 0 — never a version, and
    // never the failure that would make a consumer hold for ever.
    for (identifier, _, _) in SERVING_9_9_9 {
        let answered = ProbeRun::answering("404", r#"{"error":"Not found"}"#).ask(identifier);
        answered.succeeded().answered("");
        assert!(
            answered.stdout.is_empty(),
            "{identifier}: no release yet is an empty stdout, not {:?}",
            answered.stdout
        );
    }
}

#[test]
fn a_crate_serving_no_stable_version_is_no_release_rather_than_a_guess() {
    // crates.io keeps a crate whose every version is yanked, and says so by
    // answering 200 with a null `max_stable_version`: nothing is served, which is
    // the same answer as nothing published — and it is the registry stating it,
    // which is the only thing "no release" is ever read out of.
    ProbeRun::answering(
        "200",
        r#"{"crate":{"name":"onevcs","max_version":"9.9.9","max_stable_version":null}}"#,
    )
    .ask("crate:onevcs")
    .succeeded()
    .answered("");
}

#[test]
fn a_registry_that_did_not_answer_is_not_answered_rather_than_empty() {
    // The distinction the whole probe exists for. A registry that is down, rate
    // limiting, or serving something that is not its own document has said nothing
    // about whether a release happened, so each of these exits non-zero with the
    // reason on stderr — collapsing any of them into the empty answer above is what
    // would report an unreleased change as released.
    let unreadable: [(&str, &str, &str, &str); 8] = [
        ("crate:onevcs", "500", "", "answered 500"),
        (
            "crate:onevcs",
            "200",
            r#"{"crate":{"name":"onevcs"}}"#,
            "no readable max_stable_version",
        ),
        (
            "pypi:onevcs-cli",
            "200",
            r#"{"info":{"name":"onevcs-cli"}}"#,
            "without one readable version",
        ),
        ("npm:onevcs-cli", "429", "", "answered 429"),
        (
            "npm:onevcs-cli",
            "200",
            r#"{"version":"1.0.0","dist":{"version":"2.0.0"}}"#,
            "without one readable version",
        ),
        (
            "crate:onevcs",
            "200",
            concat!(
                r#"{"crate":{"name":"onevcs","max_stable_version":"1.0.0"},"#,
                r#""mirror":{"max_stable_version":"2.0.0"}}"#,
            ),
            "more than one max_stable_version",
        ),
        // Not a status at all, which is what a `curl` that answered something
        // other than a request looks like from here.
        (
            "crate:onevcs",
            "not-a-status",
            "",
            "rather than an HTTP status",
        ),
        ("pypi:onevcs-cli", "503", "", "answered 503"),
    ];
    for (identifier, status, body, reason) in unreadable {
        let answered = ProbeRun::answering(status, body).ask(identifier);
        answered.failed().said(reason).said("ACTION:").answered("");
    }

    // And the shape a network failure or a timeout wears, where no status came
    // back at all.
    ProbeRun::unreachable()
        .ask("crate:onevcs")
        .failed()
        .said("curl exited 28")
        .answered("");
}

#[test]
fn a_body_answering_something_that_is_not_a_version_is_not_answered() {
    // What reaches stdout is read by a consumer as a released version, so it is
    // held closed on the way out too: a 200 carrying a string that is not a version
    // is a registry this script cannot read, not a release called "latest".
    ProbeRun::answering("200", r#"{"info":{"version":"latest"}}"#)
        .ask("pypi:onevcs-cli")
        .failed()
        .said("which is not a version")
        .answered("");
}

#[test]
fn an_identifier_this_repository_does_not_declare_is_not_answered_and_asks_nothing() {
    // An identifier the probe does not recognise is the case that must give the
    // *first* answer rather than the second: this repository publishing nothing
    // under that name says nothing about whether a release happened. It is also
    // settled before any registry is read — a probe that asked crates.io about
    // `serde` would answer a version for an artifact this repository does not
    // publish.
    for identifier in [
        "crate:serde",
        "npm:left-pad",
        "pypi:onevcs",
        "onevcs-cli",
        "cargo:onevcs",
        "--help",
    ] {
        let probe = ProbeRun::answering("200", CRATE_SERVING_9_9_9);
        probe
            .ask(identifier)
            .failed()
            .said("is not a release target this repository declares")
            .said("crate:onevcs")
            .answered("");
        assert!(
            probe.asked().is_empty(),
            "{identifier} is not declared, and no registry should have been read for it: {:?}",
            probe.asked()
        );
    }
}

#[test]
fn a_probe_takes_exactly_one_identifier() {
    // Two identifiers is not two questions: the answer is one line, so a run that
    // took both would have to drop one of them silently.
    let probe = ProbeRun::answering("200", CRATE_SERVING_9_9_9);
    for arguments in [vec![], vec!["crate:onevcs", "pypi:onevcs-cli"]] {
        probe
            .spawn(&arguments)
            .failed()
            .said("takes exactly one registry-qualified identifier")
            .answered("");
    }
    assert!(
        probe.asked().is_empty(),
        "an invocation the probe refused should have read no registry: {:?}",
        probe.asked()
    );
}

#[test]
fn a_probe_reads_no_variable_beyond_a_search_path_and_a_home() {
    // What it is spawned with is all it may have: no credential, and no variable
    // the caller happened to be holding. This drives it with exactly that
    // environment — every journey here does — and then asserts what it passed on to
    // the one thing it runs, which is where a variable it had picked up would show.
    let probe = ProbeRun::answering("200", CRATE_SERVING_9_9_9);
    probe.ask("crate:onevcs").succeeded().answered("9.9.9");

    let mut unexpected: Vec<String> = probe
        .environment_names()
        .into_iter()
        // The four bash sets for any child of any script: none is something the
        // probe read or chose to pass on.
        .filter(|name| {
            !matches!(
                name.as_str(),
                "PATH" | "HOME" | "PWD" | "OLDPWD" | "SHLVL" | "_"
            )
        })
        .collect();
    unexpected.sort();
    unexpected.dedup();
    assert!(
        unexpected.is_empty(),
        "the probe passed variables it was never given to the registry read: {unexpected:?}"
    );

    // `-q` first, which is the only position curl honours it in: a `~/.curlrc` is
    // the caller's configuration, and a probe that read one would answer whatever
    // the host's config file made it answer.
    assert_eq!(
        probe.arguments().first().map(String::as_str),
        Some("-q"),
        "the registry read must disable curl's own config file, and only a leading \
         -q does: {:?}",
        probe.arguments()
    );

    // And the bound it answers inside, which is the request's: the contract allows
    // sixty seconds, and nothing here retries.
    let arguments = probe.arguments();
    let bound = arguments
        .iter()
        .position(|argument| argument == "--max-time")
        .and_then(|at| arguments.get(at + 1))
        .and_then(|seconds| seconds.parse::<u64>().ok())
        .expect("the registry read is bounded by --max-time");
    assert!(
        bound < 60,
        "a probe answers well inside sixty seconds, and this one bounds its one \
         request at {bound}"
    );
}

#[test]
fn a_probe_without_the_tools_it_runs_names_the_one_that_is_missing() {
    // A host that cannot make the request has not answered, and the only useful
    // thing it can be told is which tool it is short of — a probe that instead
    // failed somewhere inside a pipeline would report a shell diagnostic as a
    // release fact.
    // A `PATH` carrying everything the script needs except one — `bash` always
    // among them, because the shebang resolves through this `PATH` too and a run
    // that could not start would prove nothing about what the script says. Each
    // tool it runs is missed on its own, because which one is missing is the whole
    // of what the message is worth.
    let home = tempfile::tempdir().expect("a temporary HOME");
    for (missing, present) in [("curl", "grep"), ("grep", "curl")] {
        let partial = tempfile::tempdir().expect("a PATH missing one tool");
        for tool in ["bash", present] {
            std::os::unix::fs::symlink(tool_path(tool), partial.path().join(tool))
                .expect("a tool the probe may have");
        }
        let output = Command::new(workspace_root().join("scripts/release-probe.sh"))
            .arg("crate:onevcs")
            .current_dir(workspace_root())
            .env_clear()
            .env("PATH", partial.path())
            .env("HOME", home.path())
            .output()
            .expect("scripts/release-probe.sh must be executable to be spawned directly");
        Reported::from(output)
            .failed()
            .said(&format!("{missing} is not on PATH"))
            .said("ACTION:")
            .answered("");
    }
}

#[test]
fn a_declaration_this_repository_would_not_commit_stops_the_probe_rather_than_being_read_loosely() {
    // `release-targets.toml` is the one declaration, and every answer is about
    // something a `[[target]]` in it names — so a probe that read a broken one would
    // answer about a target whose spelling nothing had held to anything. Each of
    // these is a checkout carrying such a file, which is the only way one reaches
    // the script.
    let unusable = [
        (target("cargo:onevcs"), "which names no registry"),
        // A name that is not a name is a path segment of a registry URL, so it is
        // refused here rather than asked about somewhere else.
        (
            target("npm:../elsewhere"),
            "whose name is not one a registry serves",
        ),
        (target("crate:"), "whose name is not one a registry serves"),
        (
            "schema_version = 1\n\n[[target]]\nid = crate:onevcs\n".to_owned(),
            "which is not a quoted string",
        ),
        (
            "# nothing but a comment\n\nschema_version = 1\n".to_owned(),
            "declares no release target at all",
        ),
        // A retired artifact is named by the document and is not a target, so a
        // probe reading one as a target would answer about something this
        // repository has stopped publishing.
        (
            "schema_version = 1\n\n[[retired]]\nid = \"crate:onevcs\"\n\
             why = \"Not published any more.\"\n"
                .to_owned(),
            "declares no release target at all",
        ),
    ];
    for (declaration, reason) in &unusable {
        // Nothing stands in for a registry here, and none is needed: each of these
        // reasons is one the script can only reach while reading the declaration,
        // which it does before it fetches anything. Getting it back *is* the
        // assertion that nothing was asked.
        ProbeRun::declaring(Some(declaration))
            .ask("crate:onevcs")
            .failed()
            .said(reason)
            .said("ACTION:")
            .answered("");
    }

    // And a checkout with no declaration at all, which declares nothing rather
    // than declaring everything.
    ProbeRun::declaring(None)
        .ask("crate:onevcs")
        .failed()
        .said("is missing or unreadable, so nothing is declared")
        .answered("");
}

/// One `[[target]]` table, as a document on its own: the shape the schema fixes,
/// with `id` the one field a journey here varies.
fn target(id: &str) -> String {
    format!(
        "schema_version = 1\n\n[[target]]\nid = \"{id}\"\nname = \"crate\"\n\
         what = \"What a dependent gets.\"\npublished_by = \"release.yml, the publish job.\"\n"
    )
}

#[test]
fn a_covered_identifier_is_not_a_target_the_probe_answers_for() {
    // The distinction `covers` exists to draw, from the probe's side: the five
    // per-platform npm packages are shipped by the launcher's release and nothing
    // waits on one by name, so asking about one is the first answer — not answered.
    // The reason it answers with is the proof it never went to a registry, because
    // the script cannot reach that sentence after a fetch. That npm really serves
    // those packages, so a probe reading every `id` would answer a version for one,
    // is held next door in tests/smoke/releases.rs against npm itself.
    let declaration = "schema_version = 1\n\n\
        [[target]]\n\
        id = \"npm:onevcs-cli\"\n\
        name = \"npm\"\n\
        what = \"The launcher.\"\n\
        published_by = \"release.yml, the publish-npm job.\"\n\
        covers = [\n\
        \x20   \"npm:onevcs-cli-linux-x64\",\n\
        \x20   \"npm:onevcs-cli-win32-x64\",\n\
        ]\n";
    ProbeRun::declaring(Some(declaration))
        .ask("npm:onevcs-cli-linux-x64")
        .failed()
        .said("is not a release target this repository declares")
        .said("npm:onevcs-cli")
        .answered("");
}

#[test]
fn nothing_this_repositorys_own_document_merely_covers_is_answered_for() {
    // The same distinction over the declaration this repository actually commits,
    // through the script that actually reads it. It is the refusal half only: that
    // every `[[target]]` id *is* answered, and that a covered one is refused even
    // where npm would have answered, is `tests/smoke/releases.rs`, against the real
    // registries — the only place that claim can be made honestly.
    let declared = onevcs::read_release_declaration(&workspace_root().join("release-targets.toml"))
        .expect("this repository's own declaration");
    let covered: Vec<String> = declared
        .targets
        .iter()
        .flat_map(|target| target.covers.iter())
        .map(ToString::to_string)
        .collect();
    assert!(
        !covered.is_empty(),
        "this repository's declaration covers nothing, so this journey would drive nothing"
    );
    for identifier in covered {
        ProbeRun::without_a_registry()
            .ask(&identifier)
            .failed()
            .said("is not a release target this repository declares")
            .answered("");
    }
}

/// The one title every reporter journey below files under, so a journey can plant an issue
/// that matches it exactly and one that only looks like it.
const FAILURE_TITLE: &str = "Published smoke is failing";

/// The red run a filed issue has to point back at: whatever else goes wrong while
/// reporting, the finding must stay findable.
const FAILING_RUN_URL: &str = "https://github.invalid/o/r/actions/runs/1";

/// `report-workflow-failure.sh` with a `gh` that records what it was asked to do
/// rather than filing anything.
///
/// `gh` is this script's boundary and it cannot be the real one here: the real one
/// files issues into this repository, so a journey that crossed it would open an
/// issue every time the suite ran. The stub is driven as the real thing — the
/// script runs as a subprocess, and what is asserted is the argv it actually
/// invoked together with what it told its reader — which is as close as a check
/// gets without making the repository the fixture.
struct Reporter {
    dir: tempfile::TempDir,
}

impl Reporter {
    /// A `gh` whose `issue list` answers with `listed` — the `number<TAB>title`
    /// lines the reporter's own `--jq` program renders — and whose writes succeed,
    /// answering with the URL the real one answers with.
    fn finding(listed: &str) -> Self {
        Self::new(listed, "", false)
    }

    /// A `gh` that writes `error` and exits 1: on the write it is asked for, and
    /// on `issue list` too when `from_the_start`.
    fn failing_with(listed: &str, error: &str, from_the_start: bool) -> Self {
        Self::new(listed, error, from_the_start)
    }

    fn new(listed: &str, error: &str, list_fails: bool) -> Self {
        let dir = tempfile::tempdir().expect("a temporary directory for the stubs");
        let calls = dir.path().join("calls");
        // The listing goes through a file rather than into the stub's text: it is
        // one issue per *line*, and a line embedded in a shell string cannot carry
        // the newline that separates two of them.
        let served = dir.path().join("listed");
        std::fs::write(&served, listed).expect("the issues the stub lists");
        // llmlint: ignore[e2e_not_mocked] see the note directly above this struct.
        write_stub(
            &dir.path().join("gh"),
            &format!(
                "#!/usr/bin/env bash\n\
                 set -eu\n\
                 printf '%s\\n' \"$*\" >>\"{calls}\"\n\
                 if [ \"${{1:-}}\" = \"issue\" ] && [ \"${{2:-}}\" = \"list\" ] \
                 && [ -z \"{list_fails}\" ]; then\n\
                 \x20 cat \"{served}\"\n\
                 \x20 exit 0\n\
                 fi\n\
                 if [ -n {error:?} ]; then\n\
                 \x20 printf '%s\\n' {error:?} >&2\n\
                 \x20 exit 1\n\
                 fi\n\
                 case \"${{2:-}}\" in\n\
                 \x20 create) printf '%s\\n' \"{created}\" ;;\n\
                 \x20 comment) printf '%s\\n' \"{commented}${{3}}\" ;;\n\
                 esac\n",
                calls = calls.display(),
                served = served.display(),
                list_fails = if list_fails { "yes" } else { "" },
                created = ISSUE_OPENED,
                commented = COMMENT_ON,
            ),
        );
        Self { dir }
    }

    /// The reporter as its workflow step calls it: the three inputs it requires,
    /// and the run URL that step passes.
    fn run(&self) -> Run {
        Run::script("scripts/report-workflow-failure.sh")
            .path_prefix(self.dir.path())
            .env("REPO", "nickderobertis/onevcs")
            .env("TITLE", FAILURE_TITLE)
            .env("BODY", "the published smoke failed")
            .env("RUN_URL", FAILING_RUN_URL)
    }

    /// Every `gh` invocation, one argv per line — a body with a blank line in it
    /// therefore spans several, which is why the assertions match line prefixes
    /// and search the whole list for the run URL.
    fn asked(&self) -> Vec<String> {
        read_lines(&self.dir.path().join("calls"))
    }

    /// How many `gh` calls began with `verb`, e.g. `issue create`.
    fn calls_to(&self, verb: &str) -> usize {
        self.asked()
            .iter()
            .filter(|line| line.starts_with(&format!("{verb} ")))
            .count()
    }
}

/// What the stubbed `gh` answers a successful `issue create` with, the way the
/// real one does: the URL it wrote to.
const ISSUE_OPENED: &str = "https://github.invalid/o/r/issues/7";

/// The same for a comment, with the issue number it was addressed at appended, so
/// a journey can tell which issue was commented on from the answer alone.
const COMMENT_ON: &str = "https://github.invalid/o/r/issues/";

#[test]
fn a_failure_with_no_open_issue_opens_one_pointing_at_the_run() {
    // Nothing open: the first failure has to file, and it has to file something a
    // reader can act on — the title the thread is found by again, and the run.
    let reporter = Reporter::finding("");
    reporter
        .run()
        .output()
        .succeeded()
        .printed("opened a new issue")
        .printed(ISSUE_OPENED);

    assert_eq!(
        reporter.calls_to("issue create"),
        1,
        "one failure files one issue: {:?}",
        reporter.asked()
    );
    assert_eq!(
        reporter.calls_to("issue comment"),
        0,
        "there was nothing open to comment on: {:?}",
        reporter.asked()
    );
    let asked = reporter.asked();
    assert!(
        asked.iter().any(|line| line.contains(FAILURE_TITLE)),
        "the issue must be filed under the title the next failure finds it by: {asked:?}"
    );
    assert!(
        asked.iter().any(|line| line.contains(FAILING_RUN_URL)),
        "an issue nobody can trace back to the red run reports nothing: {asked:?}"
    );
}

#[test]
fn a_further_failure_comments_on_the_issue_the_first_one_opened() {
    // The whole point of the thread: a bad release followed by a bad fix is one
    // issue somebody reads, not a pile of them nobody does.
    let reporter = Reporter::finding(&format!("41\t{FAILURE_TITLE}\n"));
    reporter
        .run()
        .output()
        .succeeded()
        .printed("commented on #41")
        .printed(&format!("{COMMENT_ON}41"));

    assert_eq!(
        reporter.calls_to("issue create"),
        0,
        "an open issue must not be joined by a second one: {:?}",
        reporter.asked()
    );
    let asked = reporter.asked();
    assert!(
        asked
            .iter()
            .any(|line| line.starts_with("issue comment 41 ")),
        "the comment must be addressed at the open issue: {asked:?}"
    );
    assert!(
        asked.iter().any(|line| line.contains(FAILING_RUN_URL)),
        "each comment names its own run, or the thread cannot be read: {asked:?}"
    );
}

#[test]
fn an_issue_that_merely_resembles_this_one_is_not_commented_on() {
    // `--search "<title> in:title"` is fuzzy, so it answers with issues whose
    // titles merely resemble this one. Commenting a publication failure onto
    // somebody else's issue is worse than opening a second, so a near miss files.
    let reporter = Reporter::finding(&format!("41\t{FAILURE_TITLE} (macOS)\n"));
    reporter.run().output().succeeded().printed("opened a new");

    assert_eq!(
        reporter.calls_to("issue comment"),
        0,
        "an issue that is not this one must not be commented on: {:?}",
        reporter.asked()
    );
    assert_eq!(
        reporter.calls_to("issue create"),
        1,
        "a near miss is not the thread, so the failure still has to be filed: {:?}",
        reporter.asked()
    );
}

#[test]
fn an_issue_id_that_is_not_a_number_is_refused_rather_than_addressed() {
    // An id that is not an issue number means `gh issue list` no longer answers
    // what this reads, and addressing a comment at it would be a request against
    // whatever it happens to name.
    let reporter = Reporter::finding(&format!("not-a-number\t{FAILURE_TITLE}\n"));
    reporter
        .run()
        .output()
        .failed()
        .said("is not a number")
        .said("ACTION:");

    assert_eq!(
        reporter.calls_to("issue comment") + reporter.calls_to("issue create"),
        0,
        "an answer this cannot read must stop it before it writes anything: {:?}",
        reporter.asked()
    );
}

#[test]
fn a_reporter_missing_an_input_names_it_rather_than_filing_an_empty_issue() {
    // The caller is a workflow step, so the one useful thing to say is which
    // variable that step failed to give it.
    for missing in ["REPO", "TITLE", "BODY"] {
        let reporter = Reporter::finding("");
        reporter
            .run()
            .env(missing, "")
            .output()
            .failed()
            .said(missing)
            .said("ACTION:");
        assert!(
            reporter.asked().is_empty(),
            "a refused run must not reach gh at all: {:?}",
            reporter.asked()
        );
    }
}

#[test]
fn a_gh_that_will_not_answer_names_the_call_that_failed_and_what_to_do_about_it() {
    // This is the path the reporter exists to survive being on: it runs only when
    // something is already broken, so a `gh` failure it swallowed would take a real
    // finding down with it. Authentication, permissions and a rejected query are
    // three different problems with three different next actions.
    // (what gh writes, whether `issue list` fails too, whether an issue is open,
    // what the reporter must say about it)
    let cases: [(&str, bool, bool, &[&str]); 6] = [
        (
            "gh: To get started with GitHub CLI, please run: gh auth login",
            true,
            false,
            &["looking for an open issue", "gh auth login", "GH_TOKEN"],
        ),
        (
            "HTTP 403: Resource not accessible by integration",
            true,
            false,
            &["HTTP 403", "issues: write"],
        ),
        ("HTTP 404: Not Found", true, false, &["HTTP 404", "$REPO"]),
        (
            "HTTP 422: Validation Failed",
            true,
            false,
            &["HTTP 422", "$TITLE"],
        ),
        // An answer nobody predicted still gets what gh said and something to try.
        (
            "something nobody predicted",
            false,
            false,
            &["opening an issue", "something nobody predicted", "ACTION:"],
        ),
        // And the comment branch fails its own way, naming the issue it was on.
        (
            "HTTP 500: Server Error",
            false,
            true,
            &["commenting on #41", "ACTION:"],
        ),
    ];

    for (error, from_the_start, one_is_open, expected) in cases {
        let listed = if one_is_open {
            format!("41\t{FAILURE_TITLE}\n")
        } else {
            String::new()
        };
        let reporter = Reporter::failing_with(&listed, error, from_the_start);
        let reported = reporter.run().output();
        let reported = reported.failed();
        for fragment in expected {
            reported.said(fragment);
        }
        // Whatever went wrong while reporting, the failure being reported is not
        // lost — the reader is pointed at the red run itself.
        reported.said(FAILING_RUN_URL);
    }
}

// --- scripts/screenshots-normalize.awk ---------------------------------------

/// One raw capture, normalized the way `scripts/screenshots-capture.sh` normalizes
/// one: every file of the capture handed to a SINGLE `awk` invocation, in the order
/// the shell's glob hands them over, because the placeholder map is shared across
/// them.
struct Capture {
    dir: tempfile::TempDir,
}

impl Capture {
    /// `files` is `(name, raw text)`, named the way the capture names them —
    /// `hero-*` for the transcript the animated hero is rendered from, everything
    /// else for a gated scene.
    fn of(files: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().expect("a temporary directory for the capture");
        for (name, text) in files {
            std::fs::write(dir.path().join(format!("{name}.txt")), text).expect("a raw scene");
        }
        Self { dir }
    }

    /// What the normalizer wrote, per scene. `root` stands in for the scratch host
    /// the capture was driven against, exactly as the capture passes its own.
    fn normalized(&self, root: &str) -> std::collections::BTreeMap<String, String> {
        self.run(&["-v".into(), format!("root={root}")]).succeeded();

        let mut written = std::collections::BTreeMap::new();
        for entry in std::fs::read_dir(self.dir.path()).expect("the capture directory") {
            let path = entry.expect("a readable directory entry").path();
            let Some(name) = path.file_name().and_then(|it| it.to_str()) else {
                continue;
            };
            let Some(scene) = name.strip_suffix(".txt.norm") else {
                continue;
            };
            let text = std::fs::read_to_string(&path).expect("a normalized scene");
            written.insert(scene.to_owned(), text);
        }
        assert!(!written.is_empty(), "the normalizer wrote no scene at all");
        written
    }

    fn run(&self, options: &[String]) -> Reported {
        let mut raw: Vec<PathBuf> = std::fs::read_dir(self.dir.path())
            .expect("the capture directory")
            .map(|entry| entry.expect("a readable directory entry").path())
            .filter(|path| path.extension().is_some_and(|it| it == "txt"))
            .collect();
        raw.sort(); // the glob order `screenshots-capture.sh` passes them in

        let output = Command::new("awk")
            .arg("-f")
            .arg(workspace_root().join("scripts/screenshots-normalize.awk"))
            .args(options)
            .args(&raw)
            .output()
            .expect("awk must be available: the capture's normalizer is written in it");
        Reported::from(output)
    }
}

/// The hero transcript, with `spacing` deciding which envelopes share a millisecond.
///
/// A real one is a run of `onevcs events --follow` draining the stream a publication
/// writes, and `ids::timestamp` writes milliseconds — so whether two of its
/// envelopes carry one timestamp string or two is decided by how fast the machine
/// ran, and by nothing else.
fn transcript(spacing: [&str; 3]) -> String {
    spacing
        .iter()
        .enumerate()
        .map(|(index, at)| {
            format!(
                "{{\"v\":1,\"ts\":\"2026-03-02T11:04:07.{at}Z\",\
                 \"stream\":\"s-8f21a0c41d55\",\"seq\":{},\"source\":\"vcs\",\
                 \"payload\":{{\"elapsed\":0.0031}}}}\n",
                index + 1
            )
        })
        .collect()
}

/// `onevcs pool status`, whose "last maintained" line is the one *scene* line in the
/// whole capture carrying a reading of the clock.
fn pool_status(maintained_at: &str) -> String {
    format!(
        "identity: github.com/acme-corp/widgets\n\
         pool: 2 (slots: 2 created, 1 idle, 1 in use, 0 maintaining)\n\
         slot 1: in use by s-8f21a0c41d55\n  \
           path: /scratch/home/.onevcs/workspaces/pool/1\n  \
           last maintained: never\n\
         slot 2: idle\n  \
           path: /scratch/home/.onevcs/workspaces/pool/2\n  \
           last maintained: {maintained_at}\n  \
           last outcome: succeeded\n"
    )
}

#[test]
fn a_scene_normalizes_the_same_however_many_events_shared_a_millisecond() {
    // The defect that kept `.github/workflows/visual-docs.yml` red on `main` from
    // the day it was adopted. screencomp's report job compares two captures of one
    // build before it runs the drift gate, and the two differed in a single line of
    // a single scene: `pool status`'s "last maintained", one second apart. Nothing
    // `onevcs` printed had changed — the normalizer numbered each timestamp by its
    // ordinal among the DISTINCT clock readings seen so far, the hero transcript is
    // normalized ahead of the scenes in the same shared pass, and two envelopes
    // emitted inside one millisecond carry one reading instead of two. So the
    // scene's placeholder moved with the machine's speed, `screencomp verify` exited
    // 3, and the gate it exists to run never executed.
    //
    // Both captures below are of one build. They differ only in what a faster
    // machine does to the transcript, plus the instant the second capture's
    // maintenance actually ran at — which is every difference a re-capture has.
    let collided = Capture::of(&[
        ("hero-events", &transcript(["881", "881", "882"])),
        ("pool-status", &pool_status("2026-03-02T11:04:09.114Z")),
    ]);
    let spread = Capture::of(&[
        ("hero-events", &transcript(["881", "882", "884"])),
        ("pool-status", &pool_status("2026-03-02T11:21:44.907Z")),
    ]);

    let first = collided.normalized("/scratch/home");
    let second = spread.normalized("/scratch/home");

    assert_eq!(
        first, second,
        "two captures of one build must normalize byte-identically, or screencomp's \
         verify step fails before the drift gate ever runs"
    );

    // And the scene really did get its clock rewritten, rather than passing through
    // unread — which would make the equality above a green test of nothing.
    let scene = &first["pool-status"];
    assert!(
        scene.contains("last maintained: 2026-03-02T09:15:"),
        "the scene's clock reading is not normalized at all:\n{scene}"
    );
    assert!(
        !scene.contains("11:04:09") && !scene.contains("11:21:44"),
        "the scene still carries the instant it was captured at:\n{scene}"
    );
}

/// The one line of the whole capture that a scene shows a clock reading on, pulled
/// out of a normalized `pool-status` the way a reader of the shot meets it.
fn scene_clock(normalized: &str) -> String {
    normalized
        .lines()
        .filter_map(|line| line.trim().strip_prefix("last maintained: "))
        .find(|clock| *clock != "never") // the slot in use has never been maintained
        .map(str::to_owned)
        .unwrap_or_else(|| panic!("the scene shows no maintenance clock:\n{normalized}"))
}

#[test]
fn the_scene_clock_renders_the_second_the_committed_shot_carries() {
    use sha2::{Digest, Sha256};

    // The committed shot and the committed baseline are not re-blessed to follow a
    // change to this renderer: `scene_clock_base` in the normalizer is pinned to the
    // second they already carry, and this is what holds the three together. Read the
    // clock the normalizer renders, then find it in the shot a reader sees and in the
    // digest the drift gate classifies against.
    //
    // The transcript's LENGTH is varied here rather than its collisions, because that
    // is the other way one shared sequence coupled a gated shot to an ungated
    // transcript: under the old numbering an event added to the hero moved
    // `pool-status` too, and the gate reported drift in a scene nothing had touched.
    let of_transcript = |envelopes: u32| {
        let transcript: String = (1..=envelopes)
            .map(|seq| {
                format!(
                    "{{\"v\":1,\"ts\":\"2026-03-02T11:04:{:02}.{:03}Z\",\"seq\":{seq}}}\n",
                    seq / 10,
                    seq % 1000
                )
            })
            .collect();
        let capture = Capture::of(&[
            ("hero-events", &transcript),
            ("pool-status", &pool_status("2026-03-02T11:04:09.114Z")),
        ]);
        scene_clock(&capture.normalized("/scratch/home")["pool-status"])
    };

    let clock = of_transcript(3);
    assert_eq!(
        clock,
        of_transcript(21),
        "a scene's clock moved with the length of a transcript no shot is taken of"
    );

    // The shot a reader meets in the README and the gallery.
    let shot = workspace_root().join("docs/screenshots/pool-status.svg");
    let bytes = std::fs::read(&shot).expect("the committed pool-status shot");
    let rendered = String::from_utf8_lossy(&bytes);
    assert!(
        rendered.contains(&format!("last maintained: {clock}")),
        "the committed shot does not carry the clock this normalizer renders \
         ({clock}). Either `scene_clock_base` in scripts/screenshots-normalize.awk \
         moved, or the shot did — and a shot is not re-blessed to follow the renderer."
    );

    // …and the digest `screencomp classify` gates that shot on, so a renderer change
    // that moved the bytes would be caught here rather than on `main`.
    let manifest = std::fs::read_to_string(workspace_root().join("shots/baseline/x86_64.json"))
        .expect("the committed baseline manifest");
    let manifest: serde_json::Value =
        serde_json::from_str(&manifest).expect("the baseline manifest is JSON");
    let recorded = manifest["shots"]
        .as_array()
        .expect("the manifest lists its shots")
        .iter()
        .find(|shot| shot["name"] == "pool-status")
        .and_then(|shot| shot["hash"].as_str())
        .expect("the baseline records the pool-status shot")
        .to_owned();
    assert_eq!(
        format!("{:x}", Sha256::digest(&bytes)),
        recorded,
        "the committed shot and the baseline the drift gate classifies against have \
         parted; `screencomp classify` would report drift on `main`"
    );
}

#[test]
fn two_captures_whose_minted_ids_differ_still_read_as_one_capture() {
    // The other half of the contract, and the reason the identity families are NOT
    // numbered per occurrence the way the clock is: a session token is minted fresh
    // every run, so two captures of one build never share one — but each must still
    // read as the same token wherever the capture shows it, and two tokens must
    // still read as two.
    let scenes = |session: &str, other: &str| {
        [
            (
                "hero-events",
                format!(
                    "{{\"v\":1,\"ts\":\"2026-03-02T11:04:07.881Z\",\"stream\":\"{session}\",\
                     \"seq\":1,\"labels\":{{\"session\":\"{session}\"}}}}\n"
                ),
            ),
            (
                "pool-status",
                format!("slot 1: in use by {session}\nslot 2: in use by {other}\n"),
            ),
        ]
    };

    let first = scenes("s-8f21a0c41d55", "s-0b73ee9142af");
    let second = scenes("s-c410d9b27e60", "s-7a51fb3c08d2");
    fn as_pairs<'a>(owned: &'a [(&'a str, String); 2]) -> Vec<(&'a str, &'a str)> {
        owned
            .iter()
            .map(|(name, text)| (*name, text.as_str()))
            .collect()
    }

    let first = Capture::of(&as_pairs(&first)).normalized("/scratch/home");
    let second = Capture::of(&as_pairs(&second)).normalized("/scratch/home");
    assert_eq!(
        first, second,
        "a freshly minted token must not move the bytes of a shot"
    );

    // One token, one placeholder, in both files that name it…
    let token = first["pool-status"]
        .split_whitespace()
        .find(|word| word.starts_with("s-"))
        .expect("the scene names the session holding slot 1")
        .to_owned();
    assert!(
        first["hero-events"].contains(&token),
        "the same session reads as two different ones across the capture:\n{:?}",
        first
    );
    // …and the second slot's holder is still somebody else.
    assert_eq!(
        first["pool-status"].matches(&token).count(),
        1,
        "two different sessions collapsed onto one placeholder:\n{}",
        first["pool-status"]
    );
}

#[test]
fn a_normalizer_run_without_the_scratch_host_refuses_rather_than_writing_a_shot() {
    // Without `root` the scratch host's own absolute path — a `/tmp/tmp.XXXX` that
    // is different on every run and on every machine — would be written straight
    // into a gated shot. Refuse, rather than produce a capture that can never match
    // a baseline.
    let capture = Capture::of(&[("pool-status", &pool_status("2026-03-02T11:04:09.114Z"))]);
    capture
        .run(&[])
        .failed()
        .said("-v root=<scratch host path> is required");

    assert!(
        std::fs::read_dir(capture.dir.path())
            .expect("the capture directory")
            .all(|entry| !entry
                .expect("a readable directory entry")
                .path()
                .to_string_lossy()
                .ends_with(".norm")),
        "a refused run still wrote a normalized scene"
    );
}

/// Architecture aliases and configured capture lanes must stay consistent even
/// though hook removal leaves manual capture behavior unchanged.
#[test]
fn the_real_capture_lane_and_all_alias_destinations_match_the_configuration() {
    let root = workspace_root();
    let config: toml::Value = toml::from_str(
        &std::fs::read_to_string(root.join("screencomp.toml")).expect("screencomp config"),
    )
    .expect("valid screencomp TOML");
    let lanes: std::collections::BTreeSet<&str> = config["capture"]["arches"]
        .as_array()
        .expect("configured capture lanes")
        .iter()
        .map(|lane| lane.as_str().expect("lane name"))
        .collect();
    // llmlint: ignore-block[tests_mirror_real_usage] This is the focused alias/config drift gate, not a substitute for runtime proof. Reading all alias destinations is required to reconcile nonlocal architectures without mocking uname; the real helper is exercised below.
    let source = std::fs::read_to_string(root.join("scripts/host-arch.sh"))
        .expect("real architecture helper");
    // This host cannot exercise another OS architecture without substituting
    // uname. Reconcile every alias destination structurally, then run the real
    // helper below to prove the current host's capture boundary as well.
    let destinations: std::collections::BTreeSet<&str> = source
        .lines()
        .filter_map(|line| line.split_once(") arch=\""))
        .map(|(_, assignment)| {
            assignment
                .split_once('"')
                .expect("quoted lane assignment")
                .0
        })
        .collect();
    // llmlint: ignore-end[tests_mirror_real_usage]
    // llmlint: ignore[tests_mirror_real_usage] Reject an empty parsed alias set so the cross-architecture drift gate cannot pass vacuously; invoking the real helper below proves the current host separately.
    assert!(
        !destinations.is_empty(),
        "architecture helper has no aliases"
    );
    // llmlint: ignore[tests_mirror_real_usage] This alias/config drift assertion covers architectures unavailable on the current host without mocking uname; the real helper invocation below separately proves this host’s configured lane.
    assert_eq!(
        destinations, lanes,
        "architecture aliases drifted from configured lanes"
    );
    let output = Command::new("bash")
        .arg(root.join("scripts/host-arch.sh"))
        .current_dir(&root)
        .output()
        .expect("real capture lane helper runs");
    assert!(output.status.success(), "capture lane helper failed");
    let lane = String::from_utf8(output.stdout).expect("lane text");
    assert!(
        lanes.contains(lane.trim()),
        "host lane is not configured: {lane}"
    );
}

/// The removed setup must stay removed, including in clones whose previous setup
/// left core.hooksPath pointing at the repository's sole hook directory.
#[test]
fn bootstrap_schedules_no_hooks_and_ordinary_pushes_do_not_capture_screenshots() {
    let root = workspace_root();
    let world = tempfile::tempdir().expect("a local push world");
    let graph_path = world.path().join("bootstrap-graph.json");
    // llmlint: ignore[tests_mirror_real_usage] Setup expansion verifies hook removal without installing unrelated toolchains. Ordinary pushes below exercise the actual Git hook boundary from the previous setup state.
    let expansion = Command::new("just")
        .args(["nx", "run-many", "-t", "bootstrap", "--parallel=1"])
        .arg(format!("--graph={}", graph_path.display()))
        .current_dir(&root)
        .output()
        .expect("real setup task expansion runs");
    assert!(
        expansion.status.success(),
        "bootstrap task expansion: {}",
        String::from_utf8_lossy(&expansion.stderr)
    );
    // llmlint: ignore-block[tests_mirror_real_usage] This region reads real setup task expansion and dry-run output to assert no hook is scheduled without installing unrelated toolchains; the unsuppressed pushes below prove Git behavior.
    let graph: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&graph_path).expect("expanded bootstrap graph"),
    )
    .expect("valid task graph");
    let tasks = graph["tasks"]["tasks"]
        .as_object()
        .expect("scheduled tasks");
    assert!(!tasks.is_empty(), "setup expansion scheduled no tasks");
    assert!(
        !tasks.contains_key("workspace:bootstrap"),
        "setup schedules the obsolete workspace hook installer"
    );
    for task in tasks.values() {
        let project = task["target"]["project"].as_str().expect("task project");
        let target = task["target"]["target"].as_str().expect("task target");
        let command = graph["graph"]["nodes"][project]["data"]["targets"][target]["options"]
            ["command"]
            .as_str()
            .expect("bootstrap command");
        let recipe = command
            .strip_prefix("just ")
            .expect("bootstrap uses a just recipe");
        let expanded = Command::new("just")
            .arg("--dry-run")
            .arg(recipe)
            .current_dir(&root)
            .output()
            .expect("real bootstrap recipe expansion");
        assert!(
            expanded.status.success(),
            "bootstrap recipe failed to expand"
        );
        let commands = format!(
            "{}{}",
            String::from_utf8_lossy(&expanded.stdout),
            String::from_utf8_lossy(&expanded.stderr)
        );
        for obsolete in [
            "install-hooks",
            "hooksPath",
            "pre-push",
            "screencomp",
            "screenshots.sh",
        ] {
            assert!(
                !commands.contains(obsolete),
                "setup schedules {obsolete}: {commands}"
            );
        }
    }

    // llmlint: ignore-end[tests_mirror_real_usage]
    let checkout = world.path().join("checkout");
    let remote = world.path().join("origin.git");
    let git = |cwd: &Path, args: &[&str]| {
        let mut command = Command::new("git");
        hermetic_git(&mut command).current_dir(cwd).args(args);
        let output = command.output().expect("real git runs");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .expect("git text")
            .trim()
            .to_owned()
    };
    git(world.path(), &["init", "--bare", "origin.git"]);
    git(world.path(), &["init", "-b", "main", "checkout"]);
    git(&checkout, &["config", "user.name", "Push journey"]);
    git(&checkout, &["config", "user.email", "push@example.invalid"]);
    git(&checkout, &["config", "core.hooksPath", ".githooks"]);
    // Use the repository's actual hook directory, including any accidentally
    // restored hook, so ordinary pushes exercise Git's hook boundary for real.
    std::os::unix::fs::symlink(root.join(".githooks"), checkout.join(".githooks"))
        .expect("repository hook directory link");
    git(&checkout, &["remote", "add", "origin", "../origin.git"]);
    std::fs::create_dir_all(checkout.join("scripts")).expect("scripts directory");
    std::fs::create_dir_all(checkout.join("shots/baseline")).expect("baseline directory");
    std::fs::write(
        checkout.join("shots/baseline/arm64.json"),
        "baseline sentinel",
    )
    .expect("baseline");
    for version in ["first", "changed"] {
        // This is a guarded path, so the old hook would attempt scope/capture.
        std::fs::write(checkout.join("scripts/screenshots.sh"), version).expect("guarded file");
        git(&checkout, &["add", "."]);
        git(&checkout, &["commit", "-m", version]);
        git(&checkout, &["push", "origin", "main"]);
        assert_eq!(
            git(&remote, &["rev-parse", "refs/heads/main"]),
            git(&checkout, &["rev-parse", "HEAD"])
        );
    }
    git(&checkout, &["push", "origin", "main"]);
    assert_eq!(
        git(&checkout, &["config", "--get", "core.hooksPath"]),
        ".githooks"
    );
    assert_eq!(
        std::fs::read_to_string(checkout.join("shots/baseline/arm64.json")).expect("baseline"),
        "baseline sentinel"
    );
    assert!(
        !checkout.join("shots/review").exists(),
        "push created a gallery"
    );
}

/// The branch name release-plz gave release PR #242, which the journeys below use
/// for theirs.
const RELEASE_BRANCH: &str = "release-plz-2026-09-26T21-25-22Z";

/// What a git run here reads of the host: nothing. A global `commit.gpgsign` or
/// hook path would otherwise decide whether the journey's own commits succeed.
fn hermetic_git(command: &mut Command) -> &mut Command {
    command
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_AUTHOR_NAME")
        .env_remove("GIT_AUTHOR_EMAIL")
        .env_remove("GIT_COMMITTER_NAME")
        .env_remove("GIT_COMMITTER_EMAIL")
}

/// A repository shaped like this one where the release job meets it: a crate, a
/// `compat/` project outside any workspace that links it by path, the real
/// `scripts/release-pr-lockfiles.sh`, and an `origin` holding `main` and a release
/// PR's branch that bumped the crate and left `compat/Cargo.lock` behind — which is
/// the tree release-plz pushed for #242.
///
/// The crate is a stand-in with no registry dependencies, so `cargo update` resolves
/// it offline; the lockfile script is repository-agnostic and runs unchanged.
struct ReleaseRemote {
    dir: tempfile::TempDir,
}

impl ReleaseRemote {
    fn with_a_stale_release_pr() -> Self {
        let this = Self {
            dir: tempfile::tempdir().expect("a temporary directory for the release remote"),
        };
        let checkout = this.checkout();
        this.git(
            &this.dir.path().to_string_lossy(),
            &["init", "--quiet", "--bare", "origin.git"],
        );
        this.git(
            &this.dir.path().to_string_lossy(),
            &["init", "--quiet", "-b", "main", "checkout"],
        );
        this.write("crates/foo/Cargo.toml", &Self::crate_manifest("0.1.0"));
        this.write("crates/foo/src/lib.rs", "");
        this.write(
            "compat/Cargo.toml",
            "[package]\nname = \"compat\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\
             publish = false\n\n[dependencies]\nfoo = { path = \"../crates/foo\" }\n\n\
             [workspace]\n",
        );
        this.write("compat/src/lib.rs", "");
        std::fs::create_dir_all(checkout.join("scripts")).expect("a scripts directory");
        std::fs::copy(
            workspace_root().join("scripts/release-pr-lockfiles.sh"),
            checkout.join("scripts/release-pr-lockfiles.sh"),
        )
        .expect("the real lockfile script copies into the fixture");
        let status = Command::new("cargo")
            .args(["generate-lockfile", "--offline", "--manifest-path"])
            .arg(checkout.join("compat/Cargo.toml"))
            .status()
            .expect("cargo must be available to lock the fixture");
        assert!(
            status.success(),
            "cargo could not lock the fixture's compat/"
        );
        this.commit("chore: a repository with a compatibility project");
        // Absolute, like the URL the release job's checkout has: the script pushes
        // from a worktree of its own, where a relative path would name nothing.
        let origin = this.dir.path().join("origin.git");
        this.git_in(&["remote", "add", "origin", &origin.to_string_lossy()]);
        this.git_in(&["push", "--quiet", "origin", "main"]);

        // release-plz's own commit: the crate bumped, compat/Cargo.lock untouched.
        this.git_in(&["switch", "--quiet", "-c", RELEASE_BRANCH]);
        this.write("crates/foo/Cargo.toml", &Self::crate_manifest("0.1.1"));
        this.commit("chore: release v0.1.1");
        this.git_in(&["push", "--quiet", "origin", RELEASE_BRANCH]);
        // The release job runs on the push to main, not on the release branch.
        this.git_in(&["switch", "--quiet", "main"]);
        this
    }

    fn crate_manifest(version: &str) -> String {
        format!("[package]\nname = \"foo\"\nversion = \"{version}\"\nedition = \"2021\"\n")
    }

    fn checkout(&self) -> PathBuf {
        self.dir.path().join("checkout")
    }

    fn write(&self, relative: &str, body: &str) {
        let path = self.checkout().join(relative);
        std::fs::create_dir_all(path.parent().expect("a fixture file has a directory"))
            .expect("the fixture's directories must be creatable");
        std::fs::write(path, body).expect("the fixture's files must be writable");
    }

    fn commit(&self, message: &str) {
        self.git_in(&["add", "-A"]);
        self.git_in(&[
            "-c",
            "user.name=release-plz",
            "-c",
            "user.email=release-plz@invalid",
            "commit",
            "--quiet",
            "-m",
            message,
        ]);
    }

    fn git_in(&self, args: &[&str]) -> String {
        self.git(&self.checkout().to_string_lossy(), args)
    }

    /// `git` against `origin`, which is what the release PR's reviewers see.
    fn origin(&self, args: &[&str]) -> String {
        self.git(&self.dir.path().join("origin.git").to_string_lossy(), args)
    }

    fn git(&self, dir: &str, args: &[&str]) -> String {
        let output = hermetic_git(Command::new("git").arg("-C").arg(dir).args(args))
            .output()
            .expect("git must be available to prepare this journey's remote");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    fn head_of(&self, branch: &str) -> String {
        self.origin(&["rev-parse", &format!("refs/heads/{branch}")])
    }

    /// The version `origin`'s copy of `branch` locks the crate at.
    fn locked_on(&self, branch: &str) -> String {
        let lock = self.origin(&["show", &format!("{branch}:compat/Cargo.lock")]);
        let mut lines = lock.lines();
        lines
            .find(|line| *line == "name = \"foo\"")
            .and_then(|_| lines.next())
            .and_then(|line| line.strip_prefix("version = \""))
            .and_then(|rest| rest.strip_suffix('"'))
            .unwrap_or_else(|| panic!("{branch}'s compat/Cargo.lock locks no foo:\n{lock}"))
            .to_owned()
    }

    /// `scripts/release-pr-carry.sh` as the release job runs it, handed `json` as
    /// what `release-plz release-pr -o json` printed.
    fn carry(&self, json: &str) -> Reported {
        let printed = self.dir.path().join("release-pr.json");
        std::fs::write(&printed, json).expect("the release-plz output must be writable");
        let mut run = Run::script("scripts/release-pr-carry.sh")
            .arg(&printed)
            .current_dir(&self.checkout())
            .env("CARGO_NET_OFFLINE", "true");
        hermetic_git(&mut run.command);
        run.output()
    }

    fn release_pr_json(&self) -> String {
        format!(
            r#"{{"prs":[{{"head_branch":"{RELEASE_BRANCH}","base_branch":"main","number":242,"releases":[{{"package_name":"foo","version":"0.1.1"}}]}}]}}"#
        )
    }
}

#[test]
fn a_release_pr_left_with_a_stale_compat_lock_gets_one_bot_commit_carrying_it() {
    // #242's shape: release-plz bumped the crate and pushed, and compat/Cargo.lock
    // still locks the old version, so every --locked bootstrap refuses the branch.
    let remote = ReleaseRemote::with_a_stale_release_pr();
    let cut = remote.head_of(RELEASE_BRANCH);
    let main = remote.head_of("main");
    assert_eq!(
        remote.locked_on(RELEASE_BRANCH),
        "0.1.0",
        "the fixture starts stale"
    );

    remote
        .carry(&remote.release_pr_json())
        .succeeded()
        .printed(&format!(
            "pushed the compatibility project's lockfile onto {RELEASE_BRANCH}"
        ));

    let carried = remote.head_of(RELEASE_BRANCH);
    assert_eq!(
        remote.origin(&["rev-parse", &format!("{carried}^")]),
        cut,
        "the carry is one commit on top of release-plz's own"
    );
    assert_eq!(remote.locked_on(RELEASE_BRANCH), "0.1.1");
    assert_eq!(
        remote.origin(&["diff", "--name-only", &cut, &carried]),
        "compat/Cargo.lock",
        "the carry changes the lockfile and nothing else"
    );
    // release-plz updates a release PR in place only while every commit after its
    // own is a bot's; anyone else's and it closes the PR and opens another.
    assert_eq!(
        remote.origin(&["log", "-1", "--format=%an <%ae> / %cn", &carried]),
        "github-actions[bot] <41898282+github-actions[bot]@users.noreply.github.com> \
         / github-actions[bot]"
    );
    assert_eq!(
        remote.head_of("main"),
        main,
        "main is not the release job's to push"
    );
    assert_eq!(
        remote.git_in(&["rev-parse", "--abbrev-ref", "HEAD"]),
        "main",
        "the checkout running the script is left where it was"
    );

    // The next push to main re-runs the job on a release PR already carried.
    remote
        .carry(&remote.release_pr_json())
        .succeeded()
        .printed(&format!(
            "{RELEASE_BRANCH}'s lockfiles already match its versions"
        ));
    assert_eq!(
        remote.head_of(RELEASE_BRANCH),
        carried,
        "nothing to carry pushes nothing"
    );
}

#[test]
fn a_push_that_opened_no_release_pr_has_nothing_to_carry() {
    let remote = ReleaseRemote::with_a_stale_release_pr();
    let cut = remote.head_of(RELEASE_BRANCH);
    remote
        .carry(r#"{"prs":[]}"#)
        .succeeded()
        .printed("release-plz opened no release PR; nothing to carry");
    assert_eq!(remote.head_of(RELEASE_BRANCH), cut);
}

#[test]
fn release_plz_output_that_changed_shape_is_refused_rather_than_read_as_nothing_to_do() {
    // Each of these would otherwise read as "no branch", skip the carry, and leave
    // the release PR red the way #242 was — with the job green.
    let remote = ReleaseRemote::with_a_stale_release_pr();
    let cut = remote.head_of(RELEASE_BRANCH);
    for (json, reason) in [
        (r#"{"pull_requests":[]}"#, "has no 'prs' list"),
        (r#"{"prs":{}}"#, "has no 'prs' list"),
        (
            r#"{"prs":[{"number":242}]}"#,
            "names a release PR with no head_branch",
        ),
        (
            r#"{"prs":[{"head_branch":null}]}"#,
            "names a release PR with no head_branch",
        ),
        ("not json", "has no 'prs' list"),
    ] {
        remote
            .carry(json)
            .failed()
            .said(reason)
            .said("ACTION: read what release-plz release-pr -o json prints now");
    }
    assert_eq!(
        remote.head_of(RELEASE_BRANCH),
        cut,
        "a refusal pushes nothing"
    );
}

#[test]
fn a_head_branch_that_is_not_release_plzs_own_is_never_pushed_to() {
    let remote = ReleaseRemote::with_a_stale_release_pr();
    let main = remote.head_of("main");
    remote
        .carry(r#"{"prs":[{"head_branch":"main"}]}"#)
        .failed()
        .said("release-plz reported head branch 'main', not a release-plz-* branch");
    remote
        .carry(r#"{"prs":[{"head_branch":"release-plz-..bad"}]}"#)
        .failed()
        .said("'release-plz-..bad', which is not a valid branch name");
    assert_eq!(remote.head_of("main"), main);
}

#[test]
fn a_release_pr_whose_compat_lock_cargo_cannot_carry_fails_the_job_and_pushes_nothing() {
    let remote = ReleaseRemote::with_a_stale_release_pr();
    // A path dependency that is not there: the resolve the carry depends on fails.
    remote.git_in(&["switch", "--quiet", RELEASE_BRANCH]);
    let compat = std::fs::read_to_string(remote.checkout().join("compat/Cargo.toml"))
        .expect("the fixture has a compat manifest");
    remote.write(
        "compat/Cargo.toml",
        &compat.replace("../crates/foo", "../crates/gone"),
    );
    remote.commit("chore: release v0.1.1");
    remote.git_in(&["push", "--quiet", "--force", "origin", RELEASE_BRANCH]);
    remote.git_in(&["switch", "--quiet", "main"]);
    let cut = remote.head_of(RELEASE_BRANCH);

    remote
        .carry(&remote.release_pr_json())
        .failed()
        .said("release-pr-lockfiles.sh: cargo could not carry compat/Cargo.lock to this tree's versions")
        .said("ACTION: fix the error above in compat/Cargo.toml");
    assert_eq!(remote.head_of(RELEASE_BRANCH), cut);
}

#[test]
fn the_release_pr_scripts_refuse_a_call_they_cannot_act_on_and_say_what_to_do() {
    Run::script("scripts/release-pr-carry.sh")
        .output()
        .failed()
        .said("release-pr-carry.sh: takes exactly one argument, got 0")
        .said("ACTION: pass the file 'release-plz release-pr -o json' wrote");
    Run::script("scripts/release-pr-carry.sh")
        .arg("/nonexistent/release-pr.json")
        .output()
        .failed()
        .said("release-pr-carry.sh: /nonexistent/release-pr.json is not a file");

    let outside = tempfile::tempdir().expect("a directory outside any checkout");
    Run::script("scripts/release-pr-lockfiles.sh")
        .current_dir(outside.path())
        .env("GIT_CEILING_DIRECTORIES", outside.path())
        .output()
        .failed()
        .said("release-pr-lockfiles.sh: not inside a git checkout")
        .said("ACTION: run it from the root of this repository's checkout");

    Run::script("scripts/release-pr-check.sh")
        .arg("no-such-ref-anywhere")
        .output()
        .failed()
        .said("release-pr-check.sh: 'no-such-ref-anywhere' names no commit in this repository")
        .said("ACTION: pass a branch, tag, or commit that exists here");
}

#[test]
fn release_pr_check_without_release_plz_names_the_version_the_release_job_pins() {
    // A PATH with what the script needs before it looks for release-plz, and not
    // release-plz — which is what a fresh clone has.
    use std::os::unix::fs::symlink;
    let tools = tempfile::tempdir().expect("a directory for the tools on PATH");
    for tool in ["bash", "git", "just", "sed"] {
        symlink(tool_path(tool), tools.path().join(tool)).expect("a tool links onto PATH");
    }
    let pin = read_lines(&workspace_root().join(".github/workflows/release-plz.yml"))
        .into_iter()
        .find_map(|line| {
            line.trim()
                .strip_prefix("RELEASE_PLZ_VERSION: \"")
                .and_then(|rest| rest.split('"').next().map(str::to_owned))
        })
        .expect("release-plz.yml pins RELEASE_PLZ_VERSION");

    Run::script("scripts/release-pr-check.sh")
        .env("PATH", tools.path())
        .output()
        .failed()
        .said("release-pr-check.sh: release-plz is not installed")
        .said(&format!(
            "ACTION: cargo install release-plz --locked --version {pin}"
        ));
}

#[test]
fn a_carry_origin_will_not_serve_or_take_fails_the_job_and_pushes_nothing() {
    let remote = ReleaseRemote::with_a_stale_release_pr();
    let cut = remote.head_of(RELEASE_BRANCH);

    // A release PR release-plz named and origin does not hold.
    remote
        .carry(r#"{"prs":[{"head_branch":"release-plz-never-pushed"}]}"#)
        .failed()
        .said("release-pr-carry.sh: could not fetch release-plz-never-pushed from origin");

    // A commit the runner's own hooks refuse.
    let hooks = remote.dir.path().join("hooks");
    std::fs::create_dir_all(&hooks).expect("a hooks directory for the checkout");
    write_stub(&hooks.join("pre-commit"), "#!/usr/bin/env bash\nexit 1\n");
    remote.git_in(&["config", "core.hooksPath", &hooks.to_string_lossy()]);
    remote
        .carry(&remote.release_pr_json())
        .failed()
        .said(&format!(
            "release-pr-carry.sh: could not commit the carried lockfile on {RELEASE_BRANCH}"
        ));
    remote.git_in(&["config", "--unset", "core.hooksPath"]);

    // A push origin refuses, as it does a token without write access.
    write_stub(
        &remote.dir.path().join("origin.git/hooks/pre-receive"),
        "#!/usr/bin/env bash\necho 'permission denied' >&2\nexit 1\n",
    );
    remote
        .carry(&remote.release_pr_json())
        .failed()
        .said("permission denied")
        .said(&format!(
            "release-pr-carry.sh: could not push the carried lockfile to {RELEASE_BRANCH}"
        ))
        .said("ACTION: check the release job's token can push to");

    assert_eq!(
        remote.head_of(RELEASE_BRANCH),
        cut,
        "no failure pushes anything"
    );
}

#[test]
fn a_carry_without_jq_or_outside_a_checkout_says_which() {
    let remote = ReleaseRemote::with_a_stale_release_pr();
    let printed = remote.dir.path().join("release-pr.json");
    std::fs::write(&printed, remote.release_pr_json()).expect("release-plz's output");

    use std::os::unix::fs::symlink;
    let tools = tempfile::tempdir().expect("a directory for the tools on PATH");
    symlink(tool_path("bash"), tools.path().join("bash")).expect("bash links onto PATH");
    Run::script("scripts/release-pr-carry.sh")
        .arg(&printed)
        .env("PATH", tools.path())
        .output()
        .failed()
        .said("release-pr-carry.sh: jq is not installed")
        .said("ACTION: install jq and re-run");

    let outside = tempfile::tempdir().expect("a directory outside any checkout");
    Run::script("scripts/release-pr-carry.sh")
        .arg(&printed)
        .current_dir(outside.path())
        .env("GIT_CEILING_DIRECTORIES", outside.path())
        .output()
        .failed()
        .said("release-pr-carry.sh: not inside a git checkout");
}

#[test]
fn release_pr_check_outside_a_checkout_or_without_just_says_which() {
    let outside = tempfile::tempdir().expect("a directory outside any checkout");
    Run::script("scripts/release-pr-check.sh")
        .current_dir(outside.path())
        .env("GIT_CEILING_DIRECTORIES", outside.path())
        .output()
        .failed()
        .said("release-pr-check.sh: not inside a git checkout")
        .said("ACTION: run it from the root of this repository's checkout");

    use std::os::unix::fs::symlink;
    let tools = tempfile::tempdir().expect("a directory for the tools on PATH");
    for tool in ["bash", "git"] {
        symlink(tool_path(tool), tools.path().join(tool)).expect("a tool links onto PATH");
    }
    Run::script("scripts/release-pr-check.sh")
        .env("PATH", tools.path())
        .output()
        .failed()
        .said("release-pr-check.sh: just is not installed")
        .said("ACTION: cargo install just --locked");
}

// llmlint: ignore-block[e2e_not_mocked] `release-plz` is the one program stubbed here,
// and it is the script's external boundary rather than a step of it: the gate does not
// install it (CI's `release-pr` job does, and runs this script against the real one on
// every pull request), and the decisions under test — which baseline it is handed, what
// a failed or empty update is reported as, whether the tree's lockfile step runs, and
// whether the real `--locked` bootstrap then passes — are the script's, and run for real.
/// A repository with this one's release shape and a `release-plz` that does one of
/// the three things the real one can do to it: bump the crate, bump nothing, or fail.
///
/// The crate is a stand-in with no registry dependencies and the bootstrap recipe
/// is the compatibility half of `_crate-bootstrap`, so the whole path runs offline.
struct ReleaseCut {
    dir: tempfile::TempDir,
    stubs: tempfile::TempDir,
}

/// What the stub `release-plz` does when it is asked to `update`.
enum Update {
    Bumps,
    BumpsNothing,
    Fails,
}

impl ReleaseCut {
    fn new(tagged: bool, carries: bool, update: &Update) -> Self {
        let dir = tempfile::tempdir().expect("a temporary directory for the repository");
        let root = dir.path();
        let write = |relative: &str, body: &str| {
            let path = root.join(relative);
            std::fs::create_dir_all(path.parent().expect("a fixture file has a directory"))
                .expect("the fixture's directories must be creatable");
            std::fs::write(path, body).expect("the fixture's files must be writable");
        };
        write("crates/onevcs/Cargo.toml", &Self::crate_manifest("0.1.0"));
        write("crates/onevcs/src/lib.rs", "");
        // The shape PR #241 gave compat/: the tree under review, linked by path.
        write(
            "compat/Cargo.toml",
            "[package]\nname = \"compat\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\
             publish = false\n\n[dependencies]\n\
             onevcs-current = { package = \"onevcs\", path = \"../crates/onevcs\" }\n\n\
             [workspace]\n",
        );
        write("compat/src/lib.rs", "");
        write(
            "justfile",
            "_crate-bootstrap:\n    cargo fetch --locked --manifest-path compat/Cargo.toml\n",
        );
        if carries {
            write(
                "scripts/release-pr-lockfiles.sh",
                &std::fs::read_to_string(workspace_root().join("scripts/release-pr-lockfiles.sh"))
                    .expect("the real lockfile script is readable"),
            );
        }
        let status = Command::new("cargo")
            .args(["generate-lockfile", "--offline", "--manifest-path"])
            .arg(root.join("compat/Cargo.toml"))
            .status()
            .expect("cargo must be available to lock the fixture");
        assert!(
            status.success(),
            "cargo could not lock the fixture's compat/"
        );
        let git = |args: &[&str]| {
            let status = hermetic_git(Command::new("git").arg("-C").arg(root).args(args))
                .status()
                .expect("git must be available to prepare this journey's repository");
            assert!(status.success(), "git {args:?} failed");
        };
        git(&["init", "--quiet", "-b", "main"]);
        git(&["add", "-A"]);
        git(&[
            "-c",
            "user.name=release-plz",
            "-c",
            "user.email=release-plz@invalid",
            "commit",
            "--quiet",
            "-m",
            "chore: release v0.1.0",
        ]);
        if tagged {
            git(&["tag", "v0.1.0"]);
        }

        let stubs = tempfile::tempdir().expect("a temporary directory for the stub");
        let does = match update {
            Update::Bumps => format!(
                "printf '{}' > crates/onevcs/Cargo.toml",
                Self::crate_manifest("0.1.1").replace('\n', "\\n")
            ),
            Update::BumpsNothing => "true".to_owned(),
            Update::Fails => {
                "echo 'error: failed to read the registry manifest' >&2; exit 1".to_owned()
            }
        };
        write_stub(
            &stubs.path().join("release-plz"),
            &format!(
                "#!/usr/bin/env bash\nset -eu\nprintf '%s\\n' \"$*\" >>\"{asked}\"\n\
                 [ \"$1\" = update ] || exit 2\n{does}\n",
                asked = stubs.path().join("asked").display(),
            ),
        );
        Self { dir, stubs }
    }

    fn crate_manifest(version: &str) -> String {
        format!("[package]\nname = \"onevcs\"\nversion = \"{version}\"\nedition = \"2021\"\n")
    }

    fn check(&self) -> Reported {
        let mut run = Run::script("scripts/release-pr-check.sh")
            .current_dir(self.dir.path())
            .path_prefix(self.stubs.path())
            .env("CARGO_NET_OFFLINE", "true");
        hermetic_git(&mut run.command);
        run.output()
    }

    fn asked(&self) -> Vec<String> {
        read_lines(&self.stubs.path().join("asked"))
    }
}
// llmlint: ignore-end[e2e_not_mocked]

#[test]
fn release_pr_check_passes_a_tree_whose_lockfile_step_carries_the_compat_lock() {
    let cut = ReleaseCut::new(true, true, &Update::Bumps);
    cut.check()
        .succeeded()
        .printed("a release PR cut from HEAD (crates/onevcs/Cargo.toml 0.1.0 -> 0.1.1) bootstraps");
    let asked = cut.asked();
    assert!(
        asked.len() == 1
            && asked[0].starts_with("update --registry-manifest-path ")
            && asked[0].contains("/baseline/crates/onevcs/Cargo.toml"),
        "release-plz is asked to update against the v0.1.0 baseline, as the release job \
         asks it: {asked:?}"
    );
}

#[test]
fn release_pr_check_fails_a_tree_from_before_the_lockfile_step_the_way_242_failed() {
    // 58591f3's shape: compat/ links the crate by path and nothing carries its lock.
    ReleaseCut::new(true, false, &Update::Bumps)
        .check()
        .failed()
        .said("this tree has no scripts/release-pr-lockfiles.sh")
        .said("because --locked was passed")
        .said(
            "release-pr-check.sh: a release PR cut from HEAD bumps crates/onevcs/Cargo.toml \
             0.1.0 -> 0.1.1 and fails the --locked bootstrap",
        )
        .said("ACTION: carry compat/Cargo.lock along in the release job");
}

#[test]
fn release_pr_check_that_cannot_cut_a_release_says_why_rather_than_passing() {
    // With no release tag there is no baseline to cut against.
    let untagged = ReleaseCut::new(false, true, &Update::Bumps);
    untagged
        .check()
        .failed()
        .said("release-pr-check.sh: no v* release tag is reachable from HEAD");
    assert!(
        untagged.asked().is_empty(),
        "nothing is cut without a baseline"
    );

    ReleaseCut::new(true, true, &Update::Fails)
        .check()
        .failed()
        .said("error: failed to read the registry manifest")
        .said("release-pr-check.sh: release-plz update failed on HEAD");

    // A check that bumps nothing proves nothing, so it does not pass.
    ReleaseCut::new(true, true, &Update::BumpsNothing)
        .check()
        .failed()
        .said("release-plz update left crates/onevcs/Cargo.toml at 0.1.0, so nothing was proved");
}

#[test]
fn release_pr_check_refuses_a_crate_manifest_it_reads_no_version_from() {
    // A version it could not read would compare equal to the baseline's missing one
    // and send the check down the wrong path, so it stops before cutting anything.
    let cut = ReleaseCut::new(true, true, &Update::Bumps);
    let root = cut.dir.path();
    std::fs::write(
        root.join("crates/onevcs/Cargo.toml"),
        "[package]\nname = \"onevcs\"\nversion.workspace = true\nedition = \"2021\"\n",
    )
    .expect("the fixture's manifest is writable");
    let status = hermetic_git(Command::new("git").arg("-C").arg(root).args([
        "-c",
        "user.name=release-pr-check",
        "-c",
        "user.email=release-pr-check@invalid",
        "commit",
        "--quiet",
        "-am",
        "build: inherit the version",
    ]))
    .status()
    .expect("git must be available to commit the fixture's change");
    assert!(
        status.success(),
        "the fixture's change could not be committed"
    );
    cut.check()
        .failed()
        .said("release-pr-check.sh: crates/onevcs/Cargo.toml at HEAD declares no version")
        .said("ACTION: give that manifest's [package] a version = \"X.Y.Z\" line");
    assert!(
        cut.asked().is_empty(),
        "nothing is cut from a version it could not read"
    );
}

/// Where `tool` is on this process's `PATH`.
#[cfg(target_os = "linux")]
fn on_path(tool: &str) -> PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|dir| dir.join(tool))
        .find(|path| path.is_file())
        .unwrap_or_else(|| panic!("{tool} must be on PATH to run this journey"))
}

/// `just _ensure-strace`, with only what `bin` holds on `PATH`.
#[cfg(target_os = "linux")]
fn ensure_strace(bin: &Path) -> Output {
    Command::new(on_path("just"))
        .arg("_ensure-strace")
        .current_dir(workspace_root())
        .env_clear()
        .env("PATH", bin)
        .output()
        .expect("just runs")
}

/// Write an executable shell script at `path`.
#[cfg(target_os = "linux")]
fn executable(path: &Path, body: &str) {
    std::fs::write(path, format!("#!/bin/sh\n{body}")).expect("a stub");
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .expect("executable");
}

// llmlint: ignore-block[e2e_not_mocked] `sudo` and `apt-get` are stand-ins because the
// boundary they replace is installing a package on the host running the suite, which no
// journey may do; what is under test is the recipe's branching on what they answer, and
// the real `just`, `bash` and recipe run unmodified.
#[cfg(target_os = "linux")]
#[test]
fn bootstrap_installs_strace_through_apt_get_or_refuses_naming_how_to_install_it() {
    // `just bootstrap` provisions strace for the recovery tier's trace of the sanitise call.
    let scratch = tempfile::tempdir().expect("a scratch directory");
    let bin = scratch.path().join("bin");
    std::fs::create_dir_all(&bin).expect("a bin directory");
    for tool in ["bash", "chmod", "sed", "sh", "true", "uname"] {
        std::os::unix::fs::symlink(on_path(tool), bin.join(tool)).expect("a tool");
    }

    // A host without strace and without a passwordless `sudo apt-get` is refused with
    // the command that installs it — never skipped.
    let refused = ensure_strace(&bin);
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert_eq!(refused.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("strace is missing"), "{stderr}");
    assert!(
        stderr.contains("ACTION: install it — Debian/Ubuntu 'sudo apt-get install -y strace'"),
        "{stderr}"
    );

    // With a passwordless `sudo` and `apt-get`, it installs strace and nothing else.
    let asked = scratch.path().join("asked");
    executable(&bin.join("sudo"), "[ \"$1\" = -n ] && shift\nexec \"$@\"\n");
    executable(
        &bin.join("apt-get"),
        &format!(
            "echo \"$*\" >> {asked}\n[ \"$1\" = install ] && printf '#!/bin/sh\\nexit 0\\n' > {bin}/strace \
             && chmod 755 {bin}/strace\nexit 0\n",
            asked = asked.display(),
            bin = bin.display()
        ),
    );
    let installed = ensure_strace(&bin);
    assert!(
        installed.status.success(),
        "{}",
        String::from_utf8_lossy(&installed.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&asked).expect("apt-get was asked"),
        "update -qq\ninstall -y -qq strace\n"
    );
    assert!(
        bin.join("strace").is_file(),
        "the install put strace on PATH"
    );

    // Where it is already there the recipe asks nothing and says nothing.
    std::fs::remove_file(&asked).expect("cleared");
    let present = ensure_strace(&bin);
    assert!(present.status.success());
    assert!(present.stdout.is_empty() && present.stderr.is_empty());
    assert!(!asked.exists(), "nothing was installed");

    // An install that fails fails the recipe, so bootstrap does not go on without it.
    std::fs::remove_file(bin.join("strace")).expect("removed");
    executable(
        &bin.join("apt-get"),
        "echo 'E: Unable to locate package strace' >&2\nexit 100\n",
    );
    let failed = ensure_strace(&bin);
    assert_ne!(failed.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&failed.stderr).contains("Unable to locate package strace"),
        "{}",
        String::from_utf8_lossy(&failed.stderr)
    );
}
// llmlint: ignore-end[e2e_not_mocked]
