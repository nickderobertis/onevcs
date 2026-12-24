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
use sha2::Digest as _;
use time::OffsetDateTime;

#[path = "../e2e/usage/header_forms/lists.rs"]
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

fn fingerprint(token: &str) -> String {
    let digest = sha2::Sha256::digest(token);
    digest[..4]
        .iter()
        .map(|byte| format!("{byte:02x}"))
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
        .map(|given| (given, true, false))
        .into_iter()
        .chain(header_forms::NAMES_NO_HEADER.map(|given| (given, false, true)))
        .chain(header_forms::ONLY_READS_LIKE_ONE.map(|given| (given, false, false)));
    for (given, is_header, is_credited) in forms {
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
        let [made] = records(store.path())
            .split_off(before)
            .try_into()
            .expect("one record");
        assert_eq!(made["credential"].is_object(), is_credited, "{given:?}");
    }
}

#[test]
fn the_installed_gh_takes_its_token_from_where_recording_looks_for_it() {
    let home = tempfile::tempdir().expect("a home");
    let path = |name: &str| home.path().join(name);
    let place = |name: &str| path(name).display().to_string();
    let (own, shared) = (place("own"), place("shared"));
    let settled = place(".");
    // `gh`'s own configuration and login stay out of it.
    let alone = [
        ("HOME", settled.as_str()),
        ("AppData", ""),
        ("GH_CONFIG_DIR", ""),
        ("XDG_CONFIG_HOME", ""),
        ("GH_TOKEN", ""),
        ("GITHUB_TOKEN", ""),
        ("HTTPS_PROXY", "http://127.0.0.1:9"),
        ("DBUS_SESSION_BUS_ADDRESS", "disabled:"),
    ];
    let cases: [(&[(&str, &str)], &str); 6] = [
        (&[], ".config/gh"),
        (&[("XDG_CONFIG_HOME", &shared)], "shared/gh"),
        (
            &[("XDG_CONFIG_HOME", &shared), ("GH_CONFIG_DIR", &own)],
            "own",
        ),
        (&[("GITHUB_TOKEN", "ghs_second")], ".config/gh"),
        (
            &[("GITHUB_TOKEN", "ghs_second"), ("GH_TOKEN", "ghp_first")],
            ".config/gh",
        ),
        (&[("GH_TOKEN", "ghp_first")], ".config/gh"),
    ];
    for (number, (set, configuration)) in cases.into_iter().enumerate() {
        let store = path(&format!("store-{number}"));
        let env = [&alone[..], set].concat();
        std::fs::create_dir_all(path(configuration)).expect("a configuration");
        // Signed in once and then again, which is what has the kept fingerprint asked for anew.
        for login in ["gho_earlier", "gho_a-later-one"] {
            let hosts = format!("github.com:\n    oauth_token: {login}\n    user: nobody\n");
            std::fs::write(path(configuration).join("hosts.yml"), hosts).expect("hosts.yml");
            let arguments = ["auth", "token", "--hostname", "github.com"];
            let held = gh(Asked::Directly, &store, &arguments, &env);
            let held = String::from_utf8(held.stdout).expect("a token");
            assert!(!held.trim().is_empty(), "{set:?}: gh finds a token");
            gh(Asked::Through, &store, &["api", "user"], &env);
            let made = records(&store).pop().expect("a record");
            assert_eq!(
                made["credential"]["fingerprint"],
                fingerprint(held.trim()),
                "{set:?}, signed in as {login}"
            );
        }
    }
}

#[test]
fn the_installed_gh_names_an_operation_and_marks_an_answer_of_its_own_as_recording_reads_them() {
    let store = tempfile::tempdir().expect("a store");
    let query = "query=query Named { viewer { login } }";
    let arguments = ["api", "graphql", "-f", query];
    gh(Asked::Through, store.path(), &arguments, &NOWHERE);
    let asked = records(store.path()).pop().expect("a record");
    assert_eq!(asked["kind"], "graphql");
    assert_eq!(asked["operation"], "Named");

    // A cache of this test's own, so the first is GitHub's answer and the second `gh`'s.
    let cache = store.path().join("cache").display().to_string();
    let env = [("XDG_CACHE_HOME", cache.as_str())];
    let mut outcomes = Vec::new();
    for _ in 0..2 {
        let arguments = ["api", "rate_limit", "--cache", "1h"];
        let ended = gh(Asked::Through, store.path(), &arguments, &env);
        assert!(ended.status.success(), "gh needs a credential here");
        let made = records(store.path()).pop().expect("a record");
        outcomes.push(made["outcome"].clone());
        // GitHub dates an answer to the second.
        std::thread::sleep(std::time::Duration::from_millis(2100));
    }
    assert_eq!(outcomes, ["answered", "cached"]);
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
