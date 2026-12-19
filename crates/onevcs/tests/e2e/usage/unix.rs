//! The recording journeys that need a POSIX host: a prompt, a process left behind, and signals.
//! What a verb asks over a real session is in `operations.rs`, which has an edge of its own.

// llmlint: ignore-file[e2e_not_mocked] `desk.rs` says in full what the substituted `gh` is and
// why. The script two journeys here wait on is the same substitution: a `gh` held at the point
// between two requests, where a real one is for as long as GitHub takes.

use std::io::{Read as _, Write as _};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::calls::{distinct, exchanges};
use super::desk::{included, run, text, this_program, Desk, HELD};
use crate::support::until;

/// A verb of this crate's own that asks GitHub one thing and needs no repository for it.
fn asks_for_jobs(desk: &Desk) -> Command {
    let mut command = desk.onevcs();
    command
        .args(["host", "run-jobs", "--repo", "acme/alpha", "--run", "77"])
        .env("GH_TOKEN", "ghp_stand-in")
        .stdin(Stdio::null());
    command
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
fn recording_sends_github_nothing_and_starts_gh_only_to_ask_for_its_token() {
    // One person's day, recorded and then not: what reached GitHub is the same.
    let day = |disabled: &str| {
        let desk = Desk::new();
        let exchanges = exchanges(&desk);
        for (_, arguments, answer, _) in &exchanges {
            desk.gh.answers(&distinct(arguments), answer);
        }
        let jobs = desk
            .captured("rest-query")
            .with("stdout", included(r#"{"jobs": []}"#));
        desk.gh.answers("/jobs?", &jobs);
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
        let jobs = run(asks_for_jobs(&desk).env(onevcs_usage::DISABLE_ENV, disabled));
        assert!(jobs.status.success(), "{}", text(&jobs.stderr));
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
    let answer = desk
        .captured("rest-query")
        .with("stdout", included(r#"{"jobs": []}"#))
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
    let asked = run(&mut asks_for_jobs(&desk));
    let left = runs_still(&desk.gh.file("left")).expect("the process left behind runs still");
    assert!(
        began.elapsed() < Duration::from_secs(10),
        "{:?}",
        began.elapsed()
    );
    assert!(asked.status.success(), "{asked:?}");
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
        until("gh waits", || runs_still(&pid_of_gh).is_some());
        let waiting = runs_still(&pid_of_gh).expect("gh runs");
        // SAFETY: this names the one process started above.
        unsafe { libc::kill(running.id().cast_signed(), signal) };
        let ended = running.wait_with_output().expect("it ends");
        assert_eq!(ended.status.signal(), Some(signal), "{ended:?}");
        assert_eq!(text(&ended.stderr), "");
        until("gh is gone", || runs_still(&pid_of_gh) != Some(waiting));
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
    until("gh waits", || runs_still(&pid).is_some());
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
    until("gh has left the terminal", || left().is_some());
    keyboard.write_all(b"\x03").expect("an interrupt is typed");
    std::thread::sleep(Duration::from_millis(300));
    assert!(left().is_some(), "gh goes on");
    assert!(running.try_wait().expect("its state").is_none());
    // SAFETY: this names the one process started above, which hands it to `gh`.
    unsafe { libc::kill(running.id().cast_signed(), libc::SIGTERM) };
    running.wait().expect("it ends");
    until("gh is gone", || runs_still(&pid).is_none());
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
    until("gh waits", || runs_still(&pid).is_some());
    running.kill().expect("the shim is killed");
    running.wait().expect("it ended");
    until("gh is gone", || runs_still(&pid).is_none());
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
    until("gh waits", || runs_still(&pid).is_some());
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
    until("gh is gone", || runs_still(&pid).is_none());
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
