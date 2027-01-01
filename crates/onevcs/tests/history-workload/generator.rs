//! What `onevcs_testing::history` promises a caller that wants a history and does not know
//! how onevcs stores one.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use onevcs_testing::history::{write, History, HistoryShape};
use serde_json::{json, Value};

use crate::support::{said, settle, traced, Host};

/// Every event the history records, without when it was written and where its root is.
fn facts(history: &History) -> BTreeMap<String, Vec<Value>> {
    let root = history.home.parent().expect("a root").display().to_string();
    std::fs::read_dir(history.home.join("streams"))
        .expect("the streams")
        .map(|entry| {
            let path = entry.expect("a stream").path();
            let events = std::fs::read_to_string(&path)
                .expect("a stream")
                .replace(&root, "ROOT")
                .lines()
                .map(|line| {
                    let mut event: Value = serde_json::from_str(line).expect("an event");
                    event.as_object_mut().expect("an object").remove("ts");
                    event
                })
                .collect();
            let name = path
                .file_name()
                .expect("a name")
                .to_string_lossy()
                .into_owned();
            (name, events)
        })
        .collect()
}

#[test]
fn one_shape_and_seed_record_the_same_facts_and_another_seed_others() {
    let signature: fn(&Path, &HistoryShape) -> onevcs::Result<History> = write;
    let shape = HistoryShape {
        repositories: 4,
        sessions: 120,
        bytes_per_session: 17_000,
        undecided_branches: 10,
        seed: 7,
    };
    let root = tempfile::tempdir().expect("a directory");
    let make = |name: &str, shape: &HistoryShape| {
        signature(&root.path().join(name), shape).expect("a history")
    };
    let (one, again) = (make("one", &shape), make("again", &shape));
    assert_eq!(one.undecided, again.undecided);
    assert_eq!(one.undecided.len(), 10);
    let recorded = facts(&one);
    for (name, events) in facts(&again) {
        assert_eq!(recorded[&name], events, "{name}");
    }
    let other = make(
        "other",
        &HistoryShape {
            seed: 8,
            ..shape.clone()
        },
    );
    assert!(recorded != facts(&other), "another seed's are others");

    // What a real history holds: streams naming no branch, a release for every repository,
    // a record for one session in twelve beside the undecided ones', and the mean asked for.
    let named = |events: &Vec<Value>| {
        events
            .iter()
            .any(|event| event["payload"]["branch"].is_string())
    };
    let unnamed = recorded.values().filter(|events| !named(events)).count();
    let share = unnamed as f64 / recorded.len() as f64;
    assert!(
        (0.08..0.16).contains(&share),
        "one in ten names no branch: {share}"
    );
    let released = recorded
        .values()
        .flatten()
        .filter(|event| event["kind"] == "release-observed")
        .count();
    assert_eq!(released, 4, "every repository has a release on record");
    let records = std::fs::read_dir(one.home.join("sessions"))
        .expect("the records")
        .count();
    assert_eq!(records, 10 + (10..120).filter(|at| at % 12 == 0).count());
    let bytes: u64 = std::fs::read_dir(one.home.join("streams"))
        .expect("the streams")
        .map(|entry| entry.expect("a stream").metadata().expect("its size").len())
        .sum();
    let mean = bytes / 120;
    assert!(
        (16_000..18_000).contains(&mean),
        "about the mean asked for: {mean}"
    );

    let heads: BTreeSet<&str> = one.undecided.iter().map(|one| one.head.as_str()).collect();
    assert_eq!(heads.len(), 10, "no commit is in two repositories");

    let refused = write(&one.home, &shape).expect_err("a root that holds something");
    assert!(refused.to_string().contains("must be empty"), "{refused}");
    let none = HistoryShape {
        repositories: 0,
        ..shape
    };
    write(&root.path().join("none"), &none).expect_err("a history of no repository");
}

#[test]
fn the_real_onevcs_answers_over_a_generated_home_and_serves_it_from_its_proof_cache() {
    let host = Host::small();
    for branch in &host.history.undecided {
        let report = host.json(host.home(), &["status", &branch.branch]);
        assert_eq!(report["identity"]["key"], *branch.repository, "{report}");
        assert_eq!(
            report["publication"]["change_url"], *branch.change_url,
            "{report}"
        );
        assert_eq!(report["publication"]["landed"]["state"], "no", "{report}");
        let checkout = host.checkout(&branch.repository);
        assert_eq!(
            host.git(&checkout, &["rev-parse", &branch.branch]),
            branch.head
        );
    }

    // An address routed in a checkout's own configuration is what switches the cache off.
    for alias in ["r0", "r1", "r2"] {
        let checkout = host.checkout(alias);
        let configured = host.git(&checkout, &["config", "--local", "--list"]);
        assert!(
            !configured.to_lowercase().contains("insteadof"),
            "{configured}"
        );
        // A caller that must fetch is routed by the file it is handed.
        host.git(&checkout, &["fetch", "-q", "origin"]);
    }
    settle();
    let asks: Value = host
        .history
        .undecided
        .iter()
        .map(|branch| json!(["landings", branch.repository, branch.branch]))
        .collect();
    let first = said(&mut host.asks(host.home(), &asks));
    let kept = traced(&host.asks(host.home(), &asks));
    assert_eq!(kept.said, first);
    // Git is asked where its programs are, once a process, which is how a proof is keyed by
    // the git that made it; every answer about a repository is the cache's.
    let asked: Vec<&String> = kept
        .git
        .iter()
        .filter(|ran| !ran.contains("--exec-path"))
        .collect();
    assert!(
        asked.is_empty(),
        "a repeated read asks git nothing: {asked:?}"
    );
}
