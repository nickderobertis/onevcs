//! The repositories a launch asks the holders of, and the records their sessions left.

use std::collections::BTreeMap;
use std::io::{BufRead as _, BufReader};

use onevcs::testing::{self, Ref, SessionSeed, Token};
use onevcs::Lifecycle;
use serde_json::{json, Value};

use crate::support::Host;

/// Eight repositories of a full history, and how many session records each is given: an
/// owner has gone from every one of them.
const ASKED: [(&str, usize); 8] = [
    ("github.com/synthetic/r1", 5),
    ("github.com/synthetic/r2", 8),
    ("github.com/synthetic/r3", 12),
    ("github.com/synthetic/r5", 15),
    ("github.com/synthetic/r6", 19),
    ("github.com/synthetic/r7", 22),
    ("github.com/synthetic/r9", 26),
    ("github.com/synthetic/r10", 30),
];

/// The one question about all eight.
pub fn of_eight() -> Value {
    let asked = ASKED.iter().map(|(repository, _)| *repository);
    json!([std::iter::once("holders-of")
        .chain(asked)
        .collect::<Vec<_>>()])
}

/// How many records each repository has.
fn recorded(host: &Host) -> BTreeMap<String, usize> {
    let mut recorded = BTreeMap::new();
    for entry in std::fs::read_dir(host.home().join("sessions")).expect("the records") {
        let record = std::fs::read(entry.expect("a record").path()).expect("a record");
        let record: Value = serde_json::from_slice(&record).expect("JSON");
        assert_eq!(record["owner_pid"], 0, "nobody owns it: {record}");
        let identity = record["identity"].as_str().expect("an identity");
        *recorded.entry(identity.to_owned()).or_default() += 1;
    }
    recorded
}

/// Give each of the eight its records, of landed sessions of its own that left only a
/// stream: the history's own spread leaves most repositories fewer than a busy one has.
pub fn leave_records(host: &Host) {
    let mut recorded = recorded(host);
    for entry in std::fs::read_dir(host.home().join("streams")).expect("the streams") {
        let path = entry.expect("a stream").path();
        let token = path.file_stem().expect("a name").to_string_lossy();
        let record = host.home().join(format!("sessions/{token}.json"));
        if !token.starts_with("s-") || record.exists() {
            continue;
        }
        let stream = BufReader::new(std::fs::File::open(&path).expect("a stream"));
        let opened = stream
            .lines()
            .map(|line| serde_json::from_str(&line.expect("a line")).expect("an event"))
            .find(|event: &Value| event["kind"] == "session-opened")
            .expect("every session opened");
        let said = |key: &str| opened["payload"][key].as_str().expect("text").to_owned();
        let identity = said("identity");
        let wanted = ASKED.iter().find(|(asked, _)| *asked == identity);
        let has = recorded.entry(identity.clone()).or_default();
        if wanted.is_none_or(|(_, wanted)| *has >= *wanted) {
            continue;
        }
        *has += 1;
        let seed = SessionSeed {
            token: Token::try_from(token.into_owned()).expect("a token"),
            alias: identity.rsplit('/').next().expect("a name").to_owned(),
            identity,
            branch: Ref::try_from(said("branch")).expect("a branch"),
            checkout: said("execution_checkout").into(),
            clone: said("clone").into(),
            worktree: said("worktree").into(),
            state: Lifecycle::Closed,
            labels: BTreeMap::new(),
        };
        testing::write_session(host.home(), &seed).expect("a record");
    }
    for (repository, wanted) in ASKED {
        assert_eq!(recorded[repository], wanted, "{repository}: the workload");
    }
}
