//! The fixtures the lifecycle journeys are driven against.
//!
//! Everything here is **real** except the remote host's decisioning. Origins are
//! real bare repositories, checkouts are real clones, hooks are real executable
//! files git runs, and every publication is a real `git push` into a real origin.
//! What is substituted is the `gh` program: it answers as GitHub would about which
//! change requests exist and what their checks say — and when it merges one, it
//! does so with real git against the real bare origin.
//!
//! The substituted host and the hooks the gate journeys install are POSIX shell,
//! which is what the repositories this tool drives actually carry. On Windows the host
//! is the same script run by the `bash` Git for Windows ships, through a launcher
//! compiled at journey time, so `sealed.rs` proves its journeys there too; every other
//! journey built on this world is Unix-only for reasons of its own.

// llmlint: ignore-file[e2e_not_mocked] the one boundary an offline gate cannot drive
// is the remote host's own decisioning — which change requests exist, what their
// checks say, whether a merge is allowed. That is what the program installed here as
// `gh` answers, and nothing else is substituted: origins are real bare repositories,
// checkouts are real clones, hooks are real files git runs, every publication is a
// real `git push`, and when this program merges a change it does so with real git
// against the same bare origin. A journey asserting that a change reached its base
// is therefore asserting about git, not about this fixture.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use assert_cmd::cargo::CommandCargoExt;
use fs4::fs_std::FileExt;

/// One scratch host: its own home, its own `onevcs` state root, its own origins.
pub struct World {
    /// Held for its lifetime: dropping it removes the scratch host.
    _directory: tempfile::TempDir,
    root: PathBuf,
}

impl World {
    /// A host with git configured and an empty `onevcs` state root.
    pub fn new() -> Self {
        let directory = tempfile::tempdir().expect("a scratch directory");
        // Canonical, because `register` records a checkout by its real path and a
        // path rule is matched against that. On a host whose temporary directory is
        // reached through a symlink — macOS's `/var` is one — a journey built on the
        // uncanonical name would write a rule that silently matches nothing, which
        // is the fixture disagreeing with the tool rather than a finding.
        // Plain rather than verbatim on Windows, where `canonicalize` answers in the
        // `\\?\` namespace: a path an operator types is the plain one.
        let root = crate::support::plain_path(
            std::fs::canonicalize(directory.path()).expect("a canonical scratch root"),
        );
        let world = Self {
            _directory: directory,
            root,
        };
        // `maintenance.auto` is off because git 2.47 and later follow every commit
        // with a detached `git maintenance run --auto`, which outlives the commit as an
        // orphan working in the checkout — and a `session close` that follows sees a
        // process inside its run root and rightly refuses. Whether it is still there
        // is a race the journey did not set out to run.
        //
        // On Windows `core.autocrlf` is off too: Git for Windows' own system
        // configuration turns it on, so a file checked out of a commit would read back
        // with line endings it was never written with, and a journey comparing what a
        // session continued against what it wrote would be comparing that conversion.
        let line_endings = if cfg!(windows) {
            "[core]\n\tautocrlf = false\n"
        } else {
            ""
        };
        std::fs::write(
            world.path(".gitconfig"),
            format!(
                "[user]\n\tname = Journey\n\temail = journey@example.invalid\n\
                 [init]\n\tdefaultBranch = main\n[commit]\n\tgpgsign = false\n\
                 [advice]\n\tdetachedHead = false\n[maintenance]\n\tauto = false\n\
                 {line_endings}"
            ),
        )
        .expect("a git configuration");
        world
    }

    /// A path under this host's scratch root.
    pub fn path(&self, relative: impl AsRef<Path>) -> PathBuf {
        self.root.join(relative)
    }

    /// The state root every `onevcs` invocation in this world shares.
    pub fn home(&self) -> PathBuf {
        self.path(".onevcs")
    }

    /// Where this host keeps its session records.
    pub fn sessions_dir(&self) -> PathBuf {
        self.home().join("sessions")
    }

    /// Leave a session record on this host that this build will not read, and say
    /// where it is.
    ///
    /// A record a build wrote that a later one refuses, a write a full disk cut in
    /// half, a file an operator edited: no verb of this crate produces one, which is
    /// why a journey writes it. What runs over it is the real binary and the real
    /// reader, and `pool.rs` stages a broken *slot* record the same way.
    // llmlint: ignore-block[tests_mirror_real_usage] see the paragraph above: a record
    // on disk that will not parse is reachable through no interface of this crate, and
    // writing one is the only way a journey can put the real reader in front of one.
    pub fn unreadable_record(&self) -> PathBuf {
        let path = self.sessions_dir().join("s-unreadable-record.json");
        std::fs::create_dir_all(self.sessions_dir()).expect("a session directory");
        std::fs::write(&path, "not a session record\n").expect("a record this build refuses");
        path
    }
    // llmlint: ignore-end[tests_mirror_real_usage]

