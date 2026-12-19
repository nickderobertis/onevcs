//! What recording reads of `gh`, held to the `gh` installed here.
//!
//! `src/usage/capture.rs` reads a format `gh` documents nowhere and restates its rule for
//! `GH_DEBUG` and `DEBUG`. The gate replays what one release printed
//! (`tests/fixtures/gh-debug/`), so only this can see a later one print something else.
//!
//! It costs no quota: GitHub charges nothing for `rate_limit`, and the rest never leave this
//! host.

use std::process::{Command, Output, Stdio};

use assert_cmd::cargo::CommandCargoExt as _;
use serde_json::Value;
use time::OffsetDateTime;

#[path = "../e2e/usage/header_forms.rs"]
mod header_forms;

/// `gh` itself, or the pass-through in front of it.
#[derive(Clone, Copy)]
enum Asked {
    Directly,
    Through,
}

fn gh(asked: Asked, store: &std::path::Path, arguments: &[&str], env: &[(&str, &str)]) -> Output {
    let mut command = match asked {
        Asked::Directly => Command::new("gh"),
        Asked::Through => {
            let mut command = Command::cargo_bin("onevcs").expect("the binary must be built");
            command.arg("gh");
            command
        }
    };
    command
        .args(arguments)
        .env_remove("GH_DEBUG")
        .env_remove("DEBUG")
        .env("ONEVCS_HOME", store)
        .env(onevcs_usage::DIR_ENV, store)
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .output()
        .expect("gh must be on PATH for the smoke tier")
}

fn records(store: &std::path::Path) -> Vec<Value> {
    let now = OffsetDateTime::now_utc();
    let hour = time::Duration::hours(1);
    onevcs_usage::read(store, now - hour, now + hour)
        .map(|record| serde_json::to_value(record.expect("a record")).expect("JSON"))
        .collect()
}

/// Standard error with what two runs of one call never share taken out.
fn settled(output: &Output) -> Vec<String> {
    String::from_utf8_lossy(&output.stderr)
        .lines()
        .map(|line| {
            let changing = ["* Request at ", "* Request took "]
                .iter()
                .find(|opening| line.starts_with(**opening));
            changing.map_or_else(|| line.to_owned(), |opening| (*opening).to_owned())
        })
        .collect()
}

// Nothing listens on the discard port here, so no request sent this way leaves the host.
const NOWHERE: [(&str, &str); 3] = [
    ("HTTPS_PROXY", "http://127.0.0.1:9"),
    ("GH_TOKEN", "stand-in-of-no-account"),
    ("DBUS_SESSION_BUS_ADDRESS", "disabled:"),
];

#[test]
fn the_installed_gh_takes_a_header_as_recording_reads_one() {
    let store = tempfile::tempdir().expect("a store");
    let env = [&NOWHERE[..], &[("GH_DEBUG", "api")]].concat();
    let forms = header_forms::GIVES_THE_HEADER
        .map(|given| (given, true))
        .into_iter()
        .chain(header_forms::GIVES_NO_HEADER.map(|given| (given, false)));
    for (given, is_header) in forms {
        let arguments = [&["api", "user"], given].concat();
        let direct = gh(Asked::Directly, store.path(), &arguments, &env);
        let shown = String::from_utf8_lossy(&direct.stderr).into_owned();
        // `gh` shows the scheme, and sends its own token under another one.
        let takes_it = shown.contains("> Authorization: bearer ");
        assert_eq!(takes_it, is_header, "{given:?}: {shown}");

        let before = records(store.path()).len();
        let through = gh(Asked::Through, store.path(), &arguments, &env);
        let said = String::from_utf8_lossy(&through.stderr);
        assert!(!said.contains(header_forms::GIVEN), "{given:?}: {said}");
        let made = records(store.path()).split_off(before);
        let sent = shown.matches("* Request to ").count();
        assert_eq!(made.len(), sent, "{given:?}: {shown}");
        for record in made {
            assert_eq!(record["credential"].is_null(), takes_it, "{given:?}");
        }
    }
}

#[test]
fn the_installed_gh_still_prints_what_recording_reads_and_shows_what_it_says_gh_shows() {
    let store = tempfile::tempdir().expect("a store");
    for setting in [
        &[][..],
        &[("GH_DEBUG", "1")],
        &[("GH_DEBUG", "api")],
        &[("GH_DEBUG", "")],
        &[("DEBUG", "1")],
        &[("DEBUG", "api")],
        &[("DEBUG", "verbose")],
        &[("GH_DEBUG", "0"), ("DEBUG", "1")],
    ] {
        let env = [&NOWHERE[..], setting].concat();
        let direct = gh(Asked::Directly, store.path(), &["api", "user"], &env);
        let before = records(store.path()).len();
        let through = gh(Asked::Through, store.path(), &["api", "user"], &env);
        assert_eq!(settled(&through), settled(&direct), "{setting:?}");
        assert_eq!(through.status.code(), direct.status.code(), "{setting:?}");
        let records = records(store.path());
        assert_eq!(records.len(), before + 1, "{setting:?}");
        assert_eq!(records[before]["route"], "/user");
        assert_eq!(records[before]["outcome"], "unanswered");
    }

    let through = gh(Asked::Through, store.path(), &["api", "rate_limit"], &[]);
    let said = String::from_utf8_lossy(&through.stderr).into_owned();
    assert!(
        through.status.success(),
        "gh needs a credential here: {said}"
    );
    assert_eq!(said, "");
    let answer = records(store.path()).pop().expect("its record");
    assert_eq!(answer["route"], "/rate_limit");
    assert_eq!(answer["status"], 200);
    let printed: Value = serde_json::from_slice(&through.stdout).expect("GitHub's answer");
    let read = &answer["rate_limit"];
    assert_eq!(read["resource"], "core", "{answer:#}");
    assert_eq!(read["limit"], printed["resources"]["core"]["limit"]);
    assert!(read["reset"].is_u64(), "{answer:#}");
    assert!(
        answer["credential"]["fingerprint"].is_string(),
        "{answer:#}"
    );
    assert!(answer["duration_ms"].is_u64(), "{answer:#}");
}
