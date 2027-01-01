//! This build and the published onevcs 0.78.1, which engines running on a host embed for as
//! long as they live, reading one state root in turn.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use onevcs::testing::{self, Ref, SessionSeed, Token};
use onevcs::{EventKind, Lifecycle};
use serde_json::{json, Value};

use crate::support::{release, said, settle, Host};

/// The released program, which `just bootstrap` fetches from PyPI.
fn released() -> PathBuf {
    let program =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tools/onevcs-0.78.1/onevcs");
    assert!(
        program.is_file(),
        "the published onevcs 0.78.1 is not at {}; run `just bootstrap`, which fetches it",
        program.display()
    );
    let says = said(Command::new(&program).arg("--version"));
    assert!(says.contains("0.78.1"), "{says}");
    program
}

const REPOSITORY: &str = "github.com/synthetic/r0";

/// A branch of one commit nobody published, and the closed session that made it.
fn unpublished(host: &Host, name: &str) {
    let checkout = host.checkout(REPOSITORY);
    let token = format!("s-{}", name.replace('/', "-"));
    host.git(&checkout, &["checkout", "-q", "-b", name, "main"]);
    std::fs::write(checkout.join(name.replace('/', "-")), name).expect("a file");
    host.git(&checkout, &["add", "."]);
    host.git(&checkout, &["commit", "-q", "-m", &format!("feat: {name}")]);
    host.git(&checkout, &["checkout", "-q", "main"]);
    let run = host.root.join("history/sessions").join(&token);
    testing::write_session(
        host.home(),
        &SessionSeed {
            token: Token::try_from(token.clone()).expect("a token"),
            identity: REPOSITORY.to_owned(),
            alias: "r0".to_owned(),
            branch: Ref::try_from(name.to_owned()).expect("a branch"),
            checkout,
            clone: run.join("clone"),
            worktree: run.join("worktree"),
            state: Lifecycle::Closed,
            labels: BTreeMap::new(),
        },
    )
    .expect("a session");
    let opened = json!({"branch": name, "identity": REPOSITORY});
    host.records(&token, REPOSITORY, &[(EventKind::SessionOpened, opened)]);
}

/// What `program` answers over `home` to everything asked here.
fn answers(host: &Host, program: &Path, home: &Path) -> Vec<String> {
    let branch = &host.history.undecided[0];
    let other = &host.history.undecided[2];
    let asked: [&[&str]; 7] = [
        &["status", &branch.branch, "--json"],
        &["status", &branch.change_url, "--json"],
        &["status", &other.branch, "--json"],
        &["recoverable", "--json"],
        &["recoverable", "--json", "--all"],
        &["recoverable", "--json", "--detail", "decision"],
        // Through the index of branches, which both keep and both read.
        &["recoverable", "--json", "--session", "s-work-one"],
    ];
    if program == release("onevcs") {
        // And as this build's landing reads keep it, in a process of their own.
        let landings = json!([["landings", branch.repository, branch.branch, other.branch]]);
        said(&mut host.asks(home, &landings));
    }
    asked
        .iter()
        .map(|args| {
            said(host.program(program, home).args(*args))
                .replace(&*home.to_string_lossy(), &host.home().to_string_lossy())
        })
        .collect()
}

/// Every file under `home` that a read keeps what it learned in, by its path.
fn kept(home: &Path, under: &[&str]) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut pending: Vec<PathBuf> = under.iter().map(|name| home.join(name)).collect();
    while let Some(path) = pending.pop() {
        if path.is_file() {
            found.insert(path.clone(), std::fs::read(&path).expect("a file"));
        }
        for entry in std::fs::read_dir(&path).into_iter().flatten() {
            pending.push(entry.expect("an entry").path());
        }
    }
    found
}

/// The documents both builds read and write, and the ones only this one does.
const SHARED: [&str; 4] = [
    "registry.json",
    "cache/recoverable/v1/streams-stamps.json",
    "cache/recoverable/v1/streams-index.json",
    "decisions/v1",
];
const OWN: [&str; 2] = [
    "cache/recoverable/v1/streams-addresses.json",
    "decisions/shown-v1",
];

#[test]
fn the_released_onevcs_and_this_build_share_one_state_root_in_turn() {
    let (older, newer) = (released(), release("onevcs"));
    let host = Host::small();
    for name in ["work/one", "work/two", "work/three"] {
        unpublished(&host, name);
    }
    settle();

    let writes: [(&str, &dyn Fn()); 4] = [
        ("nothing yet", &|| {}),
        ("a landing recorded", &|| {
            let sha = host.squashes(REPOSITORY, &host.history.undecided[0].branch);
            let landed = json!({"identity": REPOSITORY, "sha": sha});
            let token = &host.history.undecided[0].session;
            host.records(token, REPOSITORY, &[(EventKind::MergeCompleted, landed)]);
        }),
        ("a branch made", &|| unpublished(&host, "work/four")),
        ("a branch landed", &|| {
            let checkout = host.checkout(REPOSITORY);
            host.git(
                &checkout,
                &["merge", "-q", "--no-ff", "-m", "merge", "work/two"],
            );
            host.git(&checkout, &["push", "-q", "origin", "main"]);
        }),
    ];
    let registry = kept(host.home(), &["registry.json"]);
    for (step, write) in writes {
        write();
        // Each reads what the other left, and the older one again after this one.
        for (who, program) in [
            ("older", &older),
            ("newer", &newer),
            ("older again", &older),
        ] {
            let here = answers(&host, program, host.home());
            let bare = answers(&host, program, &host.without_its_caches());
            assert_eq!(here, bare, "{step}: {who}");
        }
    }
    let rows: Value = serde_json::from_str(&answers(&host, &newer, host.home())[3]).expect("rows");
    assert_eq!(
        rows.as_array().expect("rows").len(),
        3,
        "the premise: {rows}"
    );

    // Nothing written between them: neither touches a byte the other left.
    settle();
    for program in [&older, &newer, &older, &newer] {
        answers(&host, program, host.home());
    }
    let (shared, own) = (kept(host.home(), &SHARED), kept(host.home(), &OWN));
    assert!(
        own.len() >= 2,
        "the premise: this build keeps files of its own"
    );
    for (who, program) in [
        ("older", &older),
        ("newer", &newer),
        ("older again", &older),
    ] {
        answers(&host, program, host.home());
        assert!(
            kept(host.home(), &SHARED) == shared,
            "{who}: rewrote what both keep"
        );
        assert!(
            kept(host.home(), &OWN) == own,
            "{who}: rewrote this build's own"
        );
    }
    assert!(
        kept(host.home(), &["registry.json"]) == registry,
        "no registry migrated"
    );
    let stamps = std::fs::read_to_string(host.home().join(SHARED[1])).expect("the index");
    let (_, body) = stamps.split_once('\n').expect("a digest and a body");
    let body: Value = serde_json::from_str(body).expect("JSON");
    assert_eq!(body["version"], 4, "the index both read stays as it was");
}