    /// Run `act` with the session directory listable by nobody, and put its mode
    /// back afterwards.
    ///
    /// The **host** is arranged rather than the tool: a real mode on a real
    /// directory, so the binary's own `read_dir` leaves the process, crosses the
    /// VFS, and comes back `EACCES` exactly as it would on a directory an operator
    /// or a container had closed. There is no product interface that makes a
    /// directory unlistable, and that is the whole premise of the journeys that use
    /// this — every assertion around it goes through the compiled binary.
    // llmlint: ignore-block[tests_mirror_real_usage] see the paragraph above: a
    // directory this host will not list is a fact about the host, reachable by no
    // verb of this crate, and `sweep.rs` already arranges several the same way. What
    // is driven over it is the real CLI.
    #[cfg(unix)]
    pub fn with_unreadable_records<T>(&self, act: impl FnOnce() -> T) -> T {
        use std::os::unix::fs::PermissionsExt;

        let directory = self.sessions_dir();
        let original = std::fs::metadata(&directory)
            .unwrap_or_else(|e| panic!("{} is there to close: {e}", directory.display()))
            .permissions();
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o000))
            .expect("this host closes its own scratch directory");
        // The premise, checked here rather than left for an assertion to read as the
        // behaviour under test: a host running as root would list it anyway, and the
        // journey would then pass without ever having built what it is about.
        assert!(
            std::fs::read_dir(&directory).is_err(),
            "the premise: {} is unlistable to this user. It is not — this suite must              not run as a user the mode does not bind.",
            directory.display()
        );
        let outcome = act();
        std::fs::set_permissions(&directory, original).expect("the records are readable again");
        outcome
    }
    // llmlint: ignore-end[tests_mirror_real_usage]

    /// The `onevcs` binary, pointed at this world.
    pub fn onevcs(&self) -> assert_cmd::Command {
        assert_cmd::Command::from_std(self.onevcs_std())
    }

    /// The same invocation as a plain [`std::process::Command`], for the journeys
    /// that have to own how it is spawned.
    ///
    /// `assert_cmd` runs a command to completion and hands back what it wrote, which
    /// is what nearly every journey here wants. One does not: holding the real
    /// binary at a point in its life needs its streams and its handle, and both are
    /// this type's rather than that one's.
    pub fn onevcs_std(&self) -> std::process::Command {
        let mut command =
            std::process::Command::cargo_bin("onevcs").expect("the binary must be built");
        command
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", &self.root)
            .env("ONEVCS_HOME", self.home())
            // The journeys of what a read derives count its derivation; only
            // `decisions.rs` is about the record that would otherwise serve them.
            .env("ONEVCS_DECISION_RECORD", "off")
            // Journeys must not wait out a production bound when something is
            // genuinely stuck; each one that tests a bound sets its own.
            .env("ONEVCS_LOCK_TIMEOUT_SECONDS", "60")
            .env("ONEVCS_CHECKS_POLL_SECONDS", "0.02")
            .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "20")
            .env("ONEVCS_GH", self.path("bin/gh"))
            .env("ONEVCS_FAKE_GH_STATE", self.path("gh-state"))
            .current_dir(&self.root);
        keep_what_windows_runs_on(&mut command);
        // The one inherited variable: a coverage run tells the instrumented binary
        // where to write its profile. Cleared, it falls back to the working
        // directory — which for the commands that run inside a checkout is a stray
        // file in a tree these journeys assert is clean.
        if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
            command.env("LLVM_PROFILE_FILE", profile);
        }
        command
    }

    /// A shell in this world, for running a command *as it was printed*.
    ///
    /// The refusals this tool writes end in an invocation an operator pastes, and
    /// pasting it means a shell reads the quoting. Handing the words to the binary
    /// directly would prove the arguments and skip the thing under test.
    #[cfg(unix)]
    pub fn shell(&self, command: &str) -> assert_cmd::Command {
        let mut path = std::ffi::OsString::from(crate::support::binary_dir());
        path.push(":");
        path.push(std::env::var_os("PATH").unwrap_or_default());
        let mut spawned = std::process::Command::new("bash");
        spawned
            .arg("-c")
            .arg(command)
            .env_clear()
            .env("PATH", path)
            .env("HOME", &self.root)
            .env("ONEVCS_HOME", self.home())
            .env("ONEVCS_DECISION_RECORD", "off")
            .env("ONEVCS_LOCK_TIMEOUT_SECONDS", "60")
            .env("ONEVCS_CHECKS_POLL_SECONDS", "0.02")
            .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "20")
            .env("ONEVCS_GH", self.path("bin/gh"))
            .env("ONEVCS_FAKE_GH_STATE", self.path("gh-state"))
            .current_dir(&self.root);
        if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
            spawned.env("LLVM_PROFILE_FILE", profile);
        }
        assert_cmd::Command::from_std(spawned)
    }

    /// Every advisory lock file this world's state root holds so far.
    ///
    /// A lock is named after a digest of what it guards, so which one guards a
    /// given run root is read off *when it appears* rather than recomputed here. The
    /// locks session records are written under live in a directory of their own and
    /// are not among these.
    pub fn locks(&self) -> BTreeSet<PathBuf> {
        std::fs::read_dir(self.home().join("locks"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_file())
            .collect()
    }

    /// How many tickets the merge queue of any identity is holding right now.
    ///
    /// The queue's own state file, which is where a waiter's ticket appears the
    /// moment it starts waiting — before it is at the head, and therefore before it
    /// has emitted anything. A journey about contention has to be able to see that
    /// the contention happened rather than infer it from how long something took.
    /// A queue that has not been taken yet has no file, which is nought tickets;
    /// one that is there and unreadable is a finding rather than nought, since a
    /// journey waiting on this would otherwise wait out its bound and report the
    /// wait instead of the reason.
    pub fn queued_tickets(&self) -> usize {
        let directory = self.home().join("locks");
        let entries = match std::fs::read_dir(&directory) {
            Ok(entries) => entries,
            // Nothing has taken a lock yet, which is nought tickets. Every other
            // failure is loud, here and below: answering nought for a directory
            // nobody could read would leave a journey waiting on this to wait out
            // its bound and then report the wait instead of the reason.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return 0,
            Err(e) => panic!(
                "the lock directory {} is readable: {e}",
                directory.display()
            ),
        };
        let mut tickets = 0;
        for entry in entries {
            let entry = entry.unwrap_or_else(|e| {
                panic!("every entry of {} is readable: {e}", directory.display())
            });
            if !entry.file_name().to_string_lossy().starts_with("queue-") {
                continue;
            }
            let path = entry.path();
            let raw = std::fs::read_to_string(&path).unwrap_or_else(|e| {
                panic!("the queue state at {} is readable: {e}", path.display())
            });
            let state: serde_json::Value = serde_json::from_str(&raw)
                .unwrap_or_else(|e| panic!("the queue state at {} is JSON: {e}", path.display()));
            tickets += state["tickets"]
                .as_array()
                .unwrap_or_else(|| {
                    panic!("the queue state at {} lists its tickets", path.display())
                })
                .len();
        }
        tickets
    }

    /// Wait for a condition a concurrent journey has to reach, or fail saying so.
    ///
    /// Bounded and loud: a journey that waits forever reports nothing, and one that
    /// sleeps a fixed time and hopes is the flake this exists to replace.
    ///
    /// The condition is `FnMut` so that a waiter can ask something of its own state
    /// on every turn — whether the process it is waiting on is still running, say,
    /// which is the difference between a timeout that names a cause and one that
    /// reports a minute of nothing having happened.
    pub fn until(what: &str, condition: impl FnMut() -> bool) {
        crate::support::until(what, condition);
    }

    /// Hold one of this world's advisory locks exclusively, exactly as a second
    /// `onevcs` working inside that run root does. Released when the file is dropped.
    pub fn occupy(lock: &Path) -> std::fs::File {
        let file = open_lock(lock);
        assert!(
            FileExt::try_lock_exclusive(&file).expect("the lock is takeable"),
            "nothing else may hold {} when a journey occupies it",
            lock.display()
        );
        file
    }

    /// Hold one *shared*, which is the mode a session's occupancy lease is taken in.
    ///
    /// The distinction matters to anything that reads occupancy: shared holders are
    /// compatible with each other, so only an exclusive take answers "is anybody in
    /// here", and a journey that held the lock exclusively would be answered by a
    /// probe that merely asked for a shared one.
    pub fn occupy_shared(lock: &Path) -> std::fs::File {
        let file = open_lock(lock);
        assert!(
            FileExt::try_lock_shared(&file).expect("the lock is takeable"),
            "a shared lease on {} is takeable when nothing holds it exclusively",
            lock.display()
        );
        file
    }

    /// Run real git, requiring it to succeed.
    pub fn git(&self, cwd: &Path, args: &[&str]) -> String {
        self.git_env(cwd, &[], args)
    }

    /// Run real git, whatever it says.
    pub fn git_raw(&self, cwd: &Path, args: &[&str]) -> std::process::Output {
        self.git_raw_env(cwd, &[], args)
    }

    /// The same with variables set for that one invocation.
    ///
    /// Only how a journey can pin the clock a commit records: git takes the committer
    /// date from the environment and from nowhere else, and two commits made in the
    /// same second cannot show which of two copies a date belongs to.
    pub fn git_raw_env(
        &self,
        cwd: &Path,
        env: &[(&str, &str)],
        args: &[&str],
    ) -> std::process::Output {
        let mut command = Command::new("git");
        command
            // A journey may replace .gitconfig to exercise filters. Fixture
            // commits still need an explicit identity, never host auto-detection.
            .args([
                "-c",
                "user.useConfigOnly=true",
                "-c",
                "user.name=Journey",
                "-c",
                "user.email=journey@example.invalid",
            ])
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", &self.root);
        keep_what_windows_runs_on(&mut command);
        for (name, value) in env {
            command.env(name, value);
        }
        command.output().expect("git must be installed")
    }

    /// Real git with those variables set, requiring it to succeed.
    pub fn git_env(&self, cwd: &Path, env: &[(&str, &str)], args: &[&str]) -> String {
        let output = self.git_raw_env(cwd, env, args);
        assert!(
            output.status.success(),
            "git {} failed in {}:\n{}{}",
            args.join(" "),
            cwd.display(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    /// A real bare origin with one commit on `main`, and its clone URL.
    pub fn bare_origin(&self, name: &str) -> PathBuf {
        let seed = self.path(format!("seed-{name}"));
        std::fs::create_dir_all(&seed).expect("a seed directory");
        self.git(&seed, &["init", "-q", "-b", "main"]);
        std::fs::write(seed.join("README.md"), "# origin\n").expect("a seed file");
        self.git(&seed, &["add", "-A"]);
        self.git(&seed, &["commit", "-q", "-m", "chore: seed the repository"]);

        let origin = self.path(format!("{name}.git"));
        self.git(
            &self.root,
            &["init", "-q", "--bare", &origin.to_string_lossy()],
        );
        self.git(
            &seed,
            &["remote", "add", "origin", &origin.to_string_lossy()],
        );
        self.git(&seed, &["push", "-q", "origin", "main"]);
        std::fs::remove_dir_all(&seed).expect("the seed is disposable");
        // A non-bare receiver would refuse the publication push; a bare one is what
        // an origin is.
        origin
    }

    /// Clone an origin into this world and return the checkout.
    pub fn clone_of(&self, origin: &Path, name: &str) -> PathBuf {
        let checkout = self.path(name);
        self.git(
            &self.root,
            &[
                "clone",
                "-q",
                &origin.to_string_lossy(),
                &checkout.to_string_lossy(),
            ],
        );
        checkout
    }

    /// Commit a file on a branch of a checkout.
    pub fn commit_file(&self, checkout: &Path, file: &str, contents: &str, subject: &str) {
        std::fs::write(checkout.join(file), contents).expect("a file to commit");
        self.git(checkout, &["add", "-A"]);
        self.git(checkout, &["commit", "-q", "-m", subject]);
    }

    /// Install an executable `pre-push` hook running `body`.
    pub fn install_pre_push(&self, checkout: &Path, body: &str) -> PathBuf {
        self.install_hook(checkout, "pre-push", &format!("set -euo pipefail\n{body}"))
    }

    /// Install an executable `commit-msg` hook running `body`.
    ///
    /// The repository's own subject policy, stated the way a repository states one:
    /// git hands this hook the path to a file holding the message, so `$1` is what
    /// the body reads.
    pub fn install_commit_msg(&self, checkout: &Path, body: &str) -> PathBuf {
        self.install_hook(
            checkout,
            "commit-msg",
            &format!("set -euo pipefail\n{body}"),
        )
    }

    /// Install an executable hook of `name` in this checkout's hooks directory,
    /// which is what `core.hooksPath` is pointed at.
    pub fn install_hook(&self, checkout: &Path, name: &str, body: &str) -> PathBuf {
        let hooks = self.path(format!(
            "hooks-{}",
            checkout.file_name().unwrap_or_default().to_string_lossy()
        ));
        std::fs::create_dir_all(&hooks).expect("a hooks directory");
        let hook = hooks.join(name);
        write_script(&hook, &format!("#!/usr/bin/env bash\n{body}\n"));
        self.git(
            checkout,
            &["config", "core.hooksPath", &hooks.to_string_lossy()],
        );
        hook
    }

    /// Install a `commit-msg` hook git would run and no host can execute.
    ///
    /// Executable, and its interpreter does not exist — the shape of a hook that
    /// fails for a reason other than turning a message down.
    pub fn install_unrunnable_commit_msg(&self, checkout: &Path) -> PathBuf {
        let hook = self.install_commit_msg(checkout, "true");
        std::fs::write(&hook, "#!/nonexistent/interpreter\ntrue\n")
            .expect("a hook with no interpreter");
        hook
    }

    /// Install an executable `pre-receive` hook on a bare origin, running `body`.
    ///
    /// The remote's own refusal, which is a different thing from a `pre-push` one:
    /// this one is reached only after git has negotiated the ref, so git reports it
    /// per ref — as the host's policy, a protected branch, or a server-side check
    /// would be reported.
    pub fn install_pre_receive(&self, origin: &Path, body: &str) {
        let hook = origin.join("hooks/pre-receive");
        std::fs::create_dir_all(origin.join("hooks")).expect("a hooks directory");
        write_script(
            &hook,
            &format!("#!/usr/bin/env bash\nset -euo pipefail\n{body}\n"),
        );
    }

    /// Install the program that answers as `gh` for one origin.
    pub fn install_fake_host(&self, origin: &Path) {
        let bin = self.path("bin");
        std::fs::create_dir_all(&bin).expect("a bin directory");
        std::fs::create_dir_all(self.path("gh-state")).expect("a host state directory");
        std::fs::write(
            self.path("gh-state/origin"),
            origin.to_string_lossy().as_bytes(),
        )
        .expect("the host must know which origin it merges into");
        write_script(&bin.join("gh"), FAKE_GH);
        #[cfg(windows)]
        std::fs::copy(gh_launcher(), bin.join("gh.exe"))
            .expect("the launcher that runs the substituted host on Windows");
    }

    /// Install the program that answers as `gh` for one of several repositories this
    /// world hosts: `slug` (`owner/name`) gets its own origin and its own change
    /// requests, numbered from 1 as GitHub numbers each repository's, and every call
    /// naming it with `--repo` is answered from them. The first repository installed
    /// is also the one a call naming none is answered for.
    pub fn install_fake_host_for(&self, slug: &str, origin: &Path) {
        if !self.path("gh-state/origin").exists() {
            self.install_fake_host(origin);
        }
        let state = self.host_state(Some(slug));
        std::fs::create_dir_all(&state).expect("a repository's host state");
        std::fs::write(state.join("origin"), origin.to_string_lossy().as_bytes())
            .expect("the host must know which origin this repository merges into");
    }

    /// Where the substituted host keeps one repository's change requests: `slug`'s own,
    /// or the world's single repository's for `None`.
    pub fn host_state(&self, slug: Option<&str>) -> PathBuf {
        match slug {
            Some(slug) => self.path("gh-state/repos").join(slug),
            None => self.path("gh-state"),
        }
    }

    // llmlint: ignore-block[tests_mirror_real_usage] what a host holds about a change
    // request nobody on this host opened — one merged long ago, or one somebody closed —
    // is the substituted host's input, written in the same records its own `pr create`
    // and `pr merge` write, exactly as `close_change_request` writes `closed-<n>`. The
    // behaviour under test is what `onevcs` concludes from what the host then answers.
    /// Make change request `number` of `slug` hold exactly `fields` — `PR_STATE`,
    /// `PR_HEAD`, `PR_HEAD_SHA`, `PR_MERGE_COMMIT` and the rest — over whatever it held.
    pub fn host_change_request_in(&self, slug: &str, number: usize, fields: &[(&str, &str)]) {
        let path = self.host_state(Some(slug)).join(format!("pr-{number}.env"));
        let mut lines: Vec<String> = std::fs::read_to_string(&path)
            .unwrap_or_default()
            .lines()
            .filter(|line| {
                !fields
                    .iter()
                    .any(|(key, _)| line.starts_with(&format!("{key}=")))
            })
            .map(str::to_owned)
            .collect();
        for (key, value) in fields {
            lines.push(format!("{key}='{value}'"));
        }
        std::fs::write(&path, format!("{}\n", lines.join("\n")))
            .expect("a change request's record");
        let title = self
            .host_state(Some(slug))
            .join(format!("pr-{number}.title"));
        if !title.exists() {
            std::fs::write(title, "a change request\n").expect("its title");
            std::fs::write(
                self.host_state(Some(slug))
                    .join(format!("pr-{number}.body")),
                "\n",
            )
            .expect("its body");
        }
    }

    /// Somebody closes change request `number` of `slug` without merging it.
    pub fn close_change_request_in(&self, slug: &str, number: usize) {
        std::fs::write(
            self.host_state(Some(slug)).join(format!("closed-{number}")),
            "",
        )
        .expect("a change request somebody closed without merging it");
    }
    // llmlint: ignore-end[tests_mirror_real_usage]

    /// What the substituted host says one repository's visibility is: `public`,
    /// `private`, `internal`, or `refuse` for a host that will not say. A repository it
    /// has been told nothing about is one it will not say about either.
    pub fn host_visibility(&self, slug: &str, visibility: &str) {
        let answer = self.path("gh-state/visibility").join(slug);
        std::fs::create_dir_all(answer.parent().expect("an owner directory"))
            .expect("a visibility directory");
        std::fs::write(answer, visibility).expect("the host's visibility answer");
    }

    /// What the substituted host's GraphQL API says one repository's visibility is,
    /// once its REST read went unanswered: `PUBLIC`, `PRIVATE`, `INTERNAL`, `fieldless`
    /// for an answer without it, `refuse` for a repository the credential cannot see,
    /// or `rate-limited`. A repository it has been told nothing about is rate limited
    /// there too.
    pub fn host_graphql_visibility(&self, slug: &str, visibility: &str) {
        let answer = self.path("gh-state/graphql-visibility").join(slug);
        std::fs::create_dir_all(answer.parent().expect("an owner directory"))
            .expect("a GraphQL visibility directory");
        std::fs::write(answer, visibility).expect("the GraphQL visibility answer");
    }

    /// What the substituted host reports as a change request's checks.
    ///
    /// One `|`-separated row per check: name, status, conclusion, and whether it
    /// is required. Not a tab — bash's `read` collapses runs of IFS *whitespace*
    /// however IFS is set, which silently eats a check with no conclusion yet.
    /// The host renders its rollup from this and decides whether a merge may
    /// proceed from the same rows, so what it reports and what it acts on cannot
    /// disagree.
    pub fn host_checks(&self, checks: &[Check]) {
        self.write_rows("gh-state/checks.rows", checks);
    }

    /// What the substituted host's clock reads when it merges a change request: the
    /// `mergedAt` it reports for every merge from now on, so a journey can tell the
    /// time GitHub says a change landed from the moment anything observed it. Unset,
    /// the host merges at the real time.
    // Only the Linux-only `gate_runs` journeys read a merge time.
    #[cfg(target_os = "linux")]
    pub fn host_merge_clock(&self, at: &str) {
        std::fs::create_dir_all(self.path("gh-state")).expect("a host state directory");
        std::fs::write(self.path("gh-state/merge-clock"), at).expect("a merge clock");
    }

    /// The issues change request `number` closes, as the substituted host's
    /// `closingIssuesReferences` answers them — each `owner/name#number`, in this order.
    /// Unset, it closes none. Written before or after the change request is opened, as
    /// GitHub links an issue from a body or by hand at either moment.
    pub fn host_closes(&self, number: usize, issues: &[&str]) {
        std::fs::create_dir_all(self.path("gh-state")).expect("a host state directory");
        std::fs::write(
            self.path(format!("gh-state/closes-{number}")),
            issues
                .iter()
                .map(|issue| format!("{issue}\n"))
                .collect::<String>(),
        )
        .expect("the issues a change request closes");
    }

    /// Make the substituted host refuse every read that asks which issues a change
    /// request closes, `how` the substituted `gh` spells it: `permission` (GitHub
    /// refusing a credential the whole call, naming the field), `unknown-field` (a `gh`
    /// predating the field), `unrelated` (a failure naming nothing of the field), or
    /// `fallback-too` (refused naming the field, and the read without it failing too).
    pub fn refuse_closing_references(&self, how: &str) {
        std::fs::create_dir_all(self.path("gh-state")).expect("a host state directory");
        std::fs::write(self.path("gh-state/refuse-closing-references"), how)
            .expect("a refused read of the closing issues");
    }

    /// What the substituted host's **classic** branch protection requires on the
    /// base, which is the second of the two ways GitHub protects a branch and the one
    /// a credential may be refused. Unset, the branch has no classic protection —
    /// which GitHub answers as `Branch not protected`, a 404 that is an answer — and
    /// set to nothing it is protected and requires no check.
    pub fn host_classic_protection(&self, contexts: &[&str]) {
        std::fs::create_dir_all(self.path("gh-state")).expect("a host state directory");
        std::fs::write(
            self.path("gh-state/classic-protection"),
            contexts
                .iter()
                .map(|context| format!("{context}\n"))
                .collect::<String>(),
        )
        .expect("a classic branch protection");
    }

    /// Make one of the substituted host's protection sources — `"rulesets"` or
    /// `"classic"` — require a branch to be up to date with its base before it merges,
    /// which is GitHub's `strict`. Unset, no source requires it; any other source is
    /// one the stand-in cannot answer, and is refused here.
    pub fn host_requires_up_to_date(&self, source: &str) {
        assert!(
            matches!(source, "rulesets" | "classic"),
            "a protection source is `rulesets` or `classic`, not {source:?}"
        );
        std::fs::create_dir_all(self.path("gh-state")).expect("a host state directory");
        std::fs::write(self.path("gh-state/up-to-date"), source)
            .expect("a protection source requiring an up-to-date branch");
    }

    /// Make the substituted repository disallow auto-merge: GitHub's GraphQL
    /// `repository.autoMergeAllowed` says so, and arming a change to merge itself is
    /// refused, as GitHub refuses it.
    pub fn disallow_auto_merge(&self) {
        std::fs::create_dir_all(self.path("gh-state")).expect("a host state directory");
        std::fs::write(self.path("gh-state/auto-merge-unavailable"), "")
            .expect("a repository that does not allow auto-merge");
    }

    /// Make the substituted host refuse the GraphQL read of whether the repository
    /// allows auto-merge, as a credential GitHub will not show the repository to is
    /// refused.
    pub fn refuse_auto_merge_read(&self) {
        std::fs::create_dir_all(self.path("gh-state")).expect("a host state directory");
        std::fs::write(self.path("gh-state/refuse-auto-merge-read"), "")
            .expect("a host that will not describe the repository");
    }

    /// Make the substituted host answer the GraphQL read of whether the repository
    /// allows auto-merge without the field that says.
    pub fn answer_auto_merge_without_the_field(&self) {
        std::fs::create_dir_all(self.path("gh-state")).expect("a host state directory");
        std::fs::write(self.path("gh-state/auto-merge-read-fieldless"), "")
            .expect("a host that answers without the auto-merge setting");
    }

    /// What the substituted host reports once it has been asked for its check
    /// rollup `after` times, so a journey can drive a check that *moves* while a
    /// publication watches it.
    ///
    /// Counted in readings rather than timed, because a race a journey cannot state
    /// is a journey that fails on a slow machine. `1` is "from the second reading
    /// on", which is the smallest thing a watcher can observe moving.
    pub fn host_checks_after(&self, after: usize, then: &[Check]) {
        self.write_rows("gh-state/checks.rows.next", then);
        std::fs::write(self.path("gh-state/checks-flip-after"), after.to_string())
            .expect("a call count the rollup changes after");
    }

    /// Whether the substituted host can merge a change request into its base, as
    /// GitHub says it: `mergeable` and `mergeStateStatus`, e.g. `("CONFLICTING",
    /// "DIRTY")`. Unset, every change merges cleanly. The host lands a held change
    /// only while it reports `MERGEABLE`, as GitHub does.
    pub fn host_mergeability(&self, mergeable: &str, state: &str) {
        std::fs::create_dir_all(self.path("gh-state")).expect("a host state directory");
        std::fs::write(
            self.path("gh-state/mergeable"),
            format!("{mergeable} {state}\n"),
        )
        .expect("a mergeability");
    }

    /// What the substituted host reports as a change request's mergeability from the
    /// reading of the rollup `after` the way [`host_checks_after`](Self::host_checks_after)
    /// counts it — so a journey can move the checks and the base at one reading.
    pub fn host_mergeability_after(&self, after: usize, mergeable: &str, state: &str) {
        std::fs::create_dir_all(self.path("gh-state")).expect("a host state directory");
        std::fs::write(
            self.path("gh-state/mergeable.next"),
            format!("{mergeable} {state}\n"),
        )
        .expect("a mergeability");
        std::fs::write(
            self.path("gh-state/mergeable-flip-after"),
            after.to_string(),
        )
        .expect("a call count the mergeability changes after");
    }

    /// What the substituted host reports once a change request has been lifted out of
    /// its draft — the run a workflow that skips drafts starts on `ready_for_review`.
    pub fn host_checks_after_ready(&self, then: &[Check]) {
        self.write_rows("gh-state/checks.rows.after-ready", then);
    }

    /// The workflow runs the substituted host reports on a change request's head, one
    /// `(name, status, conclusion)` each, as GitHub's "List workflow runs for a
    /// repository" lists them. Unset, a head carries one completed run.
    pub fn host_workflow_runs(&self, runs: &[WorkflowRun<'_>]) {
        self.write_activity("gh-state/runs.rows", &workflow_runs(runs));
    }

    /// Rows the substituted host reads exactly as given, at `gh-state/<at>`: a check
    /// as `name|status|conclusion|required|kind|run|started`, or a workflow run as
    /// `name|status|conclusion` — for a journey that needs a check's run or its start,
    /// which the typed writers above leave to the host.
    pub fn host_rows(&self, at: &str, rows: &[&str]) {
        let path = self.path("gh-state").join(at);
        std::fs::create_dir_all(path.parent().expect("a directory")).expect("a host directory");
        let text: String = rows.iter().map(|row| format!("{row}\n")).collect();
        std::fs::write(path, text).expect("a host's rows");
    }

    /// The workflow file `.github/workflows/<name>.yml` as the substituted host hands
    /// it over at any commit — the file a run named `name` ran from.
    pub fn host_workflow_file(&self, name: &str, text: &str) {
        let dir = self.path("gh-state/workflows");
        std::fs::create_dir_all(&dir).expect("a workflows directory");
        std::fs::write(dir.join(format!("{name}.yml")), text).expect("a workflow file");
    }

    /// The check suites the substituted host reports on a change request's head, one
    /// `(app, status, conclusion, latest_check_runs_count)` each, as GitHub's "List
    /// check suites for a Git reference" lists them. Unset, a head carries none.
    pub fn host_check_suites(&self, suites: &[CheckSuite<'_>]) {
        self.write_activity("gh-state/suites.rows", &check_suites(suites));
    }

    /// One phase of a repository's CI, from the reading of the rollup after the
    /// `after`-th on: its checks, and — where given — the workflow runs and check
    /// suites on the head. The latest phase passed stands in for every earlier one and
    /// for what [`host_checks`](Self::host_checks) and its siblings set, so a journey
    /// states each step of a run rather than racing it.
    pub fn host_phase(
        &self,
        after: usize,
        checks: &[Check],
        runs: Option<&[WorkflowRun<'_>]>,
        suites: Option<&[CheckSuite<'_>]>,
    ) {
        let dir = format!("gh-state/timeline/{after}");
        std::fs::create_dir_all(self.path(&dir)).expect("a phase directory");
        self.write_rows(&format!("{dir}/checks.rows"), checks);
        if let Some(runs) = runs {
            self.write_activity(&format!("{dir}/runs.rows"), &workflow_runs(runs));
        }
        if let Some(suites) = suites {
            self.write_activity(&format!("{dir}/suites.rows"), &check_suites(suites));
        }
    }

    /// Add commit statuses to the rows at `at` — the repository's, or a phase's — one
    /// `(context, state, required)` each, `state` being `pending`, `success`,
    /// `failure` or `error`. GitHub's rollup reports each as a `StatusContext`.
    pub fn host_commit_statuses(&self, at: &str, statuses: &[(&str, &str, bool)]) {
        let rows: String = statuses
            .iter()
            .map(|(context, state, required)| {
                let (status, conclusion) = if *state == "pending" {
                    ("pending", "")
                } else {
                    ("completed", *state)
                };
                format!("{context}|{status}|{conclusion}|{required}|status\n")
            })
            .collect();
        let path = self.path(at);
        let mut existing = std::fs::read_to_string(&path).unwrap_or_default();
        existing.push_str(&rows);
        std::fs::write(path, existing).expect("a check rollup");
    }

    fn write_activity(&self, at: &str, rows: &str) {
        std::fs::create_dir_all(self.path("gh-state")).expect("a host state directory");
        std::fs::write(self.path(at), rows).expect("a listing of work on a head");
    }

    /// Make the substituted host go on reporting the commit it already had for a
    /// change request until it has been asked for its rollup `after` times.
    ///
    /// What a host that has not yet processed a push looks like from outside, and
    /// the state the defect this guards against lives in: GitHub records a change
    /// request's head — and renders its rollup from that head's checks — when it
    /// processes the push rather than when the push returns, so a branch re-pushed
    /// moments ago reports the *previous* head and the previous head's checks, and
    /// answers about the commit that was just pushed only afterwards.
    ///
    /// Counted in readings rather than timed, for the same reason
    /// [`World::host_checks_after`] is: a race a journey cannot state is a journey
    /// that fails on a slow machine. Unset, the host never notices — which is a
    /// change request whose head it recorded once and no push has moved since.
    pub fn host_notices_the_push_after(&self, after: usize) {
        std::fs::create_dir_all(self.path("gh-state")).expect("a host state directory");
        std::fs::write(self.path("gh-state/head-noticed-after"), after.to_string())
            .expect("a reading count the host notices the push after");
    }

    /// Something that happens on the substituted host at the `reading`-th request for
    /// a rollup, before that request is answered: `script` runs once, under `bash`, with
    /// `ORIGIN` naming the bare origin. Counted in readings for the reason
    /// [`World::host_checks_after`] is — a journey states the moment a branch or a base
    /// moves between two reads instead of racing for it.
    pub fn host_acts_at_reading(&self, reading: usize, script: &str) {
        std::fs::create_dir_all(self.path("gh-state/on-reading"))
            .expect("a directory of scripted host actions");
        std::fs::write(self.path(format!("gh-state/on-reading/{reading}")), script)
            .expect("a scripted host action");
    }

    fn write_rows(&self, at: &str, checks: &[Check]) {
        let rows: String = checks
            .iter()
            .map(|check| {
                format!(
                    "{}|{}|{}|{}\n",
                    check.name,
                    check.status,
                    check.conclusion.unwrap_or(""),
                    if check.required { "true" } else { "false" }
                )
            })
            .collect();
        std::fs::create_dir_all(self.path("gh-state")).expect("a host state directory");
        std::fs::write(self.path(at), rows).expect("a check rollup");
    }

    /// Make the substituted host answer in a shape it has no business answering in.
    ///
    /// `no-head` drops the commit a change request's checks are reported against,
    /// `no-number` drops its identifier, `rollup-not-a-list` answers about its
    /// checks with something that is not a list of them, `no-state` will not say
    /// whether it is open or merged, and `no-url` / `url-names-no-change` print
    /// something other than a change request's URL when one is opened.
    ///
    /// Two are about where the job that ran a check is, which its log is asked for by:
    /// `no-job` reports every check run with no address at all, `jobless-link` with a
    /// details URL that is not a job's, `foreign-job` with a third-party CI's own job
    /// page, `other-repository-job` with another repository's job, and `unnumbered-run`
    /// and `unnumbered-job` with a job page whose run or job is not a number.
    ///
    /// `checks-refused` is a credential that can read no check source at all, and
    /// the `actions-only` family is the one this crate's real tier runs under: a
    /// fine-grained token, which GitHub will not let resolve a check run under any
    /// permission and which therefore reads the Actions API and the repository's
    /// rulesets or nothing. `actions-only-truncated` has the Actions listing hold
    /// entries back, `actions-only-rules-not-a-list` answers about the rulesets with
    /// something that is not a list of them, and `actions-only-rules-unsaid` names a
    /// ruleset that requires status checks and will not say which.
    ///
    /// Two more are about the commit a check says it is attached to, one per source:
    /// `head-not-a-commit` answers a check run's own `head_sha` with something that
    /// is not a commit hash, and `actions-only-run-head-not-a-commit` does the same to
    /// a workflow run's, and `checks-headless` answers check runs whose records name
    /// no commit at all. Both are host-supplied text a publication
    /// goes on to compare against the commit it pushed, so neither may be taken on
    /// trust.
    ///
    /// `no-draft-state` answers a change request without the field that says whether
    /// the change request is a draft, which is what a host that will not say looks
    /// like — never the same thing as a host saying it is not one. `no-description`
    /// answers one without the change request's body, which is likewise a host that
    /// will not say rather than a change request with an empty one. `no-mergeable`
    /// answers one without `mergeable`, which is a host that will not say whether the
    /// change can merge — neither a conflict nor a clean merge.
    ///
    /// `no-base` lists change requests without the branch each is into, `bad-base` lists
    /// each into a name git would not accept, and
    /// `run-without-a-file` answers a workflow run's record with no workflow file.
    ///
    /// `classic-protection-refused` is a credential without administration rights
    /// meeting classic branch protection, which is every fine-grained token: the
    /// rulesets still answer, and that one source does not. An empty `shape` clears
    /// every one of these.
    pub fn answer_malformed(&self, shape: &str) {
        std::fs::write(self.path("gh-state/malformed"), shape)
            .expect("a host that answers in the wrong shape");
    }

    /// Make the substituted host refuse to say which of its checks block the merge.
    ///
    /// It answers about the checks themselves as usual and then declines the one
    /// question that decides whether a merge was gated: its rulesets say they require
    /// status checks and name none. Deliberately not the answer a repository that
    /// requires nothing gives: "none block" is an answer, and this is a refusal to
    /// answer.
    pub fn report_checks_that_do_not_say_if_they_block(&self) {
        std::fs::write(self.path("gh-state/partial-checks"), "")
            .expect("a host that answers partially");
    }

    /// Tell the substituted host that somebody closed a change request without
    /// merging it, which is an action on the host and no verb of this crate's.
    ///
    /// Said the way every other thing this world tells the host is said — a file
    /// the program reads — rather than by editing the record the host keeps of what
    /// it opened.
    // llmlint: ignore-block[tests_mirror_real_usage] there is no user-facing interface to
    // drive: closing a change request without merging it is something a *person* does on
    // GitHub, and this crate deliberately has no verb that closes one — so the only way a
    // journey can put the host in that state is to say so where this world says everything
    // else it tells the host. It is the same affordance as `host_checks`,
    // `answer_malformed`, and `refuse_check_logs` above, in the same directory, read by
    // the same program: the substituted host's *input* language, not its private record.
    // The behaviour under test is what `onevcs status` concludes from a host that reports
    // no open change request, and that conclusion is reached through the real binary.
    pub fn close_change_request(&self, number: usize) {
        std::fs::create_dir_all(self.path("gh-state")).expect("a host state directory");
        std::fs::write(self.path(format!("gh-state/closed-{number}")), "")
            .expect("a change request somebody closed without merging it");
    }
    // llmlint: ignore-end[tests_mirror_real_usage]

    /// Make the substituted host refuse to replace a change request's description.
    ///
    /// The one write to a change request's prose after it exists, declined: the
    /// credential may not edit it, or the host is having a bad day. Nothing is
    /// described, and the command has to say so rather than record a description the
    /// host never took.
    pub fn refuse_to_describe(&self) {
        std::fs::write(self.path("gh-state/refuse-edit"), "")
            .expect("a host that will not edit a change request")
    }

    /// Make the substituted host refuse to move a change request onto another base.
    ///
    /// The one write that keeps a head's change request on the base its publication
    /// resolved, declined: nothing is moved, and a publication must neither carry on
    /// as though it had been nor open a second change request in its place.
    pub fn refuse_to_retarget(&self) {
        std::fs::write(self.path("gh-state/refuse-retarget"), "")
            .expect("a host that will not move a change request")
    }

    /// Make the substituted host refuse to take a change out of its draft.
    ///
    /// The lift is the one call that turns work nobody may merge into work the host
    /// may land, so a host that declines it has not lifted anything — and the
    /// publication must say so rather than carry on as though it had.
    pub fn refuse_to_lift_a_draft(&self) {
        std::fs::write(self.path("gh-state/refuse-ready"), "")
            .expect("a host that will not lift a draft")
    }

    /// Let the substituted host act on its own clock, the way GitHub does between two
    /// calls nobody on this host made: a change request it was asked to hold until its
    /// checks pass lands the moment they are green.
    ///
    /// Asked the way any reader of the host asks it — a listing — and by nothing of this
    /// crate's, so no `onevcs` read has taken the landing up when this returns.
    pub fn let_the_host_act(&self) {
        let listed = Command::new(self.path("bin/gh"))
            .args(["pr", "list", "--json", "number"])
            .env("ONEVCS_FAKE_GH_STATE", self.path("gh-state"))
            .env("HOME", &self.root)
            .output()
            .expect("the substituted host runs");
        assert!(listed.status.success(), "the host answers: {listed:?}");
    }

    /// Do something on the host the way a person does it there, outside every verb of
    /// this crate: retarget a change request, lift it, or merge it by hand.
    ///
    /// Asked of the program that answers as `gh`, exactly as [`let_the_host_act`]
    /// asks it, so what the host holds afterwards is what that program records for the
    /// same call from anybody.
    ///
    /// [`let_the_host_act`]: Self::let_the_host_act
    pub fn on_the_host(&self, args: &[&str]) {
        let acted = Command::new(self.path("bin/gh"))
            .args(args)
            .env("ONEVCS_FAKE_GH_STATE", self.path("gh-state"))
            .env("HOME", &self.root)
            .output()
            .expect("the substituted host runs");
        assert!(
            acted.status.success(),
            "the host acts on {args:?}: {acted:?}"
        );
    }

    /// Make the substituted host accept a merge and then not perform it.
    pub fn accept_merges_without_performing_them(&self) {
        std::fs::write(self.path("gh-state/refuse-merge"), "")
            .expect("a host that says yes and does nothing");
    }

    /// Make the substituted host record no time for the merges it performs from now
    /// on, so it answers `mergedAt` as null for a change it has merged.
    // Only the Linux-only `gate_runs` journeys read a merge time.
    #[cfg(target_os = "linux")]
    pub fn host_keeps_no_merge_time(&self) {
        std::fs::create_dir_all(self.path("gh-state")).expect("a host state directory");
        std::fs::write(self.path("gh-state/no-merge-time"), "")
            .expect("a host that records no merge time");
    }

    /// Make the substituted host refuse to say when a change request merged, as a
    /// credential GitHub will not answer `mergedAt` for is refused; `allow` lifts it.
    // Only the Linux-only `gate_runs` journeys read a merge time.
    #[cfg(target_os = "linux")]
    pub fn refuse_merge_times(&self, refuse: bool) {
        let path = self.path("gh-state/refuse-merge-time");
        if refuse {
            std::fs::write(path, "").expect("a host that will not say when it merged");
        } else if path.exists() {
            std::fs::remove_file(path).expect("a host that says when it merged again");
        }
    }

    /// Make the substituted host unable to hand over a check's log.
    pub fn refuse_check_logs(&self) {
        std::fs::write(self.path("gh-state/no-logs"), "").expect("a host that keeps its logs");
    }

    /// What the job behind one check printed, which is what its log is.
    pub fn host_log(&self, check: &str, log: &str) {
        std::fs::create_dir_all(self.path("gh-state")).expect("a host state directory");
        std::fs::write(self.path(format!("gh-state/log-{check}.txt")), log).expect("a check log");
    }

    /// Make the substituted host guard its output the way a current `gh` does: a
    /// log carrying terminal escape sequences is refused unless the call asked for
    /// them.
    pub fn guard_terminal_escapes(&self) {
        std::fs::create_dir_all(self.path("gh-state")).expect("a host state directory");
        std::fs::write(self.path("gh-state/guards-escapes"), "")
            .expect("a host that guards its output");
    }

    /// Make the substituted host a `gh` from before that flag existed, which
    /// rejects it outright — the generation a workstation still has.
    pub fn reject_the_escape_flag(&self) {
        std::fs::create_dir_all(self.path("gh-state")).expect("a host state directory");
        std::fs::write(self.path("gh-state/no-escape-flag"), "")
            .expect("a host that has not heard of the flag");
    }

    /// The body one change request was opened with, as the host was given it.
    ///
    /// Read off the host's own state rather than off what a journey passed in, so
    /// what is asserted is what `gh pr create` was actually told. The program
    /// records it with a newline of `printf`'s own, which is taken back off here —
    /// one, exactly, so a body that ends in a blank line still reads as one.
    pub fn change_request_body(&self, number: usize) -> String {
        let path = self.path(format!("gh-state/pr-{number}.body"));
        let recorded = std::fs::read_to_string(&path).unwrap_or_else(|error| {
            panic!(
                "the host records the body of every change request it opens; {} is unreadable: \
                 {error}",
                path.display()
            )
        });
        recorded
            .strip_suffix('\n')
            .map_or(recorded.clone(), str::to_owned)
    }

    /// The checks the substituted host reports on one head commit, in place of the
    /// repository's: what a host carrying several change requests whose heads stand
    /// differently reports for each. The same rows as [`host_checks`](Self::host_checks).
    pub fn host_checks_on(&self, head: &str, checks: &[Check]) {
        std::fs::create_dir_all(self.path("gh-state/checks")).expect("a per-head checks directory");
        self.write_rows(&format!("gh-state/checks/{head}.rows"), checks);
    }

    /// What the substituted host declares a merge into `base` requires — exactly these
    /// names, which may be none — in place of the rows it marks required.
    pub fn host_requires_on(&self, base: &str, names: &[&str]) {
        std::fs::create_dir_all(self.path("gh-state/required")).expect("a requirements directory");
        let mut listed = names.join("\n");
        if !listed.is_empty() {
            listed.push('\n');
        }
        std::fs::write(self.path(format!("gh-state/required/{base}")), listed)
            .expect("a base's requirement");
    }

    /// Answer the standings read's declarations (`rulesets`, `branchProtectionRules`,
    /// `defaultBranchRef`) with `stated`'s keys in place of the derived ones — how a
    /// journey serves a host answer GitHub's schema would not.
    pub fn host_declarations(&self, stated: &serde_json::Value) {
        std::fs::create_dir_all(self.path("gh-state")).expect("a host state directory");
        std::fs::write(self.path("gh-state/declarations.json"), stated.to_string())
            .expect("the host's declarations");
    }

    /// Answer the standings read's alias for change request `number` with `stated`'s
    /// keys in place of the derived ones — how a journey serves a change request the
    /// host describes in a way GitHub's schema would not, or with checks of a kind the
    /// world's rows do not spell. `null` answers that key as `null`.
    pub fn host_pull_answer(&self, number: usize, stated: &serde_json::Value) {
        std::fs::create_dir_all(self.path("gh-state")).expect("a host state directory");
        std::fs::write(
            self.path(format!("gh-state/pull-{number}.json")),
            stated.to_string(),
        )
        .expect("the host's answer for one change request");
    }

    /// The substituted host's classic branch-protection rules, oldest first: each a
    /// branch pattern GitHub's own grammar spells (`main`, `release/*`, `**`) and the
    /// contexts it requires. GitHub applies exactly one of them to a branch.
    pub fn host_classic_rules(&self, rules: &[(&str, &[&str])]) {
        std::fs::create_dir_all(self.path("gh-state")).expect("a host state directory");
        let listed: String = rules
            .iter()
            .map(|(pattern, contexts)| format!("{pattern}|{}\n", contexts.join(",")))
            .collect();
        std::fs::write(self.path("gh-state/classic-rules"), listed)
            .expect("the host's classic protection rules");
    }

    /// Every call the substituted host answered, in order, as the host's call ledger
    /// records it: `{method, changes, graphql_points, rest_requests}` — what GitHub
    /// charges for each.
    pub fn ledger(&self) -> Vec<serde_json::Value> {
        std::fs::read_to_string(self.path("gh-state/ledger.ndjson"))
            .unwrap_or_default()
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| serde_json::from_str(line).expect("every ledger line is one JSON object"))
            .collect()
    }

    /// One change request's record as the substituted host keeps it — `PR_BASE`,
    /// `PR_STATE`, `PR_HEAD_SHA` and the rest — with whether it is closed and a draft.
    pub fn change_request(&self, number: usize) -> std::collections::BTreeMap<String, String> {
        let text = std::fs::read_to_string(self.path(format!("gh-state/pr-{number}.env")))
            .unwrap_or_else(|e| panic!("the host holds change request {number}: {e}"));
        let mut record: std::collections::BTreeMap<String, String> = text
            .lines()
            .filter_map(|line| line.split_once('='))
            .map(|(key, value)| (key.to_owned(), value.trim_matches('\'').to_owned()))
            .collect();
        let closed = self.path(format!("gh-state/closed-{number}")).exists();
        let ready = self.path(format!("gh-state/ready-{number}")).exists();
        let draft = record.get("PR_DRAFT").map(String::as_str) == Some("1") && !ready;
        record.insert("CLOSED".to_owned(), closed.to_string());
        record.insert("DRAFT".to_owned(), draft.to_string());
        record
    }

    /// A person merges change request `number` on the host, into whatever base it
    /// targets at that moment — `how` a squash or a merge commit, with real git against
    /// the real bare origin — at `at` on GitHub's clock, and then keeps or deletes its
    /// head branch as `head` says. Answers the commit the base reached.
    ///
    /// No publication armed it and nothing of this crate's is asked: the host performs
    /// it, which is the merge a standings read has to find.
    pub fn person_merges(
        &self,
        number: usize,
        how: PersonMerge,
        at: &str,
        head: HeadAfter,
    ) -> String {
        let record = self.change_request(number);
        let base = record["PR_BASE"].clone();
        let branch = record["PR_HEAD"].clone();
        let work = self.path(format!("person-merge-{number}"));
        let origin = std::fs::read_to_string(self.path("gh-state/origin")).expect("the origin");
        self.git(
            &self.root,
            &["clone", "-q", origin.trim(), &work.to_string_lossy()],
        );
        self.git(&work, &["checkout", "-q", &base]);
        let title = std::fs::read_to_string(self.path(format!("gh-state/pr-{number}.title")))
            .unwrap_or_default();
        match how {
            PersonMerge::Squash | PersonMerge::SquashSaying(_) => {
                self.git(
                    &work,
                    &["merge", "-q", "--squash", &format!("origin/{branch}")],
                );
                let mut message = format!("{} (#{number})", title.trim());
                if let PersonMerge::SquashSaying(body) = how {
                    message = format!("{message}\n\n{body}");
                }
                self.git(&work, &["commit", "-q", "-m", &message]);
            }
            PersonMerge::MergeCommit => {
                self.git(
                    &work,
                    &[
                        "merge",
                        "-q",
                        "--no-ff",
                        &format!("origin/{branch}"),
                        "-m",
                        &format!("Merge pull request #{number} from {branch}"),
                    ],
                );
            }
        }
        self.git(&work, &["push", "-q", "origin", &base]);
        let commit = self.git(&work, &["rev-parse", "HEAD"]);
        self.rewrite_change_request(
            number,
            &[
                ("PR_STATE", "MERGED"),
                ("PR_MERGE_COMMIT", &commit),
                ("PR_MERGED_AT", at),
            ],
        );
        if let HeadAfter::Deleted(dependants) = head {
            self.git(&work, &["push", "-q", "origin", "--delete", &branch]);
            for entry in std::fs::read_dir(self.path("gh-state")).expect("the host's state") {
                let name = entry
                    .expect("an entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned();
                let Some(other) = name
                    .strip_prefix("pr-")
                    .and_then(|rest| rest.strip_suffix(".env"))
                    .and_then(|digits| digits.parse::<usize>().ok())
                else {
                    continue;
                };
                let dependant = self.change_request(other);
                if dependant["PR_STATE"] != "OPEN" || dependant["CLOSED"] == "true" {
                    continue;
                }
                if dependant["PR_BASE"] != branch {
                    continue;
                }
                match dependants {
                    Dependants::Closed => self.close_change_request(other),
                    Dependants::Retargeted => {
                        self.rewrite_change_request(other, &[("PR_BASE", &base)])
                    }
                }
            }
        }
        std::fs::remove_dir_all(&work).expect("the person's clone is disposable");
        commit
    }

    /// A person force-pushes change request `number`'s head branch back to `commit`, a
    /// commit the origin already holds, and the host takes it as the change's head —
    /// so a merge after it is a merge at an older head than anything here published.
    pub fn person_force_pushes(&self, number: usize, commit: &str) {
        let record = self.change_request(number);
        let origin = std::fs::read_to_string(self.path("gh-state/origin")).expect("the origin");
        self.git(
            Path::new(origin.trim()),
            &[
                "update-ref",
                &format!("refs/heads/{}", record["PR_HEAD"]),
                commit,
            ],
        );
        self.rewrite_change_request(number, &[("PR_HEAD_SHA", commit)]);
    }

    /// A person retargets change request `number` onto `base` on the host.
    pub fn person_retargets(&self, number: usize, base: &str) {
        self.rewrite_change_request(number, &[("PR_BASE", base)]);
    }

    fn rewrite_change_request(&self, number: usize, fields: &[(&str, &str)]) {
        let path = self.path(format!("gh-state/pr-{number}.env"));
        let text = std::fs::read_to_string(&path).expect("a change request's record");
        let mut lines: Vec<String> = text
            .lines()
            .filter(|line| {
                !fields
                    .iter()
                    .any(|(key, _)| line.starts_with(&format!("{key}=")))
            })
            .map(str::to_owned)
            .collect();
        for (key, value) in fields {
            lines.push(format!("{key}='{value}'"));
        }
        std::fs::write(&path, format!("{}\n", lines.join("\n")))
            .expect("a change request's record");
    }

    /// Every call the substituted host has been asked to make, in order.
    ///
    /// What a journey about a credential's *reach* asserts over. Whether a build
    /// can answer under a token that may not resolve a check run is decided by
    /// which endpoints it asks for, and an answer cannot show that: this world
    /// replies to calls the real host would refuse.
    pub fn host_calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.path("gh-state/gh-calls.log"))
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .filter(|call| !call.is_empty())
            .map(str::to_owned)
            .collect()
    }

    /// Every call the substituted host has been asked to make, in order, each with the
    /// moment it was made on this host's clock, in seconds since the epoch.
    ///
    /// What a journey asserts over when what it holds is *when* a call was made — that
    /// nothing was sent to a host before the reset it named.
    pub fn host_call_times(&self) -> Vec<(f64, String)> {
        std::fs::read_to_string(self.path("gh-state/gh-times.log"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| {
                let (at, call) = line.split_once(' ')?;
                Some((at.parse().ok()?, call.trim().to_owned()))
            })
            .collect()
    }

    /// Make the substituted host leave a request unanswered: every call whose
    /// arguments, read as one line, contain `text` is answered as `how` says —
    /// `rate-limited:<epoch>` is refused for the rate limit until that moment, as GitHub
    /// refuses every request until its allowance resets — `rate-limited-for:<n>` is the
    /// same with the reset `n` seconds after the first call it refuses — and
    /// `server-error:<n>` and
    /// `unreachable:<n>` are a `502` and no HTTP response at all, the next `n` times
    /// (`always` for every time). Each is answered the way `gh` reports it, the
    /// rate-limit headers GitHub sends included where the call asked `--include`.
    // llmlint: ignore[tests_mirror_real_usage] a host that does not answer is a state of
    // GitHub's that no verb of this crate can produce, so the only way a journey puts the
    // host in it is to say so where this world says everything else it tells the host; the
    // behaviour under test — what a publication does about it — is driven through the
    // real binary.
    pub fn host_does_not_answer(&self, text: &str, how: &str) {
        use std::io::Write as _;
        std::fs::create_dir_all(self.path("gh-state")).expect("a host state directory");
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.path("gh-state/unanswered"))
            .and_then(|mut file| writeln!(file, "{text}|{how}"))
            .expect("a host that does not answer");
    }

    /// Make the substituted host answer everything again: every rule
    /// [`host_does_not_answer`](World::host_does_not_answer) wrote, and what each one
    /// counted, is gone.
    pub fn host_answers_again(&self) {
        let state = self.path("gh-state");
        for entry in std::fs::read_dir(&state).expect("a host state directory") {
            let path = entry.expect("an entry").path();
            let named = path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name == "unanswered" || name.starts_with("unanswered."));
            if named {
                std::fs::remove_file(&path).expect("the host forgets a rule");
            }
        }
    }

    /// Every event a session's stream carries, read the way a consumer reads it.
    pub fn events(&self, token: &str) -> Vec<serde_json::Value> {
        let output = self
            .onevcs()
            .args(["events", token])
            .output()
            .expect("the binary runs");
        assert!(
            output.status.success(),
            "`onevcs events {token}` failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| serde_json::from_str(line).expect("every event is one JSON object"))
            .collect()
    }

    /// The events of one kind, in order.
    pub fn events_of(&self, token: &str, kind: &str) -> Vec<serde_json::Value> {
        self.events(token)
            .into_iter()
            .filter(|event| event["kind"] == kind)
            .collect()
    }
}

fn write_script(path: &Path, contents: &str) {
    std::fs::write(path, contents).expect("a script");
    #[cfg(unix)]
    make_executable(path);
}

#[cfg(unix)]
fn make_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;

    let mut permissions = std::fs::metadata(path)
        .expect("a written script")
        .permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(path, permissions).expect("an executable script");
}

/// How a person merges a change request on the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PersonMerge {
    /// One squash commit on the base, its subject the title and the change request's
    /// number, as GitHub writes one.
    Squash,
    /// The same squash with a body beneath its subject, as GitHub writes the commit
    /// messages of the change request's commits there.
    SquashSaying(&'static str),
    /// A merge commit of the head into the base.
    MergeCommit,
}

/// What becomes of a merged change request's head branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadAfter {
    /// It stays on the origin.
    Kept,
    /// It is deleted through the refs API, and every open change request based on it
    /// meets what `Dependants` says.
    Deleted(Dependants),
}

/// What deleting a merged change request's head branch does to the change requests
/// based on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dependants {
    /// They are closed — what GitHub did when `spike-quota-round` deleted a parent's
    /// branch through the refs API.
    Closed,
    /// They are retargeted onto the merged one's base.
    Retargeted,
}

/// One check the substituted host reports.
pub struct Check {
    /// The check's name, as branch protection lists it.
    pub name: &'static str,
    /// Where it is: `completed`, or anything else for still running.
    pub status: &'static str,
    /// How it ended, once it has.
    pub conclusion: Option<&'static str>,
    /// Whether it blocks the merge.
    pub required: bool,
}

/// One workflow run the substituted host lists: its name, status and conclusion.
pub type WorkflowRun<'a> = (&'a str, &'a str, Option<&'a str>);

/// One check suite the substituted host lists: its app, status, conclusion, and how
/// many check runs it holds.
pub type CheckSuite<'a> = (&'a str, &'a str, Option<&'a str>, u32);

