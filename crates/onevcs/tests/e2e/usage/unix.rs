//! The recording journeys that need a POSIX host: a verb over a real session, a prompt, a
//! process left behind, and signals.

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
    token: String,
    branch: String,
}

impl Working {
    fn at(desk: &Desk) -> Self {
        let fixture = Fixture::on_github(
            "{publication: change-direct, approvals: none}",
            "acme/alpha",
        );
        let (token, _) = fixture.open(&["--branch", "feature/recorded"]);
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
            token,
            branch: "feature/recorded".to_owned(),
        }
    }

    /// `onevcs change show` of it, its `gh` whatever `PATH` finds on `desk`.
    fn shown(&self, desk: &Desk) -> Command {
        let mut command = desk.onevcs();
        command
            .args(["change", "show", &self.token])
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
fn a_refusal_is_read_by_a_verb_as_it_was_before_its_requests_were_recorded() {
    let desk = Desk::new();
    let working = Working::at(&desk);
    std::fs::remove_dir_all(desk.gh.file("answers")).expect("another answer");
    std::fs::create_dir(desk.gh.file("answers")).expect("another answer");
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
    desk.gh.answers("repos/acme/alpha/pulls", &limited);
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
    std::fs::remove_dir_all(desk.gh.file("answers")).expect("another answer");
    std::fs::create_dir(desk.gh.file("answers")).expect("another answer");
    desk.gh.answers("", &answer.clone().with("status", "3"));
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
    std::fs::remove_dir_all(desk.gh.file("answers")).expect("another answer");
    std::fs::create_dir(desk.gh.file("answers")).expect("another answer");
    desk.gh.answers("", &answer);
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
    let shim = desk.path("shim").join("gh");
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

#[test]
fn a_signal_sent_to_the_shim_ends_gh_and_what_gh_asked_is_recorded() {
    use std::os::unix::process::ExitStatusExt as _;

    let desk = Desk::new();
    desk.installs_the_shim();
    let pid_of_gh = desk.path("pid");
    // A `gh` that has asked something and waits, as `gh run watch` does between two reads.
    let debug = desk.captured("rest-query").debug();
    std::fs::write(desk.path("debug"), debug).expect("its debug output");
    let script = format!(
        "#!/bin/sh\n[ \"$1\" = auth ] && {{ echo {HELD}; exit 0; }}\ncat '{}' >&2\necho $$ > '{}'\nexec sleep 30\n",
        desk.path("debug").display(),
        pid_of_gh.display()
    );
    let gh = desk.path("waiting");
    std::fs::write(&gh, script).expect("a gh that waits");
    std::fs::set_permissions(&gh, std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .expect("executable");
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
    let mut part = vec![0; 16 * 1024];
    loop {
        std::thread::sleep(Duration::from_millis(60));
        match stderr.read(&mut part).expect("what it says") {
            0 => break,
            got => read.extend_from_slice(&part[..got]),
        }
    }
    assert!(running.wait().expect("it ends").success());
    assert_eq!(read.len(), said.len());
    assert_eq!(text(&read), said);
    assert_eq!(desk.records().len(), 1);
}
