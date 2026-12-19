//! The recording journeys that need a POSIX host: a verb over a real session, a prompt, a
//! process left behind, and signals.

// llmlint: ignore-file[e2e_not_mocked] `desk.rs` says in full what the substituted `gh` is and
// why. The script two journeys here wait on is the same substitution: a `gh` held at the point
// between two requests, where a real one is for as long as GitHub takes.

use std::io::{Read as _, Write as _};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::calls::{distinct, exchanges};
use super::desk::{run, text, this_program, Desk, HELD};
use crate::world::{Fixture, World};

/// The response `gh api --include` prints of a body.
fn included(body: &str) -> String {
    format!("HTTP/2.0 200 OK\r\nContent-Type: application/json\r\n\r\n{body}")
}

/// A session of a repository GitHub hosts as `acme/alpha`, on a desk's machine.
struct Working {
    fixture: Fixture,
    worktree: std::path::PathBuf,
    token: String,
    branch: String,
}

impl Working {
    fn at(desk: &Desk) -> Self {
        let fixture = Fixture::on_github(
            "{publication: change-direct, approvals: none}",
            "acme/alpha",
        );
        let (token, worktree) = fixture.open(&["--branch", "feature/recorded"]);
        // What `change show` asks: the open change requests from that branch.
        let listing = desk
            .captured("rest-query")
            .saying(
                "closed&per_page=1&head=acme:nope",
                "open&head=acme:feature/recorded",
            )
            .with("stdout", included("[]"));
        desk.gh.answers("repos/acme/alpha/pulls", &listing);
        Self {
            fixture,
            worktree,
            token,
            branch: "feature/recorded".to_owned(),
        }
    }

    fn commits(&self, subject: &str) {
        let world = &self.fixture.world;
        world.commit_file(&self.worktree, "recorded.txt", "recorded\n", subject);
    }

    /// `onevcs change show` of it.
    fn shown(&self, desk: &Desk) -> Command {
        let mut command = self.command(desk);
        command.args(["change", "show", &self.token]);
        command
    }

    /// `onevcs` over its state, its `gh` whatever `PATH` finds on `desk`.
    fn command(&self, desk: &Desk) -> Command {
        let mut command = desk.onevcs();
        command
            .env("ONEVCS_HOME", self.fixture.world.home())
            .env(onevcs_usage::DIR_ENV, desk.store());
        command
    }
}

#[test]
fn a_verb_s_requests_are_recorded_as_its_own_once_whichever_gh_it_finds() {
    let desk = Desk::new();
    let working = Working::at(&desk);
    let labels = json!({"onepipeline.run_id": "run-1", "onevcs.verb": "overlaid"});
    let show = || {
        run(working
            .shown(&desk)
            .env(onevcs_usage::LABELS_ENV, labels.to_string())
            .env("CLAUDE_CODE_SESSION_ID", "session-of-the-harness"))
    };
    let expected = desk.record(&json!({
        "tool": "onevcs",
        "caller": "onevcs",
        "route": "/repos/{owner}/{repo}/pulls?head&state",
        "repository": "acme/alpha",
        "rate_limit": desk.reading("core", 5000, 172),
        "duration_ms": 136,
        "manager_session": "session-of-the-harness",
        "labels": {
            "onepipeline.run_id": "run-1",
            "onevcs.verb": "change show",
            "onevcs.identity": "github.com/acme/alpha",
            "onevcs.branch": working.branch,
        },
    }));
    // The real `gh`, and then the shim in front of it, which leaves the record to onevcs.
    for shimmed in [false, true] {
        if shimmed {
            desk.installs_the_shim();
        }
        let shown = show();
        assert!(shown.status.success(), "{}", text(&shown.stderr));
        assert!(
            text(&shown.stdout).contains("no open change request"),
            "{shown:?}"
        );
        assert_eq!(text(&shown.stderr), "");
        let records = desk.records();
        assert!(!records.is_empty());
        assert_eq!(
            records.len(),
            desk.gh.requests().len(),
            "shimmed: {shimmed}"
        );
        assert!(
            records.iter().all(|record| *record == expected),
            "{records:#?}"
        );
        desk.forgets();
        std::fs::remove_file(desk.gh.file("requests")).expect("the log starts again");
    }
}