/// Workflow runs as the substituted host's rows spell them.
fn workflow_runs(runs: &[WorkflowRun<'_>]) -> String {
    runs.iter()
        .map(|(name, status, conclusion)| format!("{name}|{status}|{}\n", conclusion.unwrap_or("")))
        .collect()
}

/// Check suites as the substituted host's rows spell them.
fn check_suites(suites: &[CheckSuite<'_>]) -> String {
    suites
        .iter()
        .map(|(app, status, conclusion, runs)| {
            format!("{app}|{status}|{}|{runs}\n", conclusion.unwrap_or(""))
        })
        .collect()
}

/// The token printed by `onevcs session open`.
pub fn token_of(stdout: &[u8]) -> String {
    let value: serde_json::Value =
        serde_json::from_slice(stdout).expect("session open prints one JSON object");
    value["token"]
        .as_str()
        .expect("a session carries a token")
        .to_owned()
}

/// The worktree printed by `onevcs session open`.
pub fn worktree_of(stdout: &[u8]) -> PathBuf {
    let value: serde_json::Value =
        serde_json::from_slice(stdout).expect("session open prints one JSON object");
    PathBuf::from(
        value["worktree"]
            .as_str()
            .expect("a session carries a worktree"),
    )
}

/// GitHub's decisioning, and nothing else.
///
/// It records which change requests exist and what their checks say. When it is
/// asked to merge one it performs the merge **with real git against the real bare
/// origin** — so a journey that asserts a change reached its base is asserting
/// about git, not about this script.
///
/// It lives in a file rather than in a literal here because a second consumer
/// installs the same program: `scripts/screenshots.sh` drives the real binary
/// against a fixture of this kind to capture the README's screenshots, and a
/// stand-in copied into that script would be a second host whose answers drift
/// from the one the journeys are written against. One file, both callers.
const FAKE_GH: &str = include_str!("../fixtures/gh");

/// The variables a Windows process cannot start without, kept through the `env_clear`
/// every command here begins with: the system directory DLLs and sockets are found
/// through, and the temporary directory. Unix needs none of them, so nothing there
/// changes.
fn keep_what_windows_runs_on(command: &mut Command) {
    if cfg!(windows) {
        for name in [
            "SystemRoot",
            "SystemDrive",
            "windir",
            "TEMP",
            "TMP",
            "PATHEXT",
        ] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
    }
}

/// The program `bin/gh.exe` is on Windows, compiled once for this test binary.
///
/// Windows runs no script by its path, so `ONEVCS_GH` naming `bin/gh` finds this
/// launcher beside it instead — `Command` tries the `.exe` of a path that has no
/// extension — and it runs that same script under `bash`. `rustc` rather than a cargo
/// target for the reason `inherited_pipes.rs` gives for its own helper.
#[cfg(windows)]
fn gh_launcher() -> PathBuf {
    static BUILT: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    let built = BUILT.get_or_init(|| {
        let directory = tempfile::tempdir().expect("a scratch directory for the launcher");
        let source = directory.path().join("gh_launcher.rs");
        std::fs::write(&source, include_str!("programs/gh_launcher.rs"))
            .expect("the launcher's source is written out");
        let compiled = Command::new("rustc")
            .args(["--edition", "2021", "-C", "debuginfo=0", "-o"])
            .arg(directory.path().join("gh.exe"))
            .arg(&source)
            .output()
            .expect("rustc must be on PATH — the suite runs under the toolchain that provides it");
        assert!(
            compiled.status.success(),
            "the substituted host's launcher must compile:\n{}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        directory
    });
    built.path().join("gh.exe")
}

/// One of a world's lock files, opened the way every taker of it opens one.
fn open_lock(lock: &Path) -> std::fs::File {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(lock)
        .unwrap_or_else(|e| panic!("the lock at {} is openable: {e}", lock.display()))
}

/// The evidence file a held or refused write kept under `home`, read back: the newest
/// in the evidence directory. A refusal prints the file's path as a locator — redacted
/// on an unavailable check — so a journey finds it by listing the directory rather than
/// by reading the path back off stderr.
pub fn newest_evidence(home: &Path) -> serde_json::Value {
    let directory = home.join("boundary").join("evidence");
    let newest = std::fs::read_dir(&directory)
        .unwrap_or_else(|error| panic!("{}: {error}", directory.display()))
        .map(|entry| entry.expect("an evidence entry").path())
        .max_by_key(|path| {
            std::fs::metadata(path)
                .and_then(|metadata| metadata.modified())
                .expect("an evidence file's mtime")
        })
        .unwrap_or_else(|| panic!("no evidence file in {}", directory.display()));
    serde_json::from_str(&std::fs::read_to_string(&newest).expect("the evidence"))
        .expect("the evidence is JSON")
}

/// A registered repository: its origin, its checkout, and the policy it publishes
/// under.
pub struct Fixture {
    pub world: World,
    pub origin: PathBuf,
    pub checkout: PathBuf,
}

impl Fixture {
    /// A registered local repository whose rules file is `default_policy`.
    ///
    /// Version 1, which is what every rules file written before the trailer prefix
    /// existed declares — so the whole suite below is also the assertion that those
    /// files still work.
    pub fn local(default_policy: &str) -> Self {
        Self::with_rules(&format!(
            "version: 1\nrules: []\ndefault: {default_policy}\n"
        ))
    }

    /// The same at the version that configures a provenance trailer prefix.
    pub fn with_trailer_prefix(default_policy: &str, prefix: &str) -> Self {
        Self::with_rules(&format!(
            "version: 2\ntrailer_prefix: {prefix}\nrules: []\ndefault: {default_policy}\n"
        ))
    }

    /// A registered repository whose origin GitHub hosts as `slug`, ruled
    /// `default_policy` — so a bare `#N` in its commits names one of `slug`'s issues — on
    /// the substituted host, which answers the visibility every publication asks.
    pub fn on_github(default_policy: &str, slug: &str) -> Self {
        let world = World::new();
        let origin = world.bare_origin("project");
        let checkout = world.clone_of(&origin, "project");
        world
            .onevcs()
            .args([
                "register",
                &checkout.to_string_lossy(),
                "--origin",
                &format!("https://github.com/{slug}.git"),
            ])
            .assert()
            .success();
        world.install_fake_host(&origin);
        world.host_visibility(slug, "private");
        configure_rules(
            &world,
            format!("version: 1\nrules: []\ndefault: {default_policy}\n"),
        );
        Self {
            world,
            origin,
            checkout,
        }
    }

    fn with_rules(rules: &str) -> Self {
        let world = World::new();
        let origin = world.bare_origin("project");
        let checkout = world.clone_of(&origin, "project");
        world
            .onevcs()
            .args(["register", &checkout.to_string_lossy()])
            .assert()
            .success();
        configure_rules(&world, rules);
        Self {
            world,
            origin,
            checkout,
        }
    }

    /// Open a session and return its token and worktree.
    pub fn open(&self, extra: &[&str]) -> (String, PathBuf) {
        let mut command = self.world.onevcs();
        command.args(["session", "open", "project"]).args(extra);
        let assert = command.assert().success();
        let stdout = assert.get_output().stdout.clone();
        (token_of(&stdout), worktree_of(&stdout))
    }

    /// Give the repository its own verifier: a `pre-push` hook running `body`.
    ///
    /// The merge path is what verifies a local-first publication — git runs this
    /// hook at the publishing push, in the tree that push is publishing — so a
    /// journey that needs a verifier which *refuses*, or one that writes something
    /// the run then has to account for, says so here. Installed on the execution
    /// checkout, which is where an operator's hooks live; `git::carry_hooks` is what
    /// gets them into the clone a session publishes from.
    pub fn verified_by(&self, body: &str) -> PathBuf {
        self.world.install_pre_push(&self.checkout, body)
    }

    /// What the origin's `main` branch now holds.
    pub fn origin_log(&self) -> Vec<String> {
        self.world
            .git(&self.origin, &["log", "--format=%s", "main"])
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

/// A rules default that publishes locally, which is verified by the repository's
/// own `pre-push` hook at the publishing push and by nothing else.
pub fn local_direct() -> String {
    "{publication: local-direct, approvals: none}".to_owned()
}

/// A real process whose working directory is `where`, which is the whole of what
/// makes one a holder of a session.
///
/// Started by the journey so that the journey owns its pid: everything below stops
/// exactly the process it started, by the number the OS handed back, and signals
/// nothing it merely recognises. On Windows it is `ping` counting out the same five
/// minutes, because that host ships no native `sleep` and the one Git for Windows
/// carries is an MSYS program, whose Windows working directory is its runtime's to
/// keep rather than the directory it was started in.
pub fn working_in(directory: &std::path::Path) -> std::process::Child {
    let mut command = if cfg!(windows) {
        let mut ping = std::process::Command::new("ping");
        ping.args(["-n", "301", "127.0.0.1"]);
        ping
    } else {
        let mut sleep = std::process::Command::new("sleep");
        sleep.arg("300");
        sleep
    };
    command
        .current_dir(directory)
        .stdout(std::process::Stdio::null())
        .spawn()
        .expect("a process that works inside a directory")
}

/// Point this process's `onevcs` at one world.
///
/// Safe as a process-wide write because `cargo nextest` runs each test in its own
/// process, and the two runs a comparison makes are sequential within it.
pub fn inhabit(world: &World) {
    std::env::set_var("HOME", world.path(""));
    std::env::set_var("ONEVCS_HOME", world.home());
    std::env::set_var("ONEVCS_DECISION_RECORD", "off");
    std::env::set_var("ONEVCS_LOCK_TIMEOUT_SECONDS", "60");
    std::env::set_var("ONEVCS_CHECKS_POLL_SECONDS", "0.02");
    std::env::set_var("ONEVCS_CHECKS_TIMEOUT_SECONDS", "20");
    std::env::set_var("ONEVCS_GH", world.path("bin/gh"));
    std::env::set_var("ONEVCS_FAKE_GH_STATE", world.path("gh-state"));
}

/// Configure this host's rules the way an operator does: the conventional file
/// under the state root, which needs no edit to the document `onevcs` maintains
/// for itself.
pub fn configure_rules(world: &World, body: impl AsRef<str>) {
    std::fs::create_dir_all(world.home()).expect("a state root");
    std::fs::write(world.home().join("rules.yml"), body.as_ref()).expect("a rules file");
}
