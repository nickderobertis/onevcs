//! `onevcs recoverable` at its default detail, answered from the decision record and held to
//! the same read with every branch worked out afresh.

use std::process::Command;

use onevcs::Lifecycle;
use serde_json::Value;

use crate::decisions_support::{gain_unrelated, landed_on_main, run, set, Host};
use crate::support::{release, said};

/// The rows of the default detail, and the branches the read worked out.
fn rows(host: &Host, all: bool, recorded: bool) -> Vec<Value> {
    let mut read = Command::new(release("onevcs"));
    read.args(["recoverable", "--json"])
        .args(all.then_some("--all"))
        .current_dir(&host.root)
        .env("ONEVCS_HOME", &host.home)
        .env("HOME", &host.root)
        .env("ONEVCS_DECISION_DIAGNOSTICS", &host.diagnostics)
        .env("ONEVCS_USAGE_DISABLE", "1");
    if !recorded {
        read.env("ONEVCS_DECISION_RECORD", "off");
    }
    let _ = std::fs::remove_file(&host.diagnostics);
    serde_json::from_str(&said(&mut read)).expect("a list of rows")
}

fn named(rows: &[Value]) -> Vec<&str> {
    let mut names: Vec<&str> = rows
        .iter()
        .map(|row| row["branch"]["branch"].as_str().expect("a branch"))
        .collect();
    names.sort_unstable();
    names
}

/// Both reports from the record are the ones worked out afresh, field for field, and asked
/// again work nothing out.
fn holds(host: &Host, step: &str, default: &[&str], all: &[&str]) {
    for (every, expected) in [(false, default), (true, all)] {
        let afresh = rows(host, every, false);
        assert_eq!(rows(host, every, true), afresh, "{step}, --all {every}");
        assert_eq!(
            rows(host, every, true),
            afresh,
            "{step}, --all {every}, again"
        );
        let account = std::fs::read_to_string(&host.diagnostics).expect("the read's account");
        let account: Value = serde_json::from_str(account.trim()).expect("one read's account");
        assert_eq!(account["derived"], serde_json::json!([]), "{step}");
        let served = account["served"].as_u64().expect("a count");
        assert!(served >= expected.len() as u64, "{step}: {served} served");
        assert_eq!(named(&afresh), expected, "{step}, --all {every}");
        for row in &afresh {
            let why = row["stopped_because"].as_str().unwrap_or_default();
            assert!(!why.is_empty(), "{step}: the default says why: {row}");
        }
    }
}

#[test]
fn the_default_report_from_its_record_is_the_one_worked_out_afresh() {
    let host = Host::new();
    std::fs::write(host.repo.join("long.txt"), "line\n".repeat(40)).expect("a file");
    run(&host.repo, &["add", "."]);
    run(&host.repo, &["commit", "-q", "-m", "chore: a file to cut"]);
    run(&host.repo, &["push", "-q", "origin", "main"]);
    for branch in ["work/a", "work/b", "work/c"] {
        host.branch(branch);
    }
    // What only the default detail shows: a branch that removes more than it adds, one whose
    // commits name the base they were cut for, and one marked incomplete under a prefix this
    // host does not read.
    let committed = |branch: &str, message: &str, change: &dyn Fn()| {
        run(&host.repo, &["checkout", "-q", "-b", branch, "main"]);
        change();
        run(&host.repo, &["add", "."]);
        run(&host.repo, &["commit", "-q", "-m", message]);
        run(&host.repo, &["checkout", "-q", "main"]);
        host.session(branch, Lifecycle::Closed);
    };
    let writes = |name: &str| std::fs::write(host.repo.join(name), "one\n").expect("a file");
    committed("work/cut", "feat: cut it", &|| {
        std::fs::write(host.repo.join("long.txt"), "line\n").expect("a file");
    });
    committed(
        "work/on",
        "feat: on another\n\nOnevcs-Change-Base: work/a",
        &|| {
            writes("on.txt");
        },
    );
    committed(
        "work/odd",
        "chore: preserve\n\nElsewhere-Status: incomplete",
        &|| {
            writes("odd.txt");
        },
    );
    // Ordinary settings of a checkout with large files, a submodule and worktrees.
    for (key, value) in [
        ("lfs.repositoryformatversion", "0"),
        ("lfs.https://lfs.example.invalid/it.access", "basic"),
        ("submodule.vendor.url", "https://example.invalid/vendor.git"),
        ("submodule.vendor.active", "true"),
        ("extensions.worktreeConfig", "true"),
    ] {
        run(&host.repo, &["config", key, value]);
    }

    let every = [
        "work/a", "work/b", "work/c", "work/cut", "work/odd", "work/on",
    ];
    holds(&host, "first", &every, &every);
    let shown = rows(&host, false, true);
    let row = |branch: &str| {
        let found = shown.iter().find(|row| row["branch"]["branch"] == branch);
        found.expect("a row")
    };
    assert!(
        row("work/cut")["net_negative"].is_object(),
        "{}",
        row("work/cut")
    );

    gain_unrelated(&host, 3);
    holds(&host, "the base moved", &every, &every);

    host.branch("work/d");
    let with_d = [
        "work/a", "work/b", "work/c", "work/cut", "work/d", "work/odd", "work/on",
    ];
    holds(&host, "a branch added", &with_d, &with_d);

    landed_on_main(&host, "work/b", "squash");
    let without_b: Vec<&str> = with_d
        .into_iter()
        .filter(|name| *name != "work/b")
        .collect();
    holds(&host, "a branch landed", &without_b, &with_d);

    // The base going on to change what a landed branch changed, which its own record cannot
    // be asked about: the record of a landing is never worked out again.
    std::fs::write(host.repo.join("work-b"), "changed since\n").expect("a file");
    run(&host.repo, &["add", "."]);
    run(
        &host.repo,
        &["commit", "-q", "-m", "chore: change it since"],
    );
    gain_unrelated(&host, 1);
    holds(
        &host,
        "the base changed what had landed",
        &without_b,
        &with_d,
    );
    assert_eq!(set(&with_d).len(), with_d.len());
}