#[test]
fn what_a_publication_asks_before_its_change_request_opens_is_labelled_with_its_repository_and_branch(
) {
    let desk = Desk::new();
    let working = Working::at(&desk);
    let visibility = desk
        .captured("rest-query")
        .saying("/pulls?state=closed&per_page=1&head=acme:nope", "")
        .with(
            "stdout",
            included(r#"{"visibility": "private", "private": true}"#),
        );
    desk.gh.answers("repos/acme/alpha --include", &visibility);
    // GitHub refuses to say who asks, so the publication stops at opening its change request.
    let refused = desk
        .captured("not-found")
        .saying("/repos/acme/alpha/nope", "/user")
        .with("stdout", "HTTP/2.0 404 Not Found\r\n\r\n{}")
        .with("said", "gh: Not Found (HTTP 404)\n")
        .with("status", "1");
    desk.gh.answers("", &refused);
    working.commits("feat: add the recorded thing");
    let published = run(working
        .command(&desk)
        .args(["publish", &working.token])
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "20"));
    assert!(!published.status.success(), "{published:?}");
    let records = desk.records();
    let routes: std::collections::BTreeSet<&str> = records
        .iter()
        .map(|record| record["route"].as_str().expect("a route"))
        .collect();
    // What asks whether the repository may be published to names no branch of its own.
    assert_eq!(routes, ["/repos/{owner}/{repo}", "/user"].into());
    for record in &records {
        let expected = json!({
            "onevcs.verb": "publish",
            "onevcs.identity": "github.com/acme/alpha",
            "onevcs.branch": working.branch,
        });
        assert_eq!(record["labels"], expected, "{record:#}");
    }
}

#[test]
fn finding_a_change_request_and_reading_its_comments_are_labelled_the_same() {
    let desk = Desk::new();
    let working = Working::at(&desk);
    let url = "https://github.com/acme/alpha/pull/7";
    let change = json!([{
        "number": 7, "html_url": url, "title": "feat: a thing", "body": null, "draft": true,
        "head": {"sha": "1".repeat(40), "ref": working.branch},
    }]);
    let listing = desk
        .captured("rest-query")
        .with("stdout", included(&change.to_string()));
    // What was found is said of the change request before the search for it has ended.
    let none = json!({"pageInfo": {"hasNextPage": false, "endCursor": null}, "nodes": []});
    let comments = json!({"data": {"rateLimit": {"cost": 1}, "repository": {"pullRequest": {
        "url": url, "reviewThreads": none, "comments": none, "reviews": none,
    }}}});
    let comments = desk
        .captured("graphql-cost")
        .with("stdout", comments.to_string());
    std::fs::remove_dir_all(desk.gh.file("answers")).expect("what it answered");
    std::fs::create_dir(desk.gh.file("answers")).expect("a directory");
    desk.gh.answers("api graphql", &comments);
    desk.gh.answers("", &listing);
    let read = run(working
        .command(&desk)
        .args(["change", "comments", &working.token]));
    assert!(read.status.success(), "{}", text(&read.stderr));
    let records = desk.records();
    let kinds: Vec<&Value> = records.iter().map(|record| &record["kind"]).collect();
    assert_eq!(kinds, ["rest", "graphql"]);
    for record in &records {
        let expected = json!({
            "onevcs.verb": "change comments",
            "onevcs.identity": "github.com/acme/alpha",
            "onevcs.branch": working.branch,
        });
        assert_eq!(record["labels"], expected, "{record:#}");
    }
}

#[test]
fn a_library_operation_labels_what_it_asks_and_nothing_after_it() {
    use onevcs::RemoteHost as _;

    let desk = Desk::new();
    let working = Working::at(&desk);
    // As a program linking this crate runs: only safe because `cargo nextest` gives each test
    // its own process.
    let shown = working.shown(&desk);
    for (name, _) in std::env::vars_os() {
        std::env::remove_var(name);
    }
    for (name, value) in shown.get_envs() {
        if let Some(value) = value {
            std::env::set_var(name, value);
        }
    }
    let token = onevcs::SessionToken(working.token.clone());
    let shown = onevcs::session_change(&onevcs::Providers::real(), &token).expect("an answer");
    assert!(shown.is_none());
    let host = onevcs::GitHub::new("acme/alpha").expect("a host");
    let open = host
        .find_changes("feature/recorded", "main")
        .expect("an answer");
    assert!(open.is_empty());

    let records = desk.records();
    assert_eq!(records.len(), 2, "{records:#?}");
    let of_the_operation = json!({
        "onevcs.verb": "change show",
        "onevcs.identity": "github.com/acme/alpha",
        "onevcs.branch": working.branch,
    });
    assert_eq!(records[0]["labels"], of_the_operation);
    assert_eq!(
        records[1]["labels"],
        json!({}),
        "a call no operation makes has no verb"
    );
    for record in &records {
        assert_eq!(record["tool"], "onevcs");
        assert_eq!(
            record["caller"],
            this_program(),
            "the program the library runs in"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_shim_no_script_could_name_its_onevcs_in_is_refused() {
    use std::os::unix::ffi::OsStrExt as _;

    let desk = Desk::new();
    // A link beside the binary itself: no copy of it, and no other filesystem to link across.
    let built = assert_cmd::cargo::cargo_bin("onevcs");
    let name = format!("onevcs-{}-", std::process::id());
    let name = [name.as_bytes(), &[0xff]].concat();
    let linked = built.with_file_name(std::ffi::OsStr::from_bytes(&name));
    std::fs::hard_link(&built, &linked).expect("another name for the binary");
    let refused = desk
        .command(&linked)
        .args(["usage", "shim", "install", "--dir"])
        .arg(desk.shims())
        .output();
    std::fs::remove_file(&linked).expect("the name is taken back");
    let refused = refused.expect("it runs");
    assert_eq!(refused.status.code(), Some(2), "{refused:?}");
    assert!(
        text(&refused.stderr).contains("which is not UTF-8"),
        "{refused:?}"
    );
    assert!(!desk.shims().exists(), "nothing is made, let alone written");
}

#[test]
fn a_refusal_is_read_by_a_verb_as_it_was_before_its_requests_were_recorded() {
    let desk = Desk::new();
    let working = Working::at(&desk);
    let limited = desk
        .captured("refused-at-an-exhausted-window")
        .with(
            "stdout",
            "HTTP/2.0 403 Forbidden\r\nX-Ratelimit-Remaining: 0\r\n\r\n{}",
        )
        .with(
            "said",
            "gh: API rate limit exceeded for user ID 1. (HTTP 403)\n",
        )
        .with("status", "1");
    desk.gh.answers_only(&limited);
    let told = |disabled: &str| {
        let shown = run(working
            .shown(&desk)
            .env(onevcs_usage::DISABLE_ENV, disabled));
        assert!(!shown.status.success());
        (
            shown.status.code(),
            text(&shown.stdout),
            text(&shown.stderr),
        )
    };
    let unrecorded = told("1");
    assert!(unrecorded.2.contains("rate limit"), "{unrecorded:?}");
    assert!(!desk.store().exists(), "nothing was written");
    assert_eq!(told(""), unrecorded);
    let records = desk.records();
    assert!(!records.is_empty());
    for record in records {
        assert_eq!(record["outcome"], "rate-limited");
        assert_eq!(record["rate_limit_kind"], "primary");
    }
}

#[test]
fn recording_sends_github_nothing_and_starts_gh_only_to_ask_for_its_token() {
    // One person's day, recorded and then not: what reached GitHub is the same.
    let day = |disabled: &str| {
        let desk = Desk::new();
        let working = Working::at(&desk);
        let exchanges = exchanges(&desk);
        for (_, arguments, answer, _) in &exchanges {
            desk.gh.answers(&distinct(arguments), answer);
        }
        desk.installs_the_shim();
        assert_eq!(
            desk.gh.calls(),
            [""; 0],
            "installing the shim asks gh for nothing"
        );
        for (_, arguments, _, _) in &exchanges {
            run(desk
                .shim(arguments)
                .env(onevcs_usage::DISABLE_ENV, disabled));
        }
        let shown = run(working
            .shown(&desk)
            .env(onevcs_usage::DISABLE_ENV, disabled));
        assert!(shown.status.success(), "{}", text(&shown.stderr));
        let before_the_report = desk.gh.calls();
        // In a job, as every report that may not look an account up is made.
        let report = run(desk
            .onevcs()
            .args(["usage", "report"])
            .env("GITHUB_ACTIONS", "true")
            .env(onevcs_usage::DISABLE_ENV, disabled));
        assert!(report.status.success(), "{}", text(&report.stderr));
        assert_eq!(
            desk.gh.calls(),
            before_the_report,
            "a local report asks gh for nothing"
        );
        (desk.gh.requests(), desk.gh.calls(), desk.records().len())
    };
    let (sent, calls, records) = day("");
    let (sent_unrecorded, calls_unrecorded, none) = day("1");
    assert!(sent.len() > 10, "{sent:?}");
    assert_eq!(sent, sent_unrecorded);
    assert_eq!(none, 0);
    let storage = sent
        .iter()
        .filter(|request| request.contains("artifact.zip"))
        .count();
    assert_eq!(
        (storage, records),
        (1, sent.len() - 1),
        "every request but the storage host's"
    );
    let (token, rest): (Vec<_>, Vec<_>) = calls
        .into_iter()
        .partition(|call| call.starts_with("auth "));
    assert_eq!(token, ["auth token --hostname github.com"]);
    assert_eq!(rest, calls_unrecorded);
}

#[test]
fn a_prompt_reaches_whoever_answers_it_before_its_line_is_finished() {
    let desk = Desk::new();
    desk.installs_the_shim();
    let prompt = "? Which repository is the base? ";
    let answer = desk
        .captured("rest-query")
        .with("asks", prompt)
        .with("stdout", "set\n");
    desk.gh.answers("", &answer);
    let mut running = desk
        .shim(&["repo", "set-default"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the shim");
    let mut asked = vec![0; prompt.len()];
    let stderr = running.stderr.as_mut().expect("its standard error");
    stderr
        .read_exact(&mut asked)
        .expect("the prompt, with nothing after it");
    assert_eq!(text(&asked), prompt);
    assert_eq!(desk.gh.requests(), [""; 0]);
    let mut stdin = running.stdin.take().expect("its standard input");
    stdin.write_all(b"acme/alpha\n").expect("an answer");
    let output = running.wait_with_output().expect("it ends");
    assert!(output.status.success(), "{output:?}");
    assert_eq!(text(&output.stdout), "set\n");
    assert_eq!(text(&output.stderr), "", "nothing but the prompt was said");
    assert_eq!(desk.records().len(), 1);
}

/// Whether the process whose pid `file` holds is running.
fn runs_still(file: &std::path::Path) -> Option<i32> {
    let pid: i32 = std::fs::read_to_string(file).ok()?.trim().parse().ok()?;
    // SAFETY: signal 0 asks whether the process is there and sends nothing.
    (unsafe { libc::kill(pid, 0) } == 0).then_some(pid)
}

#[test]
fn a_process_gh_leaves_holding_its_standard_error_holds_nobody() {
    let desk = Desk::new();
    let working = Working::at(&desk);
    let answer = desk
        .captured("rest-query")
        .with("stdout", included("[]"))
        .with("said", "gh: opened in your browser\n")
        .with("leaves", "");
    desk.gh.answers_only(&answer.clone().with("status", "3"));
    desk.installs_the_shim();

    // Its caller reads a file, as one that waits for a pipe to close would wait for the
    // process left behind whoever held it.
    let said = desk.path("said");
    let began = Instant::now();
    let status = desk
        .shim(&["pr", "view", "--web"])
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(&said).expect("a file"))
        .status()
        .expect("the shim runs");
    let left = runs_still(&desk.gh.file("left")).expect("the process left behind runs still");
    assert!(
        began.elapsed() < Duration::from_secs(10),
        "{:?}",
        began.elapsed()
    );
    assert_eq!(status.code(), Some(3));
    let said = std::fs::read_to_string(said).expect("what was said");
    assert_eq!(said, "gh: opened in your browser\n");
    assert_eq!(desk.records().len(), 1);
    // SAFETY: this names the one process the stand-in above started.
    unsafe { libc::kill(left, libc::SIGKILL) };

    // And none of onevcs's own calls waits for one either.
    desk.forgets();
    desk.gh.answers_only(&answer);
    let began = Instant::now();
    let shown = run(&mut working.shown(&desk));
    let left = runs_still(&desk.gh.file("left")).expect("the process left behind runs still");
    assert!(
        began.elapsed() < Duration::from_secs(10),
        "{:?}",
        began.elapsed()
    );
    assert!(
        text(&shown.stdout).contains("no open change request"),
        "{shown:?}"
    );
    assert!(!desk.records().is_empty());
    // SAFETY: as above.
    unsafe { libc::kill(left, libc::SIGKILL) };
}

#[test]
fn what_runs_under_a_recorded_gh_is_recorded_once_and_told_no_debug_output() {
    let desk = Desk::new();
    desk.installs_the_shim();
    let inner = desk
        .captured("not-found")
        .with("said", "gh: Not Found (HTTP 404)\n")
        .with("status", "1");
    desk.gh.answers("nope", &inner);
    let extension = desk
        .captured("rest-query")
        .with("runs", "api repos/acme/alpha/nope");
    desk.gh.answers("some-extension", &extension);
    let shim = desk.shims().join("gh");
    let outer = run(desk
        .shim(&["some-extension"])
        .env("STAND_IN_EXTENSION_RUNS", &shim));
    assert!(outer.status.success(), "{outer:?}");
    assert_eq!(text(&outer.stderr), "");
    let told = std::fs::read_to_string(desk.gh.file("told")).expect("what it was told");
    assert_eq!(told, "gh: Not Found (HTTP 404)\n");
    let records = desk.records();
    let routes: Vec<&Value> = records.iter().map(|record| &record["route"]).collect();
    assert_eq!(routes.len(), 2, "{routes:?}");
    let asked_by: Vec<&Value> = records.iter().map(|record| &record["caller"]).collect();
    assert_eq!(asked_by, ["gh", this_program().as_str()]);

    // A person debugging the outer call is shown the inner one's as well, and it is one still.
    desk.forgets();
    run(desk
        .shim(&["some-extension"])
        .env("GH_DEBUG", "1")
        .env("STAND_IN_EXTENSION_RUNS", &shim));
    let told = std::fs::read_to_string(desk.gh.file("told")).expect("what it was told");
    assert!(told.starts_with("* Request at "), "{told}");
    assert_eq!(desk.records().len(), 2);
}

/// A `gh` that has asked something and waits, as `gh run watch` does between two reads, its
/// pid in the desk's `pid`.
fn waiting(desk: &Desk) -> std::path::PathBuf {
    let debug = desk.captured("rest-query").debug();
    std::fs::write(desk.path("debug"), debug).expect("its debug output");
    let script = format!(
        "#!/bin/sh\n[ \"$1\" = auth ] && {{ echo {HELD}; exit 0; }}\ncat '{}' >&2\n\
         echo $$ > '{}'\nexec sleep 30\n",
        desk.path("debug").display(),
        desk.path("pid").display()
    );
    let gh = desk.path("waiting");
    std::fs::write(&gh, script).expect("a gh that waits");
    std::fs::set_permissions(&gh, std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .expect("executable");
    gh
}

#[test]
fn a_signal_sent_to_the_shim_ends_gh_and_what_gh_asked_is_recorded() {
    use std::os::unix::process::ExitStatusExt as _;

    let desk = Desk::new();
    desk.installs_the_shim();
    let pid_of_gh = desk.path("pid");
    let gh = waiting(&desk);
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        let running = desk
            .shim(&["run", "watch"])
            .env("ONEVCS_USAGE_REAL_GH", &gh)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the shim");
        World::until("gh waits", || runs_still(&pid_of_gh).is_some());
        let waiting = runs_still(&pid_of_gh).expect("gh runs");
        // SAFETY: this names the one process started above.
        unsafe { libc::kill(running.id().cast_signed(), signal) };
        let ended = running.wait_with_output().expect("it ends");
        assert_eq!(ended.status.signal(), Some(signal), "{ended:?}");
        assert_eq!(text(&ended.stderr), "");
        World::until("gh is gone", || runs_still(&pid_of_gh) != Some(waiting));
        assert_eq!(desk.records().len(), 1);
        desk.forgets();
        std::fs::remove_file(&pid_of_gh).expect("the next one writes its own");
    }
}

/// A terminal of this test's own, and what `command` starts as the one program at it.
#[cfg(target_os = "linux")]
fn at_a_terminal(command: &mut Command) -> (std::fs::File, std::process::Child) {
    use std::os::fd::{FromRawFd as _, OwnedFd};
    use std::os::unix::process::CommandExt as _;

    let (mut keyboard, mut screen) = (-1, -1);
    // SAFETY: both are written by the call, and what it is to say of either is left out.
    let opened = unsafe {
        libc::openpty(
            &mut keyboard,
            &mut screen,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    assert_eq!(opened, 0, "{}", std::io::Error::last_os_error());
    // SAFETY: each is a descriptor opened above that nothing else owns.
    let (keyboard, screen) = unsafe {
        (
            std::fs::File::from_raw_fd(keyboard),
            OwnedFd::from_raw_fd(screen),
        )
    };
    command.stdin(Stdio::from(screen));
    // SAFETY: both are system calls alone, which is all a forked child may make.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let running = command.spawn().expect("the shim");
    // This process's copy of the screen goes with the command.
    command.stdin(Stdio::null());
    (keyboard, running)
}

/// Only Linux says which signals a terminal sent, and so only there is one not sent on.
#[cfg(target_os = "linux")]
#[test]
fn an_interrupt_typed_at_a_terminal_reaches_gh_from_the_terminal_alone() {
    use std::os::unix::process::ExitStatusExt as _;

    let desk = Desk::new();
    desk.installs_the_shim();
    let pid = desk.path("pid");
    let gh = waiting(&desk);
    let watching = || {
        let mut command = desk.shim(&["run", "watch"]);
        command
            .env("ONEVCS_USAGE_REAL_GH", &gh)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    };
    let (mut keyboard, mut running) = at_a_terminal(&mut watching());
    World::until("gh waits", || runs_still(&pid).is_some());
    keyboard.write_all(b"\x03").expect("an interrupt is typed");
    let ended = running.wait().expect("it ends");
    assert_eq!(ended.signal(), Some(libc::SIGINT), "{ended:?}");
    assert_eq!(desk.records().len(), 1);
    std::fs::remove_file(&pid).expect("the next one writes its own");

    // A `gh` that left the terminal hears nothing typed there, and is not told of it by the
    // shim: one sent on would end it, and would be a second to a `gh` that stayed.
    let script = std::fs::read_to_string(&gh).expect("the gh that waits");
    std::fs::write(&gh, script.replace("exec sleep", "exec setsid sleep")).expect("one that left");
    let (mut keyboard, mut running) = at_a_terminal(&mut watching());
    let left = || {
        let pid = runs_still(&pid)?;
        // SAFETY: this asks which session a process is in and changes nothing.
        (unsafe { libc::getsid(pid) } == pid).then_some(pid)
    };
    World::until("gh has left the terminal", || left().is_some());
    keyboard.write_all(b"\x03").expect("an interrupt is typed");
    std::thread::sleep(Duration::from_millis(300));
    assert!(left().is_some(), "gh goes on");
    assert!(running.try_wait().expect("its state").is_none());
    // SAFETY: this names the one process started above, which hands it to `gh`.
    unsafe { libc::kill(running.id().cast_signed(), libc::SIGTERM) };
    running.wait().expect("it ends");
    World::until("gh is gone", || runs_still(&pid).is_none());
}

/// Only Linux has a parent's death end its child; elsewhere `gh` is left to finish.
#[cfg(target_os = "linux")]
#[test]
fn gh_does_not_outlive_a_shim_ended_by_what_nothing_can_forward() {
    let desk = Desk::new();
    desk.installs_the_shim();
    let gh = waiting(&desk);
    let mut running = desk
        .shim(&["run", "watch"])
        .env("ONEVCS_USAGE_REAL_GH", &gh)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the shim");
    let pid = desk.path("pid");
    World::until("gh waits", || runs_still(&pid).is_some());
    running.kill().expect("the shim is killed");
    running.wait().expect("it ended");
    World::until("gh is gone", || runs_still(&pid).is_none());
}

#[test]
fn a_signal_the_caller_ignores_is_ignored_by_gh_too() {
    let desk = Desk::new();
    desk.installs_the_shim();
    let gh = waiting(&desk);
    // As `nohup` starts a program: one that outlives the terminal it was started from.
    let mut running = desk
        .command("sh")
        .args(["-c", "trap '' HUP; exec gh run watch"])
        .env("ONEVCS_USAGE_REAL_GH", &gh)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the shim");
    let pid = desk.path("pid");
    World::until("gh waits", || runs_still(&pid).is_some());
    let gh = runs_still(&pid).expect("gh runs");
    for process in [running.id().cast_signed(), gh] {
        // SAFETY: these name the process started above and the one it started.
        unsafe { libc::kill(process, libc::SIGHUP) };
    }
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(runs_still(&pid), Some(gh));
    assert!(running.try_wait().expect("its state").is_none());
    // SAFETY: as above.
    unsafe { libc::kill(running.id().cast_signed(), libc::SIGTERM) };
    running.wait().expect("it ends");
    World::until("gh is gone", || runs_still(&pid).is_none());
}

#[test]
fn a_caller_slow_to_read_what_gh_says_is_given_all_of_it() {
    let desk = Desk::new();
    desk.installs_the_shim();
    // More than two pipes hold, so part of it is still on its way when `gh` ends.
    let said = "a line of what gh has to say\n".repeat(8_000);
    let answer = desk.captured("rest-query").with("said", said.clone());
    desk.gh.answers("", &answer);
    let mut running = desk
        .shim(&["run", "view", "--log"])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the shim");
    let mut stderr = running.stderr.take().expect("its standard error");
    let mut read = Vec::new();
    // Enough that `gh` can write the rest and end, and then nothing for longer than a pipe
    // left open is waited for.
    let mut part = vec![0; 96 * 1024];
    stderr.read_exact(&mut part).expect("what it says first");
    read.append(&mut part);
    std::thread::sleep(Duration::from_millis(300));
    stderr.read_to_end(&mut read).expect("the rest of it");
    assert!(running.wait().expect("it ends").success());
    assert_eq!(read.len(), said.len());
    assert_eq!(text(&read), said);
    assert_eq!(desk.records().len(), 1);
}
