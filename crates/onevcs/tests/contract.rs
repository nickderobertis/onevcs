//! The contract suite.
//!
//! Every fixture here is **extracted from `docs/contract.md`** rather than
//! copied out of it, so the approved contract and the types that implement it
//! cannot drift: edit one without the other and this fails. What it holds:
//!
//! * the envelope fixture round-trips through [`Envelope`] with nothing dropped,
//!   added, or retyped, for every `source` and every event kind;
//! * the event kinds the contract lists are exactly [`EventKind`]'s variants;
//! * the rules fixture round-trips through [`RulesFile`], and `--policy` spells
//!   its values the same way the file does;
//! * the CLI usage block and clap's parser name the same commands and flags;
//! * the declared struct fields and trait methods exist with those names; and
//! * malformed input is rejected at the boundary rather than silently accepted.
//!
//! Alongside them, the reconciliations that hold the *release* to what the crate
//! is: the smoke script and the platform-target table below, and the packaging
//! inputs — every path the release archive and the npm launcher name has to be a
//! path this repository has.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroUsize;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use clap::CommandFactory;
use onemessagebus::{Admits, Kind};
use onevcs::cli::Cli;
use onevcs::declaration::{self, Declaration, RepositoryPath};
use onevcs::registry::{Checkout, Identity, Registry};
use onevcs::releases::{
    Acknowledgement, Adoption, Baseline, BaselineRecord, DeclarationPolicy, DeclarationSource,
    Discovery, Probe, ReleaseAnswer, ReleaseDefault, ReleaseMethod, ReleaseRule, ReleaseSource,
    ReleaseStatus, ReleaseStyle, ReleaseTarget, ReleasesFile, RepositoryReleases,
    SupersededRelease, TargetName, TargetRelease, TargetSource,
};
use onevcs::rules::{
    Approvals, BaseMerge, Checks, Drafts, Policy, Rule, RuleMatch, RulesFile, WaitSeconds,
};
use onevcs::workspaces::{MaintenanceCommand, WorkspaceDefault, WorkspacesFile};
use onevcs::{
    ArmedMerge, ArtifactId, ArtifactRef, Bound, ChangeChecks, ChangeDescription, ChangeId,
    ChangeRequest, ChangeSpec, Check, CheckSource, CheckState, Description, Dimensions,
    DraftReason, Envelope, Error, EventFilter, EventKind, EventMatcher, FailureKind, Git, GitHub,
    HeldBy, Holding, IdentityMaintenance, IdentityOutcome, Ineligibility, IneligibleSlot, Labels,
    Landed, LandingEvidence, Lifecycle, LineChange, Liveness, MaintainReport, MaintenanceOutcome,
    MatchFields, MergeOutcome, MergePolicy, NetNegative, OnOrigin, OpenConflict, Phase, PhaseOf,
    PoolStatus, PreservedBranch, ProtectionSource, Provenance, Providers, PruneReport, Publication,
    PublishOutcome, PublishRequest, Recoverable, RemoteHost, RequiredChecks, Retention, Scope,
    Selection, Session, SessionChange, SessionHolder, SessionRecord, SessionRequest, SessionToken,
    Sha, Significance, SlotMaintenance, SlotOutcome, SlotState, SlotStatus, Source, Span, Subject,
    TermScope, Url, Vcs, WorkspaceCapacity, DIMENSIONS, RESERVED_LABELS, SOURCE_WORD,
};
use serde_json::{json, Value};

#[path = "../src/yaml/options.rs"]
mod yaml_options;

/// A YAML document read as `T` the way the crate reads its host files.
fn yaml<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, serde_saphyr::Error> {
    serde_saphyr::from_str_with_options(text, yaml_options::options())
}

/// The approved contract, read from the repository rather than embedded here.
fn contract() -> String {
    let path = contract_path();
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("cannot read the contract at {}: {e}", path.display()))
}

fn contract_path() -> PathBuf {
    // `crates/onevcs` -> the workspace root.
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/contract.md")
        .canonicalize()
        .expect("docs/contract.md must exist beside the crate that implements it")
}

#[test]
fn a_consumer_of_both_crates_resolves_one_vcs_and_one_bus() {
    let crate_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let fixture = crate_root.join("tests/fixtures/dual-consumer");
    let consumer = tempfile::tempdir().expect("a temporary consumer directory");
    std::fs::create_dir(consumer.path().join("src")).expect("the consumer source directory exists");
    std::fs::copy(
        fixture.join("src/lib.rs"),
        consumer.path().join("src/lib.rs"),
    )
    .expect("the consumer source is copied");
    std::fs::copy(
        crate_root.join("../../Cargo.lock"),
        consumer.path().join("Cargo.lock"),
    )
    .expect("the finished workspace lockfile seeds the consumer resolution");

    let path = |path: PathBuf| path.to_string_lossy().replace('\\', "/");
    let manifest = std::fs::read_to_string(fixture.join("Cargo.toml"))
        .expect("the consumer manifest is readable")
        .replace(
            "../../../../onevcs-testing",
            &path(crate_root.join("../onevcs-testing")),
        )
        .replace("../../..", &path(crate_root.to_path_buf()));
    let manifest_path = consumer.path().join("Cargo.toml");
    std::fs::write(&manifest_path, manifest).expect("the temporary consumer manifest is written");
    let output = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--format-version",
            "1",
            "--offline",
            "--manifest-path",
        ])
        .arg(&manifest_path)
        .output()
        .expect("Cargo runs for the downstream consumer");
    assert!(
        output.status.success(),
        "the downstream consumer resolves:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let metadata: Value = serde_json::from_slice(&output.stdout).expect("cargo metadata is JSON");
    let packages = metadata["packages"]
        .as_array()
        .expect("cargo metadata lists packages");
    for (name, version) in [
        ("onevcs", env!("CARGO_PKG_VERSION")),
        ("onemessagebus", "0.11.0"),
    ] {
        let matches: Vec<_> = packages
            .iter()
            .filter(|package| package["name"] == name)
            .collect();
        assert_eq!(
            matches.len(),
            1,
            "the consumer must resolve exactly one {name}: {matches:?}"
        );
        assert_eq!(
            matches[0]["version"], version,
            "the consumer must resolve the adopted {name}"
        );
    }
    // The event vocabulary is this crate's own now, so nothing a consumer links
    // reaches the retired profile crate — not `onevcs`, not `onevcs-testing`, and
    // not the bus core between them.
    assert!(
        !packages
            .iter()
            .any(|package| package["name"] == "onemessagebus-agent"),
        "a consumer still resolves onemessagebus-agent: {packages:?}"
    );
}

/// Every fenced code block in the contract, as `(language, body)`. The language
/// is empty for a bare ``` fence.
fn fenced_blocks(doc: &str) -> Vec<(String, String)> {
    let mut blocks = Vec::new();
    let mut open: Option<(String, Vec<&str>)> = None;
    for line in doc.lines() {
        match (line.strip_prefix("```"), &mut open) {
            (Some(_), Some((language, body))) => {
                blocks.push((std::mem::take(language), body.join("\n")));
                open = None;
            }
            (Some(language), None) => open = Some((language.trim().to_owned(), Vec::new())),
            (None, Some((_, body))) => body.push(line),
            (None, None) => {}
        }
    }
    assert!(open.is_none(), "the contract has an unclosed code fence");
    blocks
}

/// The two regions of the contract file: the amendments recorded above the
/// horizontal rule, and the approved text committed verbatim below it.
///
/// Every fixture says which region it comes from, so an amendment that has to
/// spell a fixture of its own — a later schema version, say — cannot silently
/// become the one an assertion about the approved text reads.
fn regions() -> (String, String) {
    let doc = contract();
    let (amendments, approved) = doc
        .split_once("\n---\n")
        .expect("the contract separates its amendments from the approved text with a rule");
    (amendments.to_owned(), approved.to_owned())
}

/// The single block written in `language` in the approved text.
fn block(language: &str) -> String {
    only_block(language, &regions().1, "the approved contract")
}

/// The one `rust` block in the amendments that declares `marker`.
///
/// Amendments accumulate, and each one that widens the surface spells its own
/// declarations — so a block is found by what it declares rather than by being the
/// only one of its language, which stopped being true with the second such
/// amendment.
fn amendment_declaring(marker: &str) -> String {
    amendment_block_declaring("rust", marker)
}

/// The one `yaml` block in the amendments that spells `marker`.
///
/// The same move the Rust blocks made, one amendment later: the version 2 rules
/// file was the only YAML fixture above the rule until the filter grammar landed
/// beside it, and "the only block of its language" stopped identifying either.
fn amendment_yaml_spelling(marker: &str) -> String {
    amendment_block_declaring("yaml", marker)
}

fn amendment_block_declaring(language: &str, marker: &str) -> String {
    let matching: Vec<String> = fenced_blocks(&regions().0)
        .into_iter()
        .filter(|(found, body)| found == language && body.contains(marker))
        .map(|(_, body)| body)
        .collect();
    assert_eq!(
        matching.len(),
        1,
        "exactly one `{language}` amendment must declare {marker:?}; found {}",
        matching.len()
    );
    matching.into_iter().next().expect("checked above")
}

fn only_block(language: &str, region: &str, named: &str) -> String {
    let matching: Vec<String> = fenced_blocks(region)
        .into_iter()
        .filter(|(found, _)| found == language)
        .map(|(_, body)| body)
        .collect();
    assert_eq!(
        matching.len(),
        1,
        "{named} must hold exactly one `{language}` block; found {}",
        matching.len()
    );
    matching.into_iter().next().expect("checked above")
}

/// Every span the contract wrote in backticks on the lines introduced by `prefix`.
///
/// Every such line, rather than the first: amendments accumulate, and each one that
/// adds or retires an event kind says so where it is written. Reading only the first
/// would make the second amendment to do it silently invisible — which is exactly the
/// drift this reconciliation exists to catch.
fn backticked_on_line(prefix: &str) -> Vec<String> {
    let doc = contract();
    let lines: Vec<&str> = doc
        .lines()
        .filter(|line| line.starts_with(prefix))
        .collect();
    assert!(
        !lines.is_empty(),
        "the contract has no line starting with {prefix:?}"
    );
    let mut spans = Vec::new();
    for line in lines {
        let mut rest = line;
        while let Some(start) = rest.find('`') {
            rest = &rest[start + 1..];
            let end = rest.find('`').expect("a backtick span must be closed");
            spans.push(rest[..end].to_owned());
            rest = &rest[end + 1..];
        }
    }
    spans
}

/// The envelope fixture with its `<placeholder>` values replaced by real ones,
/// so the shape the contract declares can actually be parsed.
///
/// The amendment's copy, which is the approved one plus `phase` —
/// `the_phase_the_amendment_adds_is_the_approved_envelope_and_one_more_key` below
/// holds the two to being that and nothing more, so reading the wider fixture here
/// cannot become a way to slip a second key past the approved shape.
fn envelope_fixture(source: &str, kind: &str) -> Value {
    let mut fixture: Value = serde_json::from_str(&amendment_block_declaring("json", "\"phase\""))
        .expect("the envelope fixture must be JSON");
    let object = fixture.as_object_mut().expect("the envelope is an object");
    object["ts"] = json!("2026-08-07T12:34:56.789Z");
    object["stream"] = json!("onevcs-7f3a9c2e");
    object["source"] = json!(source);
    object["kind"] = json!(kind);
    object["phase"] = json!(phase_name(
        Phase::of(serde_json::from_value(json!(kind)).expect("a kind the contract names"))
            // `push` is the one kind whose phase its producer decides; the fixture
            // has to carry some phase, and the fixture's own kind is a placeholder.
            .unwrap_or(Phase::Development)
    ));
    fixture
}

/// The `phase` alternatives the amendment's fixture lists as `a|b|c|d`.
fn fixture_phases() -> Vec<String> {
    let fixture: Value = serde_json::from_str(&amendment_block_declaring("json", "\"phase\""))
        .expect("the envelope fixture must be JSON");
    fixture["phase"]
        .as_str()
        .expect("phase is a string")
        .split('|')
        .map(str::to_owned)
        .collect()
}

fn phase_name(phase: Phase) -> String {
    serde_json::to_value(phase)
        .expect("a phase serializes")
        .as_str()
        .expect("as a string")
        .to_owned()
}

/// The `source` alternatives the fixture lists as `a|b|c`.
fn fixture_sources() -> Vec<String> {
    let fixture: Value = serde_json::from_str(&amendment_block_declaring("json", "\"phase\""))
        .expect("the envelope fixture must be JSON");
    fixture["source"]
        .as_str()
        .expect("source is a string")
        .split('|')
        .map(str::to_owned)
        .collect()
}

/// Every event kind, proven exhaustive by the match below: adding a variant
/// without listing it here stops compiling.
fn all_event_kinds() -> Vec<EventKind> {
    let kinds = vec![
        EventKind::SessionOpened,
        EventKind::Fetch,
        EventKind::LockWait,
        EventKind::LockAcquired,
        EventKind::CommitPreserved,
        EventKind::BranchPreserved,
        EventKind::BranchReplaced,
        EventKind::Push,
        EventKind::ChangeOpened,
        EventKind::ChangeDrafted,
        EventKind::DraftLifted,
        EventKind::DraftLiftedEarly,
        EventKind::DraftKeptForReview,
        EventKind::ChecksSettled,
        EventKind::ChangeDescribed,
        EventKind::ChangeCheck,
        EventKind::ChangeMerged,
        EventKind::BaseArrived,
        EventKind::MergeQueued,
        EventKind::MergeCompleted,
        EventKind::RecoveryAttested,
        EventKind::SyncConflict,
        EventKind::SessionClosed,
        EventKind::ReleaseProbed,
        EventKind::ReleaseAcknowledged,
        EventKind::ReleaseObserved,
        EventKind::BranchSuperseded,
        EventKind::BranchRetired,
        EventKind::GateRun,
        EventKind::ReviewCommentsRead,
        EventKind::ReviewReplyPosted,
        EventKind::StackBaseAssembled,
        EventKind::ChangeStandingsRead,
        EventKind::ChangeRetargeted,
        EventKind::ChangeReopened,
        EventKind::ChangeClosed,
        EventKind::BaseMerge,
        EventKind::MergeArmed,
        EventKind::PublicationResumed,
        EventKind::HostWait,
        EventKind::WorktreeProvisioned,
        EventKind::WorktreeProvisionFailed,
        EventKind::RemoteCalls,
    ];
    for kind in &kinds {
        // Exhaustive on purpose: this is what makes the list above complete.
        match kind {
            EventKind::SessionOpened
            | EventKind::Fetch
            | EventKind::LockWait
            | EventKind::LockAcquired
            | EventKind::CommitPreserved
            | EventKind::BranchPreserved
            | EventKind::BranchReplaced
            | EventKind::Push
            | EventKind::ChangeOpened
            | EventKind::ChangeDrafted
            | EventKind::DraftLifted
            | EventKind::DraftLiftedEarly
            | EventKind::DraftKeptForReview
            | EventKind::ChecksSettled
            | EventKind::ChangeDescribed
            | EventKind::ChangeCheck
            | EventKind::ChangeMerged
            | EventKind::MergeQueued
            | EventKind::MergeCompleted
            | EventKind::RecoveryAttested
            | EventKind::SyncConflict
            | EventKind::SessionClosed
            | EventKind::ReleaseProbed
            | EventKind::ReleaseAcknowledged
            | EventKind::ReleaseObserved
            | EventKind::BranchSuperseded
            | EventKind::BranchRetired
            | EventKind::GateRun
            | EventKind::ReviewCommentsRead
            | EventKind::ReviewReplyPosted
            | EventKind::StackBaseAssembled
            | EventKind::ChangeStandingsRead
            | EventKind::ChangeRetargeted
            | EventKind::ChangeReopened
            | EventKind::ChangeClosed
            | EventKind::BaseMerge
            | EventKind::BaseArrived
            | EventKind::MergeArmed
            | EventKind::PublicationResumed
            | EventKind::HostWait
            | EventKind::WorktreeProvisioned
            | EventKind::WorktreeProvisionFailed
            | EventKind::RemoteCalls => {}
        }
    }
    kinds
}

fn kind_name(kind: EventKind) -> String {
    serde_json::to_value(kind)
        .expect("an event kind serializes")
        .as_str()
        .expect("as a string")
        .to_owned()
}

#[test]
fn the_envelope_fixture_round_trips_for_every_source_and_kind() {
    for source in fixture_sources() {
        for kind in all_event_kinds() {
            let fixture = envelope_fixture(&source, &kind_name(kind));
            let envelope: Envelope = serde_json::from_value(fixture.clone())
                .unwrap_or_else(|e| panic!("{source}/{kind:?} must deserialize: {e}"));
            let round_tripped = serde_json::to_value(&envelope).expect("an envelope serializes");
            assert_eq!(
                round_tripped, fixture,
                "the envelope lost or added a field for {source}/{kind:?}"
            );
        }
    }
}

#[test]
fn the_envelope_fixture_carries_the_declared_types() {
    let fixture = envelope_fixture("vcs", "session-opened");
    let envelope: Envelope = serde_json::from_value(fixture).expect("the fixture deserializes");

    assert_eq!(envelope.v, 1);
    assert_eq!(envelope.seq, 42);
    assert_eq!(envelope.source, Source::from(SOURCE_WORD));
    assert_eq!(envelope.kind, Kind::from(EventKind::SessionOpened));
    assert_eq!(envelope.dimensions.phase, Some(Phase::Development));
    assert_eq!(envelope.ts, "2026-08-07T12:34:56.789Z");
    assert_eq!(envelope.stream, "onevcs-7f3a9c2e");
    assert_eq!(
        envelope.labels,
        Labels {
            run_id: Some("R".to_owned()),
            round: Some(2),
            node: Some("service".to_owned()),
            step: Some("implement".to_owned()),
            member: Some("worker".to_owned()),
            persona: Some("engineer".to_owned()),
            extra: serde_json::Map::new(),
        }
    );
    assert!(envelope.payload.is_empty());
    assert_eq!(
        envelope.artifacts,
        vec![ArtifactRef {
            id: "a-91".to_owned(),
            kind: "log".to_owned(),
            bytes: 21_400,
        }]
    );
}

#[test]
fn seq_is_a_u64_and_rejects_a_value_that_is_not_one() {
    let mut fixture = envelope_fixture("vcs", "fetch");
    fixture["seq"] = json!(u64::MAX);
    let envelope: Envelope = serde_json::from_value(fixture).expect("u64::MAX is a valid seq");
    assert_eq!(envelope.seq, u64::MAX);

    for bad in [json!(-1), json!("42"), json!(1.5)] {
        let mut fixture = envelope_fixture("vcs", "fetch");
        fixture["seq"] = bad.clone();
        let parsed = serde_json::from_value::<Envelope>(fixture);
        assert!(parsed.is_err(), "seq of {bad} must be rejected");
    }
}

#[test]
fn labels_keep_free_form_extras_beside_the_reserved_keys() {
    let mut fixture = envelope_fixture("pipeline", "change-check");
    fixture["labels"]["workstream"] = json!("publish");
    fixture["labels"]["attempt"] = json!(3);

    let envelope: Envelope =
        serde_json::from_value(fixture.clone()).expect("extras are allowed on labels");
    assert_eq!(envelope.labels.extra["workstream"], json!("publish"));
    assert_eq!(envelope.labels.extra["attempt"], json!(3));
    assert_eq!(envelope.labels.run_id.as_deref(), Some("R"));

    let round_tripped = serde_json::to_value(&envelope).expect("an envelope serializes");
    assert_eq!(
        round_tripped, fixture,
        "an enricher's extras were rewritten"
    );
}

#[test]
fn labels_that_the_producer_did_not_know_are_omitted_rather_than_null() {
    let envelope = Envelope {
        v: 1,
        ts: "2026-08-07T12:34:56.789Z".to_owned(),
        stream: "onevcs-7f3a9c2e".to_owned(),
        seq: 0,
        source: Source::from(SOURCE_WORD),
        kind: EventKind::SessionClosed.into(),
        dimensions: Dimensions::at(Phase::Development),
        labels: Labels::default(),
        payload: serde_json::Map::new(),
        artifacts: Vec::new(),
    };
    let value = serde_json::to_value(&envelope).expect("an envelope serializes");
    assert_eq!(value["labels"], json!({}));
}

#[test]
fn an_event_kind_the_contract_does_not_name_is_rejected() {
    // `kind` is open on the wire — the bus's envelope carries a sibling's kinds for a
    // relay that does not interpret them — so the closed vocabulary is `EventKind`'s,
    // and it is the one that refuses a kind this contract does not name.
    let mut fixture = envelope_fixture("vcs", "session-opened");
    fixture["kind"] = json!("teleported");
    let envelope: Envelope =
        serde_json::from_value(fixture).expect("the envelope carries any kind it is handed");
    assert!(serde_json::from_value::<EventKind>(json!(envelope.kind)).is_err());

    // A source *is* open, which is the one thing about the envelope that differs from
    // the closed enum the retired profile crate declared: an envelope naming a
    // producer this build never heard of is read rather than refused, because a
    // consumer merging several producers relays one it does not interpret. Which
    // producer wrote a line is then a comparison against `SOURCE_WORD` rather than a
    // parse, and `stream::attributed` is where a line that is not this session's is
    // refused.
    let mut fixture = envelope_fixture("vcs", "session-opened");
    fixture["source"] = json!("somewhere-else");
    let elsewhere: Envelope =
        serde_json::from_value(fixture).expect("the envelope carries any source word");
    assert_eq!(elsewhere.source, Source::from("somewhere-else"));
    assert_ne!(elsewhere.source, Source::from(SOURCE_WORD));

    // …and neither is the envelope itself: a top-level key the contract does not
    // declare is refused by name rather than dropped.
    let mut fixture = envelope_fixture("vcs", "session-opened");
    fixture["teleported"] = json!(true);
    let refused = serde_json::from_value::<Envelope>(fixture)
        .expect_err("an undeclared top-level key is refused")
        .to_string();
    assert!(refused.contains("teleported"), "{refused}");
}

/// The kind-to-phase table the amendment spells, as `(phase, kind, target)` rows.
///
/// `target` is the qualifier on the one kind whose phase its target decides —
/// `push:own-branch` and `push:any-other-branch` — and `None` for every other row.
fn documented_phases() -> Vec<(String, String, Option<String>)> {
    amendment_block_declaring("text", "push:own-branch")
        .lines()
        .fold(
            Vec::new(),
            |mut rows: Vec<(String, String, Option<String>)>, line| {
                let mut words = line.split_whitespace();
                // A row's phase opens it and its kinds may wrap onto the next line, which
                // is the shape the document is written in.
                let phase = match line.starts_with(char::is_whitespace) {
                    true => rows.last().expect("a wrapped row follows one").0.clone(),
                    false => words.next().expect("a row names its phase").to_owned(),
                };
                for word in words {
                    let (kind, target) = match word.split_once(':') {
                        Some((kind, target)) => (kind.to_owned(), Some(target.to_owned())),
                        None => (word.to_owned(), None),
                    };
                    rows.push((phase.clone(), kind, target));
                }
                rows
            },
        )
}

#[test]
fn every_event_kind_belongs_to_exactly_one_phase_and_the_contract_names_which() {
    let documented = documented_phases();
    let phases: BTreeSet<&str> = documented
        .iter()
        .map(|(phase, _, _)| phase.as_str())
        .collect();
    assert_eq!(
        phases,
        Phase::every().iter().map(|phase| phase.as_str()).collect(),
        "the amendment's table and Phase name different phases"
    );
    assert_eq!(
        phases,
        fixture_phases().iter().map(String::as_str).collect(),
        "the envelope fixture's alternatives and the table name different phases"
    );

    // Every kind, exactly once — and `push` twice, once per target, because its
    // phase is a fact about the branch it updated rather than about the kind.
    for kind in all_event_kinds() {
        let spelled = kind_name(kind);
        let rows: Vec<&(String, String, Option<String>)> = documented
            .iter()
            .filter(|(_, named, _)| *named == spelled)
            .collect();
        match Phase::of(kind) {
            Some(phase) => {
                assert_eq!(
                    rows.iter()
                        .map(|(phase, _, target)| (phase.as_str(), target.as_deref()))
                        .collect::<Vec<(&str, Option<&str>)>>(),
                    vec![(phase.as_str(), None)],
                    "the amendment and Phase::of disagree about {spelled}"
                );
            }
            // The two kinds the table names twice, and the two `Phase::of` answers
            // `None` for: both halves of that have to hold, or a producer would be
            // told to stamp a phase the document does not offer for it. A push's
            // phase is its target's, and a gate run's is its gate's.
            None => assert_eq!(
                rows.iter()
                    .map(|(phase, _, target)| (phase.as_str(), target.as_deref()))
                    .collect::<Vec<(&str, Option<&str>)>>(),
                match kind {
                    EventKind::Push => vec![
                        (Phase::Development.as_str(), Some("own-branch")),
                        (Phase::Integrate.as_str(), Some("any-other-branch")),
                    ],
                    EventKind::GateRun => vec![
                        (Phase::Integrate.as_str(), Some("pre-push")),
                        (Phase::Review.as_str(), Some("required-checks")),
                    ],
                    other => panic!("{other:?} has no phase of its own and no row says why"),
                },
                "the amendment does not name every phase of {spelled}"
            ),
        }
    }
    // …and nothing in the table names a kind this build does not have.
    let named: BTreeSet<&str> = documented
        .iter()
        .map(|(_, kind, _)| kind.as_str())
        .collect();
    let implemented: BTreeSet<String> = all_event_kinds().into_iter().map(kind_name).collect();
    assert_eq!(
        named,
        implemented.iter().map(String::as_str).collect(),
        "the amendment's table names a kind EventKind does not have"
    );
}

#[test]
fn the_phase_the_amendment_adds_is_the_approved_envelope_and_one_more_key() {
    // The approved fixture is committed verbatim and the amendment spells its own
    // copy, so nothing but this holds the second to being the first plus exactly the
    // key the amendment says it adds. Every other assertion in this file reads the
    // amendment's copy; without this, a key added there would be a change to the
    // envelope that the approved text never saw.
    let approved: Value =
        serde_json::from_str(&block("json")).expect("the approved fixture is JSON");
    let amended: Value = serde_json::from_str(&amendment_block_declaring("json", "\"phase\""))
        .expect("the amendment's fixture is JSON");
    let approved = approved.as_object().expect("an envelope is an object");
    let amended = amended.as_object().expect("an envelope is an object");

    let added: Vec<&String> = amended
        .keys()
        .filter(|key| !approved.contains_key(*key))
        .collect();
    assert_eq!(added, vec!["phase"], "the amendment adds more than `phase`");
    for (key, value) in approved {
        assert_eq!(
            amended.get(key),
            Some(value),
            "the amendment's fixture changed the approved {key:?}"
        );
    }

    // And the field is additive *inside* `v: 1`: an envelope written before there
    // was one still reads, with no phase of its own — and written back, it gains
    // none. The phase its kind decides is what this crate's stream readers read it
    // at, which `tests/e2e/filter.rs` holds against a stream written before the
    // adoption of the shared envelope.
    let mut without = envelope_fixture("vcs", "change-opened");
    without
        .as_object_mut()
        .expect("an envelope is an object")
        .remove("phase");
    let read: Envelope =
        serde_json::from_value(without.clone()).expect("an envelope with no phase still reads");
    assert_eq!(read.dimensions.phase, None);
    assert_eq!(read.v, 1);
    assert_eq!(
        serde_json::to_value(&read).expect("it writes back"),
        without
    );
    assert_eq!(Phase::of(EventKind::ChangeOpened), Some(Phase::Review));
}

/// The landing the closures amendment spells, as `{kind, payload}`.
fn documented_closing_landing() -> Value {
    serde_json::from_str(&amendment_block_declaring("json", "\"closes\": ["))
        .expect("the closures amendment's landing is JSON")
}

#[test]
fn the_closures_amendment_spells_one_field_on_the_landing_events_this_build_names() {
    // What a consumer relaying landings builds against: one field, on the two kinds that
    // record a landing, each issue `owner/name#N` once. The e2e journey holds the payload
    // the binary writes to this same block.
    let landing = documented_closing_landing();
    let kind: EventKind = serde_json::from_value(landing["kind"].clone())
        .expect("the documented landing is of a kind this build names");
    assert_eq!(kind, EventKind::MergeCompleted);
    let closes = landing["payload"]["closes"]
        .as_array()
        .expect("`closes` is an array");
    assert!(!closes.is_empty(), "the example closes something");
    let mut seen = BTreeSet::new();
    for issue in closes {
        let spelled = issue.as_str().expect("each issue is a string");
        let (repository, number) = spelled.split_once('#').expect("owner/name#N");
        let (owner, name) = repository.split_once('/').expect("owner/name#N");
        assert!(
            !owner.is_empty() && !name.is_empty() && number.parse::<u64>().is_ok(),
            "{spelled} is owner/name#N"
        );
        assert!(
            seen.insert(spelled.to_lowercase()),
            "{spelled} appears once, ignoring case"
        );
    }

    let (amendments, _) = regions();
    let section = amendments
        .split("\n### ")
        .find(|section| section.starts_with("Every landing reports the GitHub issues it closes"))
        .expect("the closures amendment");
    for named in [
        "`merge-completed`",
        "`change-merged`",
        "`[]`",
        "`closingIssuesReferences`",
    ] {
        assert!(section.contains(named), "the amendment names {named}");
    }
    assert!(
        section.contains("Event kinds added: none."),
        "the amendment adds no event kind"
    );
}

#[test]
fn the_closures_amendment_declares_the_reader_and_the_reader_reads_its_example() {
    // The one function the amendment adds is how a consumer reads `closes`, so it reads
    // the documented landing as the amendment spells it, and that landing less the field
    // — what an older release wrote — as closing nothing.
    let declared = amendment_block_declaring("rust", "pub fn landing_closes(");
    assert!(
        declared.contains("pub fn landing_closes(envelope: &Envelope) -> Result<Vec<String>>;"),
        "the closures amendment no longer declares the reader: {declared}"
    );
    let landing = documented_closing_landing();
    let mut fixture = envelope_fixture("vcs", "merge-completed");
    fixture["payload"] = landing["payload"].clone();
    let envelope: Envelope =
        serde_json::from_value(fixture.clone()).expect("the documented landing is an envelope");
    let documented: Vec<String> =
        serde_json::from_value(landing["payload"]["closes"].clone()).expect("a list of strings");
    assert_eq!(
        onevcs::landing_closes(&envelope).expect("the documented landing reads"),
        documented
    );

    fixture["payload"]
        .as_object_mut()
        .expect("a payload object")
        .remove("closes");
    let older: Envelope = serde_json::from_value(fixture).expect("an older landing reads");
    assert_eq!(
        onevcs::landing_closes(&older).expect("a missing `closes` is not refused"),
        Vec::<String>::new()
    );

    // Present, a `closes` is the whole set or it is refused: never part of one.
    for (closes, refusal) in [
        (
            json!(["acme-corp/hosted#12", 7]),
            "an item that is not a string",
        ),
        (json!(["acme-corp/hosted#07"]), "`acme-corp/hosted#07`"),
        (json!(["acme-corp/hosted#0"]), "`acme-corp/hosted#0`"),
        (json!(["hosted#12"]), "`hosted#12`"),
    ] {
        let mut fixture = envelope_fixture("vcs", "change-merged");
        fixture["payload"] = json!({ "closes": closes });
        let envelope: Envelope = serde_json::from_value(fixture).expect("an envelope");
        let refused = onevcs::landing_closes(&envelope).expect_err("not a list of issues");
        assert!(refused.to_string().contains(refusal), "{refused}");
    }
}

#[test]
fn the_batched_landing_read_is_declared_as_the_crate_exports_it() {
    // A consumer re-reading many landings per render is written against the amendment,
    // so the function it declares is the one this crate exports, with that signature —
    // and the single read beside it keeps the one the release amendment fixes.
    let declared = amendment_block_declaring("rust", "pub fn landing_statuses(");
    assert!(
        declared.contains(
            "pub fn landing_statuses(references: &[&str], repo: &str) \
             -> Result<Vec<Result<Landed>>>;"
        ),
        "the batched landing amendment no longer declares the read: {declared}"
    );
    type Answers = onevcs::Result<Vec<onevcs::Result<onevcs::Landed>>>;
    let _: fn(&[&str], &str) -> Answers = onevcs::landing_statuses;
    let _: fn(&str, Option<&str>) -> onevcs::Result<onevcs::Landed> = onevcs::landing_status;

    let (amendments, _) = regions();
    let section = amendments
        .split("\n### ")
        .find(|section| section.starts_with("Several landings of one repository are read together"))
        .expect("the batched landing amendment");
    let section = section.split_whitespace().collect::<Vec<_>>().join(" ");
    for said in [
        "**The registry is loaded once, and the repository resolved at most once per spelling, however many references there are**",
        "`landing_status` keeps its signature and its answers",
        "as that reference's answer, not the call's",
        "Where `ONEVCS_RESOLUTION_DIAGNOSTICS` names a file, each repository resolution a process makes appends one JSON line, `{\"resolution\": FORM}`",
        "Event kinds added: none.",
    ] {
        assert!(
            section.contains(said),
            "the amendment no longer says: {said}"
        );
    }
}

/// Every enum and function `source` declares, by name, in the tokens a consumer is
/// written against: signatures, wire attributes, variants, and their fields' types.
///
/// A field's own attributes are left out, because the web-link amendment states them in
/// prose; the documents beside each declaration are what holds those to the types.
fn enums_and_functions(source: &str) -> BTreeMap<String, String> {
    use quote::ToTokens;
    let fields = |fields: &syn::Fields| -> Vec<String> {
        fields
            .iter()
            .map(|field| {
                let name = field.ident.as_ref().map(ToString::to_string);
                format!("{name:?}: {}", field.ty.to_token_stream())
            })
            .collect()
    };
    syn::parse_file(source)
        .expect("the declarations are Rust")
        .items
        .into_iter()
        .filter_map(|item| match item {
            syn::Item::Enum(item) => {
                let attributes: Vec<String> = item
                    .attrs
                    .iter()
                    .filter(|held| {
                        held.path().is_ident("serde") || held.path().is_ident("non_exhaustive")
                    })
                    .map(|held| held.to_token_stream().to_string())
                    .collect();
                let variants: Vec<String> = item
                    .variants
                    .iter()
                    .map(|variant| format!("{} {:?}", variant.ident, fields(&variant.fields)))
                    .collect();
                Some((
                    item.ident.to_string(),
                    format!(
                        "{} {attributes:?} {variants:#?}",
                        item.vis.to_token_stream()
                    ),
                ))
            }
            syn::Item::Fn(item) => Some((
                item.sig.ident.to_string(),
                format!(
                    "{} {}",
                    item.vis.to_token_stream(),
                    item.sig.to_token_stream()
                ),
            )),
            _ => None,
        })
        .collect()
}

#[test]
fn the_link_amendments_declare_each_enum_and_function_exactly_as_the_crate_does() {
    let implemented = enums_and_functions(&repo_file("crates/onevcs/src/link.rs"));
    for (function, names) in [
        ("file_link", ["FileLink", "UnlinkedReason", "file_link"]),
        ("web_link", ["LinkAnswer", "LinkRequest", "web_link"]),
    ] {
        let block = amendment_block_declaring("rust", &format!("pub fn {function}("));
        // The contract declares a function without a body, which is no Rust item.
        let documented = enums_and_functions(&format!("{block}\n").replace(";\n", " {}\n"));
        assert_eq!(
            documented.keys().map(String::as_str).collect::<Vec<_>>(),
            names,
            "what the amendment declaring `{function}` declares"
        );
        for (name, declaration) in documented {
            assert_eq!(
                implemented.get(&name),
                Some(&declaration),
                "docs/contract.md and src/link.rs declare `{name}` differently"
            );
        }
    }
}

#[test]
fn the_file_link_amendment_declares_the_function_and_spells_the_wire_the_types_write() {
    // The engine journals the serialized answer, so the amendment's JSON lines are the
    // wire: each must read back as a `FileLink` and serialize to exactly those bytes.
    let declared = amendment_block_declaring("rust", "pub fn file_link(");
    assert!(
        declared.contains("pub fn file_link(worktree: &Path, file: &Path) -> FileLink;"),
        "the file-link amendment no longer declares the function: {declared}"
    );
    let _: fn(&std::path::Path, &std::path::Path) -> onevcs::FileLink = onevcs::file_link;
    let spelled = amendment_block_declaring("json", "\"state\": \"linked\"");
    let mut reasons = Vec::new();
    for line in spelled.lines().filter(|line| !line.trim().is_empty()) {
        let written: Value = serde_json::from_str(line).expect("each line is JSON");
        let read: onevcs::FileLink =
            serde_json::from_value(written.clone()).expect("each line is a FileLink");
        assert_eq!(serde_json::to_value(&read).expect("serializable"), written);
        if let onevcs::FileLink::Unlinked { reason, .. } = read {
            reasons.push(reason);
        }
    }
    assert_eq!(
        reasons,
        [
            onevcs::UnlinkedReason::NotOnHost,
            onevcs::UnlinkedReason::OutsideRepository,
            onevcs::UnlinkedReason::NoWebHost,
            onevcs::UnlinkedReason::Unreadable,
        ],
        "the amendment spells every reason word `file_link` answers"
    );
}

/// Everything `onevcs link` prints for `document`, envelope included.
fn link_command(document: &Value) -> Value {
    let home = tempfile::tempdir().expect("a scratch state root");
    let output = assert_cmd::Command::cargo_bin("onevcs")
        .expect("the binary is built")
        .env("ONEVCS_HOME", home.path())
        .arg("link")
        .write_stdin(document.to_string())
        .output()
        .expect("the binary runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("one JSON document")
}

#[test]
fn the_web_link_amendment_s_documents_are_what_the_command_reads_and_prints() {
    let document = |marker: &str| -> Value {
        serde_json::from_str(&amendment_block_declaring("json", marker)).expect("a JSON document")
    };
    let asked = document("\"requests\": [\n  {\"kind\": \"file\"");
    let requests: Vec<onevcs::LinkRequest> =
        serde_json::from_value(asked["requests"].clone()).expect("each is a LinkRequest");
    assert_eq!(
        serde_json::to_value(&requests).expect("serializable"),
        asked["requests"],
        "every key is one a request has"
    );
    assert_eq!(
        link_command(&asked),
        document("\"answers\": [\n  {\"url\""),
        "the documented response, its version included, is what the command prints"
    );
}

/// The one document in `text` that opens with `opening` and closes with `closing`.
fn document_within(text: &str, opening: &str, closing: &str) -> Value {
    let found: Vec<&str> = text
        .match_indices(opening)
        .map(|(at, _)| &text[at..])
        .collect();
    let [from] = found[..] else {
        panic!(
            "one document opens with {opening:?}, and {} do",
            found.len()
        );
    };
    let end = from.find(closing).expect("the document closes") + closing.len();
    serde_json::from_str(&from[..end]).expect("the document is JSON")
}

#[test]
fn the_help_and_the_readme_spell_link_documents_this_build_reads_and_prints() {
    let mut cli = Cli::command();
    let help = cli
        .find_subcommand_mut("link")
        .expect("the parser takes `link`")
        .render_long_help()
        .to_string();
    let answered = |text: &str| -> Vec<Value> {
        let document = document_within(text, "{\"schema_version\": 1, \"requests\": [\n", "\n]}");
        let requests: Vec<onevcs::LinkRequest> =
            serde_json::from_value(document["requests"].clone()).expect("LinkRequests");
        assert_eq!(
            serde_json::to_value(&requests).expect("serializable"),
            document["requests"],
            "every key is one a request has"
        );
        let printed = link_command(&document);
        let envelope = format!(
            "{{\"schema_version\": {}, \"answers\": [...]}}",
            printed["schema_version"]
        );
        assert!(text.contains(&envelope), "{envelope} is not in: {text}");
        printed["answers"].as_array().expect("a list").clone()
    };
    assert!(answered(&repo_file("README.md"))
        .iter()
        .all(|answer| answer["url"].is_string()));
    let from_help = answered(&help);
    assert!(from_help.iter().all(|answer| answer["url"].is_string()));
    assert_eq!(from_help.len(), 4, "one example of each kind");
    for reason in [
        onevcs::UnlinkedReason::NoWebHost,
        onevcs::UnlinkedReason::Invalid,
    ] {
        let spelled = serde_json::to_string(&reason).expect("serializable");
        assert!(
            help.contains(&format!("{{\"reason\": {spelled}}}")),
            "{help}"
        );
    }
}

#[test]
fn the_worktree_provision_table_is_the_payload_type() {
    let contract = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/contract.md"),
    )
    .expect("the contract");
    let section = contract
        .split("## Amendment: a repository's `post-checkout`")
        .nth(1)
        .expect("the amendment")
        .split("\n## ")
        .next()
        .expect("its body");
    let documented: BTreeSet<String> = section
        .lines()
        .filter_map(|line| line.strip_prefix("| `"))
        .filter_map(|line| line.split('`').next())
        .map(str::to_owned)
        .collect();
    let payload = onevcs::WorktreeProvision {
        hook: String::new(),
        trigger: onevcs::ProvisionTrigger::WorktreeAdd,
        worktree: String::new(),
        exit_status: None,
        signal: None,
        timed_out: false,
        duration_ms: 0,
        output: String::new(),
        output_truncated: false,
        rerun: String::new(),
    };
    let wire = serde_json::to_value(payload).expect("a payload serializes");
    let keys: BTreeSet<String> = wire
        .as_object()
        .expect("an object")
        .keys()
        .cloned()
        .collect();
    assert_eq!(
        documented, keys,
        "docs/contract.md and WorktreeProvision disagree"
    );
    for (trigger, word) in [
        (onevcs::ProvisionTrigger::WorktreeAdd, "worktree-add"),
        (onevcs::ProvisionTrigger::SlotCheckout, "slot-checkout"),
    ] {
        assert_eq!(serde_json::to_value(trigger).unwrap(), word);
        assert!(
            section.contains(&format!("`\"{word}\"`")),
            "{word} undocumented"
        );
    }
    assert!(
        section.contains(&format!("{} bytes", onevcs::PROVISION_OUTPUT_BYTES)),
        "docs/contract.md no longer states the output limit"
    );
}

#[test]
fn the_contract_and_the_code_name_the_same_event_kinds() {
    let approved: BTreeSet<String> = backticked_on_line("Event kinds:").into_iter().collect();
    // An amendment may retire a kind, and one has: nothing emits `gate-started` or
    // `gate-verdict` since verification became the merge path's alone. The approved
    // line is verbatim and stays, so what a consumer is owed is that list minus the
    // retirements — and a retirement the approved text never named fails here as
    // loudly as a kind the code invented.
    let retired: BTreeSet<String> = backticked_on_line("Event kinds retired:")
        .into_iter()
        .collect();
    assert!(
        !retired.is_empty() && retired.is_subset(&approved),
        "an amendment retires a kind the approved text never named: {retired:?}"
    );
    // …and an amendment may add one, as the release amendment does. Added kinds are
    // held to being new: a kind the approved text already names, listed as an
    // addition, is an amendment that has lost track of what it changed.
    let added: BTreeSet<String> = backticked_on_line("Event kinds added:")
        .into_iter()
        .collect();
    assert!(
        !added.is_empty() && added.is_disjoint(&approved),
        "an amendment adds a kind the approved text already names: {added:?}"
    );
    let documented: BTreeSet<String> = approved
        .difference(&retired)
        .cloned()
        .chain(added)
        .collect();
    let implemented: BTreeSet<String> = all_event_kinds().into_iter().map(kind_name).collect();
    assert_eq!(
        documented, implemented,
        "docs/contract.md and EventKind disagree about the event kinds"
    );
}

/// One documented fixture as a document, with the key version 3 removed taken out.
///
/// Versions 1 and 2 still spell a `gate:`, and this type has no such field — so the
/// two fixtures below are read the way the loader reads a file that declares one of
/// those versions: the spent key comes out before the shape is enforced. Removing it
/// here is not a second implementation of that loader, because nothing about a *file
/// on disk* is decided in this test; what a rules file carrying a gate actually does
/// on this build is a journey, since it is a warning on stderr and a policy an
/// operator reads back.
fn without_gate(fixture: &str) -> serde_json::Value {
    let mut document: serde_json::Value = yaml(fixture).expect("a documented fixture is YAML");
    let drop = |value: Option<&mut serde_json::Value>| {
        if let Some(serde_json::Value::Object(fields)) = value {
            fields.remove("gate");
        }
    };
    drop(document.get_mut("default"));
    if let Some(serde_json::Value::Array(rules)) = document.get_mut("rules") {
        for rule in rules {
            drop(Some(rule));
        }
    }
    document
}

/// The same fixture as the shape this build reads.
fn documented_rules(fixture: &str) -> RulesFile {
    serde_json::from_value(without_gate(fixture)).expect("a documented fixture deserializes")
}

#[test]
fn the_rules_fixture_round_trips() {
    let fixture = block("yaml");
    let rules = documented_rules(&fixture);

    assert_eq!(rules.version, 1);
    // The version this file predates the trailer prefix, so it names none — and
    // must serialize back without one, or every rules file on disk grows a key it
    // never wrote the moment it is read.
    assert_eq!(rules.trailer_prefix, None);
    assert_eq!(
        rules.rules,
        vec![
            Rule {
                r#match: RuleMatch {
                    host: Some("github.com".to_owned()),
                    owner: Some("acme-corp".to_owned()),
                    name: Some("*".to_owned()),
                    path: None,
                },
                publication: Some(MergePolicy::ChangeOpen),
                approvals: Some(Approvals::Required),
                drafts: None,
                visibility: None,
                base_merge: None,
                checks: None,
            },
            Rule {
                r#match: RuleMatch {
                    path: Some("~/projects/*".to_owned()),
                    ..RuleMatch::default()
                },
                publication: Some(MergePolicy::LocalDirect),
                // Unset in the fixture, so it falls back to the default policy.
                approvals: None,
                drafts: None,
                visibility: None,
                base_merge: None,
                checks: None,
            },
        ]
    );
    assert_eq!(
        rules.default,
        Policy {
            publication: MergePolicy::ChangeOpen,
            approvals: Approvals::Required,
            drafts: None,
            base_merge: None,
            checks: None,
        }
    );

    let round_tripped = serde_json::to_value(&rules).expect("a rules file serializes back to YAML");
    assert_eq!(
        round_tripped,
        without_gate(&fixture),
        "the rules file lost or added a field"
    );
}

/// The rules-file key the documented provenance-prefix amendment names, and the
/// default it documents, read out of the amendment rather than repeated here.
fn documented_trailer_prefix() -> (String, String) {
    let spans = backticked_on_line("The prefix is the rules file's");
    let mut spans = spans.into_iter();
    let key = spans.next().expect("the amendment names the key");
    let default = spans.next().expect("the amendment names the default");
    (key, default)
}

#[test]
fn the_version_2_fixture_round_trips_with_the_prefix_the_amendment_documents() {
    let (key, default) = documented_trailer_prefix();
    let fixture = amendment_yaml_spelling("version: 2");
    let rules = documented_rules(&fixture);

    assert_eq!(rules.version, 2);
    assert_eq!(rules.trailer_prefix.as_deref(), Some(default.as_str()));
    assert!(
        fixture.contains(&format!("{key}: {default}")),
        "the documented key and default must be the ones the fixture spells:\n{fixture}"
    );
    // Version 2 is the prefix and nothing else, so everything the approved fixture
    // declares must survive the bump unchanged.
    let version_1 = documented_rules(&block("yaml"));
    assert_eq!(rules.rules, version_1.rules);
    assert_eq!(rules.default, version_1.default);

    let round_tripped = serde_json::to_value(&rules).expect("a rules file serializes back to YAML");
    assert_eq!(
        round_tripped,
        without_gate(&fixture),
        "the version 2 rules file lost or added a field"
    );
}

#[test]
fn a_version_2_file_that_configures_no_prefix_omits_the_key_entirely() {
    // What an existing file becomes when it declares the new version and configures
    // nothing: the same document with one number changed. A key serialized as null
    // would make every reader of an old file meet a value it was never given.
    let (key, _default) = documented_trailer_prefix();
    let unset = block("yaml").replacen("version: 1", "version: 2", 1);
    let rules = documented_rules(&unset);
    assert_eq!(rules.version, 2);
    assert_eq!(rules.trailer_prefix, None);

    let round_tripped = serde_json::to_value(&rules).expect("a rules file serializes back to YAML");
    assert_eq!(round_tripped, without_gate(&unset));
    assert!(
        !serde_saphyr::to_string(&rules)
            .expect("a rules file serializes")
            .contains(key.as_str()),
        "an unset prefix must be omitted, not written out"
    );
}

#[test]
fn the_version_3_fixture_round_trips_and_is_the_approved_one_without_its_gate() {
    let fixture = amendment_yaml_spelling("version: 3");
    let rules: RulesFile = yaml(&fixture).expect("the version 3 fixture must deserialize");

    assert_eq!(rules.version, 3);
    // The amendment says version 3 is the gate going away and nothing else, so
    // everything the approved fixture declares beside it survives the bump unchanged
    // — including the trailer prefix version 2 added, which this fixture carries.
    let approved = documented_rules(&block("yaml"));
    assert_eq!(rules.rules, approved.rules);
    assert_eq!(rules.default, approved.default);

    let round_tripped = serde_json::to_value(&rules).expect("a rules file serializes back to YAML");
    assert_eq!(
        round_tripped,
        yaml::<serde_json::Value>(&fixture).expect("the fixture is YAML"),
        "the version 3 rules file lost or added a field"
    );
}

#[test]
fn a_rules_file_that_still_names_a_gate_is_no_shape_this_type_holds() {
    // The shape has no such field, and — since it tolerates a key a *later* build
    // named — reading one drops it rather than refusing it. Which is why the spent
    // key is version 3's to refuse and not this type's: `serde` gets no say in which
    // version it is reading, and only the loader knows whether the file that arrived
    // is one that still declared a gate. Both halves are proved where each lives:
    // that a version 3 file naming one is refused **by name** is
    // `a_rules_file_that_still_names_a_gate_is_read_at_the_versions_that_had_one_and_refused_at_three`
    // in tests/e2e/registry.rs, over the real binary.
    let read: RulesFile = yaml(&block("yaml")).expect(
        "the approved fixture names a gate, and a key this type has no opinion on is not \
                 a reason to refuse a whole document",
    );
    let round_tripped = serde_json::to_value(&read).expect("a rules file serializes back to YAML");
    assert_eq!(
        round_tripped,
        without_gate(&block("yaml")),
        "the gate is dropped rather than carried into the shape this build acts on"
    );
}

#[test]
fn a_malformed_rules_file_is_rejected_at_the_boundary() {
    let cases = [
        // A publication policy the contract does not name.
        "version: 3\nrules: []\ndefault: {publication: yolo, approvals: required}\n",
        // An approvals value the contract does not name.
        "version: 3\nrules: []\ndefault: {publication: change-open, approvals: whenever}\n",
        // No default policy at all.
        "version: 3\nrules: []\n",
    ];
    // A key nobody declared is deliberately **not** in that list any more. The shape
    // tolerates one, so that a file a later build wrote still decides a policy here
    // rather than stopping every verb on the host; what that trades away is a typo
    // being caught, and the trade is the amendment's. The keys this build still
    // refuses it refuses by name at the version that removed them, which is the
    // loader's question — see
    // `a_rules_file_that_still_names_a_gate_is_read_at_the_versions_that_had_one_and_refused_at_three`.
    for tolerated in [
        "version: 3\nrules: []\npublication: change-open\ndefault: {publication: change-open, approvals: required}\n",
        "version: 3\nrules: [{match: {hostname: github.com}}]\ndefault: {publication: change-open, approvals: required}\n",
    ] {
        yaml::<RulesFile>(tolerated)
            .expect("a key this build has no opinion on is read past, not refused");
    }
    for case in cases {
        assert!(
            yaml::<RulesFile>(case).is_err(),
            "this must be rejected:\n{case}"
        );
    }
}

#[test]
fn the_policy_flag_and_the_rules_file_spell_the_policies_the_same_way() {
    use clap::ValueEnum;

    for policy in MergePolicy::value_variants() {
        let on_the_command_line = policy
            .to_possible_value()
            .expect("every policy is selectable")
            .get_name()
            .to_owned();
        let in_the_rules_file = serde_json::to_value(policy)
            .expect("a policy serializes")
            .as_str()
            .expect("as a string")
            .to_owned();
        assert_eq!(
            on_the_command_line, in_the_rules_file,
            "`--policy {on_the_command_line}` and the rules file disagree"
        );
    }
}

/// The release-targets fixture the amendment spells, as a document.
fn documented_releases() -> String {
    amendment_yaml_spelling("adoption: fast")
}

#[test]
fn the_release_targets_fixture_round_trips_and_keeps_the_style_that_shapes_it() {
    // Extracted from the amendment rather than copied here, like every other
    // fixture: the document an operator is shown and the type that reads it cannot
    // drift, because editing one without the other fails this.
    let fixture = documented_releases();
    let file: ReleasesFile = yaml(&fixture).expect("the documented fixture must deserialize");
    assert_eq!(file.version, 1);
    assert_eq!(file.default.adoption, Adoption::Fast);
    let rule = &file.repositories[0];
    assert_eq!(rule.adoption, Some(Adoption::Published));
    assert_eq!(
        rule.r#match,
        RuleMatch {
            host: Some("github.com".to_owned()),
            owner: Some("nickderobertis".to_owned()),
            name: Some("onevcs".to_owned()),
            path: None,
        }
    );
    assert_eq!(
        rule.default_target.as_deref(),
        Some("crate"),
        "the fixture names what a consumer naming no target gets"
    );

    // The style decides the shape: the automated targets carry a probe and no
    // action, and the human-step one carries an action and — the whole point — no
    // probe at all.
    let styles: Vec<(String, ReleaseStyle, bool)> = rule
        .targets
        .iter()
        .map(|target| {
            (
                target.name.to_string(),
                target.style(),
                target.probe().is_some(),
            )
        })
        .collect();
    assert_eq!(
        styles,
        vec![
            ("crate".to_owned(), ReleaseStyle::Automated, true),
            ("wheel".to_owned(), ReleaseStyle::Automated, true),
            ("container".to_owned(), ReleaseStyle::HumanStep, false),
        ]
    );
    assert_eq!(
        rule.targets[0].probe(),
        Some(&Probe::Shell {
            shell: "npm view onevcs-cli version".to_owned(),
            timeout_seconds: 60,
        })
    );
    assert_eq!(
        rule.targets[1].probe(),
        Some(&Probe::Script {
            script: PathBuf::from("scripts/probe-released-wheel.sh"),
            args: Vec::new(),
            timeout_seconds: 60,
        })
    );
    assert_eq!(
        rule.targets[2].action(),
        Some("Push the image to the internal registry and record the tag.")
    );

    // And it round-trips: what this build writes is the document it read.
    let written = serde_saphyr::to_string(&file).expect("a releases file serializes");
    let reread: ReleasesFile = yaml(&written).expect("what it writes it reads");
    assert_eq!(reread, file);
}

#[test]
fn a_probe_bound_the_document_leaves_out_is_the_documented_default() {
    // The 60 seconds is the amendment's, read out of it rather than repeated here:
    // it is the bound every probe on a host that configures none runs under, and a
    // suite that took it from the code under test would agree with it however wrong
    // both were.
    let documented: u64 = contract()
        .lines()
        .find(|line| line.contains("bounded timeout defaulting to"))
        .expect("the amendment states the default probe bound")
        .split_whitespace()
        .skip_while(|word| !word.starts_with("defaulting"))
        .nth(2)
        .expect("the sentence names the number")
        .parse()
        .expect("the documented default is a number");
    let file: ReleasesFile = yaml(
        "version: 1\ndefault: {adoption: fast}\nrepositories:\n  - match: {name: onevcs}\n    \
         targets:\n      - {name: crate, style: automated, probe: {shell: 'echo 1'}}\n",
    )
    .expect("a probe may leave its bound out");
    assert_eq!(
        file.repositories[0].targets[0].probe(),
        Some(&Probe::Shell {
            shell: "echo 1".to_owned(),
            timeout_seconds: documented,
        }),
        "a probe that names no bound runs under the documented one"
    );
}

#[test]
fn a_target_whose_style_and_body_disagree_does_not_deserialize_and_the_refusal_names_it() {
    // The core of the amendment: `style` is the tag over two shapes, not a label
    // beside them. Each of these is a document somebody could write, and each is a
    // state this crate must not be able to hold.
    let cases = [
        // A human-step target with a probe: there is nothing to ask, because the
        // release happens when a person does something.
        (
            "- {name: container, style: human-step, action: push it, probe: {shell: 'echo 1'}}",
            "human-step",
        ),
        // An automated target with an action: a machine releases it and its probe
        // says what is out.
        (
            "- {name: crate, style: automated, probe: {shell: 'echo 1'}, action: push it}",
            "automated",
        ),
        // Both probe forms, and neither.
        (
            "- {name: crate, style: automated, probe: {shell: 'echo 1', script: p.sh}}",
            "both",
        ),
        ("- {name: crate, style: automated, probe: {}}", "neither"),
        // A body its style requires and does not have.
        ("- {name: crate, style: automated}", "no probe"),
        ("- {name: container, style: human-step}", "no action"),
        // A script probe that leaves the repository being released.
        (
            "- {name: wheel, style: automated, probe: {script: ../elsewhere.sh}}",
            "escaping",
        ),
        // A bound that has already fired is not a bound.
        (
            "- {name: crate, style: automated, probe: {shell: 'echo 1', timeout_seconds: 0}}",
            "zero bound",
        ),
    ];
    for (target, what) in cases {
        let document = [
            "version: 1",
            "default: {adoption: fast}",
            "repositories:",
            "  - match: {name: onevcs}",
            "    targets:",
            &format!("      {target}"),
            "",
        ]
        .join("\n");
        let failure = yaml::<ReleasesFile>(&document)
            .err()
            .unwrap_or_else(|| panic!("{what} must not deserialize: {document}"))
            .to_string();
        let named = target
            .split("name: ")
            .nth(1)
            .and_then(|rest| rest.split(&[',', '}'][..]).next())
            .expect("each case names its target");
        assert!(
            failure.contains(named),
            "the refusal for {what} must name the target {named:?}: {failure}"
        );
    }
}

#[test]
fn a_target_name_that_could_not_be_a_key_a_file_or_an_operand_is_refused_where_it_is_read() {
    for spelling in ["", "-crate", "cr ate", "../escape", &"x".repeat(65)] {
        assert!(
            TargetName::try_from(spelling.to_owned()).is_err(),
            "{spelling:?} must not be a target name"
        );
    }
    assert_eq!(
        TargetName::try_from("crate-2.0_x".to_owned())
            .expect("a plain name is one")
            .to_string(),
        "crate-2.0_x"
    );
}

#[test]
fn the_amendment_declares_the_release_surface_it_added() {
    // Reconciled the way every other amendment is: each type is built from outside
    // the crate with every field named — which is the half a compiler checks — and
    // the amendment is held to declaring it, which is what keeps the text from
    // drifting from what was built.
    let targets = RepositoryReleases {
        identity: "github.com/nickderobertis/onevcs".to_owned(),
        adoption: Adoption::Published,
        default_target: Some(TargetName::try_from("crate".to_owned()).expect("a name")),
        targets: vec![ReleaseTarget {
            name: TargetName::try_from("crate".to_owned()).expect("a name"),
            release: ReleaseMethod::Automated {
                probe: Probe::Shell {
                    shell: "npm view onevcs-cli version".to_owned(),
                    timeout_seconds: 60,
                },
            },
            adoption_instructions: None,
        }],
        declaration: DeclarationSource::Undeclared {
            looked_in: PathBuf::from("/checkouts/onevcs"),
        },
        sources: BTreeMap::from([(
            TargetName::try_from("crate".to_owned()).expect("a name"),
            TargetSource::Host,
        )]),
    };
    let rule = ReleaseRule {
        r#match: RuleMatch::default(),
        adoption: Some(Adoption::Fast),
        default_target: None,
        declaration: Some(DeclarationPolicy::Ignore),
        targets: Vec::new(),
    };
    let file = ReleasesFile {
        version: 1,
        repositories: vec![rule],
        default: ReleaseDefault {
            adoption: Adoption::Fast,
        },
    };
    assert_eq!(file.repositories[0].adoption, Some(Adoption::Fast));
    let acknowledgement = Acknowledgement {
        identity: targets.identity.clone(),
        target: TargetName::try_from("container".to_owned()).expect("a name"),
        landing_commit: "0f1e2d3c4b5a69788796a5b4c3d2e1f0a9b8c7d6".to_owned(),
        version: "2026.8.23".to_owned(),
        recorded_at: "2026-08-23T17:04:11.412Z".to_owned(),
        actor: "nick".to_owned(),
        superseded: vec![SupersededRelease {
            version: "2026.8.22".to_owned(),
            recorded_at: "2026-08-22T09:00:00.000Z".to_owned(),
            actor: "nick".to_owned(),
        }],
    };
    let human_step = ReleaseTarget {
        name: acknowledgement.target.clone(),
        release: ReleaseMethod::HumanStep {
            action: "Push the image to the internal registry and record the tag.".to_owned(),
        },
        adoption_instructions: None,
    };
    assert_eq!(
        human_step.probe(),
        None,
        "a human-step target has no probe to run, by construction"
    );
    assert_eq!(human_step.style(), ReleaseStyle::HumanStep);
    assert_eq!(
        targets.targets[0].probe().map(Probe::form),
        Some("shell"),
        "the event's `form` is the probe's own"
    );

    let declarations = amendment_declaring("pub struct ReleasesFile");
    for declared in [
        "pub struct ReleasesFile { pub version: u32, pub repositories: Vec<ReleaseRule>,",
        "pub default: ReleaseDefault }",
        "pub struct ReleaseDefault { pub adoption: Adoption }",
        "pub struct ReleaseRule { pub r#match: rules::RuleMatch, pub adoption: Option<Adoption>,",
        "pub default_target: Option<TargetName>,",
        "pub targets: Vec<ReleaseTarget> }",
        "pub struct ReleaseTarget { pub name: TargetName, pub release: ReleaseMethod,",
        // The version 3 field, carried across from the declaration so a consumer reading
        // the resolved set finds the template that survived the three layers.
        "pub adoption_instructions:",
        "Option<declaration::InstructionTemplate> }",
        "pub struct TargetName(String);",
        "pub enum Adoption { Fast, Published }",
        "pub enum ReleaseMethod {",
        "Automated { probe: Probe },",
        "HumanStep { action: String },",
        "pub fn style(&self) -> ReleaseStyle;",
        "pub fn probe(&self) -> Option<&Probe>;",
        "pub fn action(&self) -> Option<&str>;",
        "impl ReleaseStyle { pub fn as_str(&self) -> &'static str; }",
        "impl Adoption { pub fn as_str(&self) -> &'static str; }",
        "impl Probe { pub fn form(&self) -> &'static str; }",
        "pub fn select(&self, named: Option<&TargetName>) -> Result<&ReleaseTarget>;",
        "pub enum ReleaseStyle { Automated, HumanStep }",
        "pub enum ReleaseSource { Probed, Acknowledged }",
        "Script { script: PathBuf, args: Vec<String>, timeout_seconds: u64 },",
        "Shell  { shell: String, timeout_seconds: u64 },",
        "pub enum Baseline { At { version: String }, NoRelease }",
        "pub enum BaselineRecord { Established(Baseline),",
        "Unestablished { reason: String, attempted_at: String } }",
        "Released { target: TargetName, style: ReleaseStyle, version: String,",
        "source: ReleaseSource },",
        "NotReleased { at_landing: Baseline, now: String },",
        "AwaitingHumanStep { target: TargetName, action: String, since: String },",
        "NotAnswered { reason: String },",
        "NotLanded,",
        "pub struct SupersededRelease { pub version: String, pub recorded_at: String,",
        "pub struct RepositoryReleases { pub identity: String, pub adoption: Adoption,",
        "pub fn release_targets(repo: &str) -> Result<RepositoryReleases>;",
        "pub fn release_latest(repo: &str, target: Option<&TargetName>) -> Result<ReleaseAnswer>;",
        "pub fn release_status(reference: &str, target: Option<&TargetName>) \
         -> Result<ReleaseStatus>;",
        "pub fn acknowledge_release(reference: &str, target: &TargetName, version: &str,",
        "supersede: bool) -> Result<Acknowledgement>;",
        "pub fn adoption_for(repo: &str) -> Result<Adoption>;",
        // The landing read the release surface's own refusal made necessary, declared
        // here because the repository consuming it is written against this document
        // rather than against the implementation.
        "pub fn landing_status(reference: &str, repo: Option<&str>) -> Result<Landed>;",
    ] {
        assert!(
            declarations.contains(declared),
            "the amendment no longer declares: {declared}"
        );
    }

    // The values a consumer reads out of JSON are spelled as the amendment writes
    // them: a rename that only touched Rust would break every reader of `--json`
    // while still compiling.
    for (spelled, value) in [
        ("fast", serde_json::to_value(Adoption::Fast)),
        ("published", serde_json::to_value(Adoption::Published)),
        ("automated", serde_json::to_value(ReleaseStyle::Automated)),
        ("human-step", serde_json::to_value(ReleaseStyle::HumanStep)),
        ("probed", serde_json::to_value(ReleaseSource::Probed)),
        (
            "acknowledged",
            serde_json::to_value(ReleaseSource::Acknowledged),
        ),
    ] {
        assert_eq!(value.expect("it serializes"), json!(spelled));
        assert!(
            declarations.contains(spelled) || contract().contains(spelled),
            "the amendment does not spell {spelled}"
        );
    }
    assert_eq!(
        serde_json::to_value(ReleaseStatus::Released {
            target: TargetName::try_from("crate".to_owned()).expect("a target"),
            style: ReleaseStyle::Automated,
            version: "1.2.3".to_owned(),
            source: ReleaseSource::Probed,
        })
        .expect("released status serializes"),
        json!({
            "state": "released",
            "target": "crate",
            "style": "automated",
            "version": "1.2.3",
            "source": "probed",
        })
    );
    assert_eq!(
        serde_json::to_value(&acknowledgement).expect("an acknowledgement serializes"),
        json!({
            "identity": "github.com/nickderobertis/onevcs",
            "target": "container",
            "landing_commit": "0f1e2d3c4b5a69788796a5b4c3d2e1f0a9b8c7d6",
            "version": "2026.8.23",
            "recorded_at": "2026-08-23T17:04:11.412Z",
            "actor": "nick",
            "superseded": [{
                "version": "2026.8.22",
                "recorded_at": "2026-08-22T09:00:00.000Z",
                "actor": "nick",
            }],
        })
    );
}

/// The canonical declaration the producer amendment spells, as its own document.
fn documented_declaration() -> String {
    amendment_block_declaring("toml", "[[target]]")
}

#[test]
fn the_canonical_declaration_the_amendment_spells_is_one_this_build_reads() {
    // The point of the whole amendment: six repositories write a declaration against
    // that text and nothing else, so the text has to be a document this build accepts.
    // Read through the public library call a consumer would use, comments and all,
    // rather than through a shape assembled here.
    let declared = onevcs::validate_release_declaration(&documented_declaration(), "the contract")
        .expect("the canonical declaration the contract spells is one this build reads");
    assert_eq!(declared.schema_version, onevcs::declaration::SCHEMA_VERSION);
    assert_eq!(
        declared.probe.as_ref().map(RepositoryPath::as_path),
        Some(Path::new("scripts/release-probe.sh")),
        "the amendment's optional probe is read as the path it spells"
    );
    let name = TargetName::try_from("crate".to_owned()).expect("a name");
    let target = declared.target(&name).expect("the amendment's one target");
    assert_eq!(target.id.to_string(), "crate:onevcs");
    assert_eq!(target.id.registry(), "crate");
    assert_eq!(target.id.name(), "onevcs");
    assert_eq!(
        target.manifest.as_ref().map(RepositoryPath::as_path),
        Some(Path::new("Cargo.toml"))
    );
    assert!(
        target.covers.is_empty(),
        "the amendment's target covers nothing"
    );
    assert!(
        target.what.starts_with("The library"),
        "the amendment's `what` is the sentence it wrote: {:?}",
        target.what
    );
    assert!(
        target.published_by.contains("release.yml"),
        "the amendment's `published_by` names the workflow: {:?}",
        target.published_by
    );

    // The version 3 key, held to the text the same way: the amendment's own example
    // declares a template, it names the blocks a consumer's own overrides, and it asks
    // about a version that is not there yet — which is the property the field exists
    // for. What it renders *to* is the consumer's question and is asked nowhere here.
    let template = target
        .adoption_instructions
        .as_ref()
        .expect("the amendment's example declares adoption instructions");
    assert!(
        template.contains("{% if version %}"),
        "the amendment's example is written for a version that is not there yet: {template:?}"
    );
    assert!(
        template.contains("{% block adopt %}"),
        "…and declares a block a consumer's own template can override: {template:?}"
    );
    let [retired] = &declared.retired[..] else {
        panic!("the amendment spells exactly one [[retired]] entry");
    };
    assert_eq!(retired.id.to_string(), "pypi:onepipeline-ui-cli");
    assert!(!retired.why.is_empty());

    // …and rendering it back reads as the same declaration, which is the promise the
    // amendment makes. The comments it was written with are gone, which is the other
    // half of that promise and the reason it is stated where a caller meets it.
    let rendered = onevcs::render_release_declaration(&declared).expect("it renders");
    assert!(
        !rendered.contains('#'),
        "a rendering answers the declaration and none of the prose around it: {rendered}"
    );
    assert_eq!(
        onevcs::validate_release_declaration(&rendered, "a rendering").expect("it reads back"),
        declared,
        "reading a rendered declaration answers the declaration it was handed"
    );
}

/// A declaration whose one target is `id`, which is the smallest document that puts
/// an identifier to the check a consumer's declaration gets.
fn declaration_naming(id: &str) -> String {
    format!(
        "schema_version = 1\n\n[[target]]\nid = \"{id}\"\nname = \"one\"\n\
         what = \"The artifact.\"\npublished_by = \"release.yml\"\n"
    )
}

#[test]
fn the_amendment_states_the_version_a_producer_writes_and_the_oldest_a_consumer_reads() {
    // Two constants, two promises, and one place they are stated for the six
    // repositories that write against this text. A bump that moved a constant without
    // moving the amendment would leave five of them writing a version nobody declared.
    let unwrapped = |doc: &str| doc.split_whitespace().collect::<Vec<_>>().join(" ");
    let amendments = unwrapped(&regions().0);
    let writes = onevcs::declaration::SCHEMA_VERSION;
    let oldest = onevcs::declaration::OLDEST_SCHEMA_VERSION;
    for sentence in [
        format!("`{writes}` is what a producer writes today; `{oldest}` is still read"),
        // One sentence per bump, spelled at the version it is about rather than at
        // whichever is newest: what version 2 moved does not become what version 3
        // moved when the constant advances, and a producer reading this text is
        // deciding which of the three their own document declares.
        "**Version 2 is the npm scoped form, and version 1 does not stop being readable.**"
            .to_owned(),
        format!(
            "**Version {writes} is the per-target adoption instructions, and versions \
             {oldest} and 2 do not stop being readable.**"
        ),
    ] {
        assert!(
            amendments.contains(&unwrapped(&sentence)),
            "the producer amendment no longer states the readable version range: {sentence}"
        );
    }
    assert!(
        oldest <= writes,
        "a build writes a version it can read: {oldest} to {writes}"
    );

    // …and the canonical example is written at the version a producer writes, so the
    // document six repositories copy is not one release behind the text beside it.
    assert!(
        documented_declaration().contains(&format!("schema_version = {writes}")),
        "the amendment's own example declares the version a producer writes"
    );
}

#[test]
fn the_amendment_spells_the_scoped_form_and_this_build_reads_exactly_what_it_spells() {
    // The amendment is the whole of what six repositories write against, so a producer
    // publishing an npm scoped package has to be able to tell from the text alone that
    // their identifier is expressible — rather than finding out from a refusal. This
    // holds the text and the grammar to each other in both directions.
    let unwrapped = |doc: &str| doc.split_whitespace().collect::<Vec<_>>().join(" ");
    let amendments = unwrapped(&regions().0);
    for sentence in [
        "or the scoped form `@scope/name`, whose scope and package are each a letter \
         or a digit followed by letters, digits, `-`, `_` and `.`",
        "npm really does serve `@oneharness/cli-linux-x64`",
        "which is what refuses `@`, `@/cli`, `@scope/`, and a second slash",
    ] {
        assert!(
            amendments.contains(&unwrapped(sentence)),
            "the producer amendment no longer spells the scoped form: {sentence}"
        );
    }

    // Every identifier the amendment names as one a producer may declare, read the way
    // a consumer validates a declaration.
    for id in [
        "crate:onevcs",
        "npm:onevcs-cli",
        "npm:@oneharness/cli-linux-x64",
        "npm:@oneharness/sdk",
    ] {
        let declared =
            onevcs::validate_release_declaration(&declaration_naming(id), "the contract")
                .unwrap_or_else(|why| panic!("the amendment says {id} is expressible: {why}"));
        assert_eq!(
            declared.targets[0].id.to_string(),
            id,
            "an identifier is answered as the producer spelled it"
        );
    }

    // …and every half-written scope it names as refused, refused for the reason it
    // gives, naming the identifier the producer wrote.
    for id in [
        "npm:@",
        "npm:@/cli",
        "npm:@oneharness/",
        "npm:@oneharness/cli/x64",
    ] {
        let why = onevcs::validate_release_declaration(&declaration_naming(id), "the contract")
            .expect_err("the amendment says this names nothing")
            .to_string();
        assert!(
            why.contains(&format!("{id:?}")) && why.contains("is not a name a registry serves"),
            "a refused identifier is named and explained: {why}"
        );
    }
}

#[test]
fn the_amendment_declares_the_producer_declaration_it_added() {
    // Built from outside the crate with every field named, the way every other
    // amendment is reconciled: the compiler checks the shape, and the assertions below
    // check that the text still declares it.
    let declared = onevcs::Declaration {
        schema_version: onevcs::declaration::SCHEMA_VERSION,
        probe: Some(
            "scripts/release-probe.sh"
                .parse()
                .expect("a repository path"),
        ),
        targets: vec![onevcs::DeclaredTarget {
            id: "crate:onevcs".parse().expect("an identifier"),
            name: TargetName::try_from("crate".to_owned()).expect("a name"),
            what: "The library and the `onevcs` binary."
                .parse()
                .expect("a sentence"),
            published_by: ".github/workflows/release.yml — the publish-crate job."
                .parse()
                .expect("a sentence"),
            manifest: Some("Cargo.toml".parse().expect("a repository path")),
            covers: vec!["npm:onevcs-cli-linux-x64".parse().expect("an identifier")],
            adoption_instructions: Some(
                "{% block adopt %}Move the pin.{% endblock %}"
                    .parse()
                    .expect("a template"),
            ),
        }],
        retired: vec![onevcs::RetiredArtifact {
            id: "pypi:onepipeline-ui-cli".parse().expect("an identifier"),
            why: "What the wrappers released up to v0.1.0."
                .parse()
                .expect("a sentence"),
        }],
    };
    assert_eq!(
        declared.targets[0].covers[0].registry(),
        "npm",
        "a covered artifact keeps the registry it was spelled with"
    );

    let declarations = amendment_declaring("pub struct Declaration");
    for spelled in [
        "pub const FILE: &str = \"release-targets.toml\";",
        "pub const SCHEMA_VERSION: u32 = 3;",
        "pub const OLDEST_SCHEMA_VERSION: u32 = 1;",
        "pub struct Declaration { pub schema_version: u32, pub probe: Option<RepositoryPath>,",
        "pub targets: Vec<DeclaredTarget>,",
        "pub retired: Vec<RetiredArtifact> }",
        "pub fn target(&self, name: &TargetName) -> Option<&DeclaredTarget>;",
        "pub struct DeclaredTarget { pub id: RegistryId, pub name: TargetName,",
        "pub what: Prose, pub published_by: Prose,",
        "pub manifest: Option<RepositoryPath>,",
        "pub covers: Vec<RegistryId>,",
        "pub adoption_instructions: Option<InstructionTemplate> }",
        "pub struct InstructionTemplate(String);",
        "pub struct RetiredArtifact { pub id: RegistryId, pub why: Prose }",
        "impl RegistryId { pub fn registry(&self) -> &str; pub fn name(&self) -> &str; }",
        "pub struct Prose(String);",
        "pub struct RepositoryPath(PathBuf);",
        "impl RepositoryPath { pub fn as_path(&self) -> &Path; }",
        "pub fn read_release_declaration(path: &Path) -> Result<Declaration>;",
        "pub fn validate_release_declaration(document: &str, origin: &str) \
         -> Result<Declaration>;",
        "pub fn render_release_declaration(declared: &Declaration) -> Result<String>;",
    ] {
        assert!(
            declarations.contains(spelled),
            "the producer amendment no longer declares: {spelled}"
        );
    }
    assert_eq!(
        onevcs::declaration::FILE,
        "release-targets.toml",
        "the one name a declaration is found under"
    );

    // The keys a `--json` reader routes on are the document's own, so a rename that
    // only touched Rust would break every consumer while still compiling.
    assert_eq!(
        serde_json::to_value(&declared).expect("a declaration serializes"),
        json!({
            // The version this build writes, spelled as the number a consumer would
            // read off the wire rather than as the constant that produced it.
            "schema_version": 3,
            "probe": "scripts/release-probe.sh",
            "target": [{
                "id": "crate:onevcs",
                "name": "crate",
                "what": "The library and the `onevcs` binary.",
                "published_by": ".github/workflows/release.yml — the publish-crate job.",
                "manifest": "Cargo.toml",
                "covers": ["npm:onevcs-cli-linux-x64"],
                "adoption_instructions": "{% block adopt %}Move the pin.{% endblock %}",
            }],
            "retired": [{
                "id": "pypi:onepipeline-ui-cli",
                "why": "What the wrappers released up to v0.1.0.",
            }],
        })
    );
}

#[test]
fn the_amendment_declares_the_three_layers_a_repositorys_targets_come_from() {
    // Built from outside the crate with every field named, the way every other
    // amendment is reconciled, and then held to the text that declares it.
    let name = |spelled: &str| TargetName::try_from(spelled.to_owned()).expect("a name");
    let releases = RepositoryReleases {
        identity: "github.com/nickderobertis/onevcs".to_owned(),
        adoption: Adoption::Published,
        default_target: Some(name("crate")),
        targets: vec![
            ReleaseTarget {
                name: name("crate"),
                release: ReleaseMethod::Automated {
                    probe: Probe::Script {
                        script: PathBuf::from("scripts/release-probe.sh"),
                        args: vec!["crate:onevcs".to_owned()],
                        timeout_seconds: 60,
                    },
                },
                // Carried across from the declaration, which is what makes the
                // producer's own template reach a consumer that reads the resolved set.
                adoption_instructions: Some(
                    "{% block adopt %}Move the pin.{% endblock %}"
                        .parse()
                        .expect("a template"),
                ),
            },
            ReleaseTarget {
                name: name("container"),
                release: ReleaseMethod::HumanStep {
                    action: "Push the image and record the tag.".to_owned(),
                },
                adoption_instructions: None,
            },
        ],
        declaration: DeclarationSource::Declared {
            document: PathBuf::from("/checkouts/onevcs/release-targets.toml"),
            declared: onevcs::validate_release_declaration(
                &documented_declaration(),
                "the amendment's own fixture",
            )
            .expect("the canonical declaration reads"),
        },
        sources: BTreeMap::from([
            (name("crate"), TargetSource::Declared),
            (name("container"), TargetSource::Host),
        ]),
    };
    let discovery = Discovery {
        released: vec![TargetRelease {
            target: name("crate"),
            style: ReleaseStyle::Automated,
            answer: ReleaseAnswer::NotAnswered {
                reason: "the probe timed out after 60s".to_owned(),
            },
        }],
        releases,
    };

    // The three states of the producer half are three, and the third is never the
    // second: `unreadable()` answers for exactly one of them, which is what a caller
    // deciding "there may be more targets than these" routes on.
    assert_eq!(discovery.releases.declaration.as_str(), "declared");
    assert_eq!(discovery.releases.declaration.unreadable(), None);
    assert_eq!(
        discovery
            .releases
            .declaration
            .declared()
            .map(|declared| declared.targets.len()),
        Some(1),
        "a read declaration travels whole, so a consumer never parses the file itself"
    );
    let undeclared = DeclarationSource::Undeclared {
        looked_in: PathBuf::from("/checkouts/onevcs"),
    };
    let unreadable = DeclarationSource::Unreadable {
        reason: "line 4: unknown key `manifset`".to_owned(),
    };
    assert_eq!(undeclared.as_str(), "undeclared");
    assert_eq!(unreadable.as_str(), "unreadable");
    assert_eq!(
        undeclared.unreadable(),
        None,
        "a repository that declares nothing said so; nothing is unknown about it"
    );
    assert_eq!(
        unreadable.unreadable(),
        Some("line 4: unknown key `manifset`"),
        "…and one this build could not read is the state that carries its reason"
    );
    assert_ne!(
        undeclared, unreadable,
        "the two never compare equal, which is the whole of why they are two variants"
    );
    assert_eq!(DeclarationPolicy::default(), DeclarationPolicy::Merge);
    assert_eq!(DeclarationPolicy::Ignore.as_str(), "ignore");
    assert_eq!(TargetSource::Override.as_str(), "override");

    let declarations = amendment_declaring("pub enum DeclarationSource");
    for spelled in [
        "pub struct ReleaseRule { /* …as above… */ pub declaration: Option<DeclarationPolicy> }",
        "pub enum DeclarationPolicy { Merge, Ignore }",
        "impl DeclarationPolicy { pub fn as_str(&self) -> &'static str; }",
        "pub enum DeclarationSource {",
        "Declared { document: PathBuf, declared: declaration::Declaration },",
        "Undeclared { looked_in: PathBuf },",
        "Unreadable { reason: String },",
        "pub fn as_str(&self) -> &'static str;             // declared | undeclared | unreadable",
        "pub fn declared(&self) -> Option<&declaration::Declaration>;",
        "pub fn unreadable(&self) -> Option<&str>;",
        "pub enum TargetSource { Declared, Host, Override }",
        "impl TargetSource { pub fn as_str(&self) -> &'static str; }",
        "pub declaration: DeclarationSource",
        "pub sources: BTreeMap<TargetName, TargetSource>",
        "pub struct Discovery { pub releases: RepositoryReleases,",
        "pub released: Vec<TargetRelease> }",
        "pub struct TargetRelease { pub target: TargetName, pub style: ReleaseStyle,",
        "pub answer: ReleaseAnswer }",
        "pub fn release_discovery(repo: &str) -> Result<Discovery>;",
    ] {
        assert!(
            declarations.contains(spelled),
            "the consumer amendment no longer declares: {spelled}"
        );
    }

    // The keys a `--json` reader routes on, which are what a consumer that renders
    // this answer rather than linking it reads.
    let document = serde_json::to_value(&discovery).expect("a discovery serializes");
    assert_eq!(
        document["releases"]["declaration"]["state"],
        json!("declared")
    );
    assert_eq!(
        document["releases"]["sources"],
        json!({"container": "host", "crate": "declared"})
    );
    assert_eq!(
        document["released"][0]["answer"],
        json!({"state": "not-answered", "reason": "the probe timed out after 60s"}),
        "`not answered` carries its reason and is never `no-release`, here as everywhere"
    );
}

#[test]
fn the_precedence_among_the_three_layers_is_stated_rather_than_left_to_read_order() {
    // The order is the design, and a reader has to be able to answer "why did this
    // repository resolve these targets" from the text alone. This is what stops the
    // sentences that state it being dropped while the resolution keeps obeying them.
    let unwrapped = |doc: &str| doc.split_whitespace().collect::<Vec<_>>().join(" ");
    let amendments = unwrapped(&regions().0);
    for sentence in [
        "**A repository's targets come from three layers, and their order is fixed rather \
         than a consequence of read order.**",
        "A target this host's `releases.yml` names that the producer does not declare is \
         **added** to the set, after the producer's own.",
        "A target both name — matched on the short name, which is the one vocabulary a \
         `TargetName` already is — is the **host's**, whole, and it keeps the producer's \
         position in the order.",
        "A producer target this host does not name **survives**",
        "`declaration: ignore` drops layer 1 for that rule, so its own targets are the whole \
         answer",
        "**A declaration this build could not read is not a repository that declares \
         nothing**",
        "A host that has configured no release targets and whose repositories declare none \
         answers exactly what it always did",
    ] {
        assert!(
            amendments.contains(&unwrapped(sentence)),
            "the consumer amendment no longer states: {sentence}"
        );
    }

    // …and the rule that says a host does not consume what a repository declares is a
    // document an operator writes, so it is extracted and read rather than described.
    let fixture = amendment_yaml_spelling("declaration: ignore");
    let file: ReleasesFile = yaml(&fixture).expect("the documented fixture must deserialize");
    assert_eq!(
        file.repositories[0].declaration,
        Some(DeclarationPolicy::Ignore),
        "the fixture spells the one key that drops the producer layer"
    );
    assert_eq!(
        file.repositories[0].targets.len(),
        1,
        "…over a rule that then answers with its own targets alone"
    );
    // The same document without the key is the merging default, which is what every
    // rule written before this amendment existed now means.
    let merging: ReleasesFile =
        yaml(&fixture.replace("declaration: ignore", "adoption: published"))
            .expect("a rule naming no policy still reads");
    assert_eq!(merging.repositories[0].declaration, None);
    assert_eq!(
        merging.repositories[0].declaration.unwrap_or_default(),
        DeclarationPolicy::Merge,
        "a rule that says nothing about a producer's declaration merges it"
    );
}

#[test]
fn the_two_release_documents_stay_two_formats_and_the_contract_says_why() {
    // The one thing a later reader is most likely to "fix": two documents about
    // releases, so reconcile them. The amendment carries the argument against that, and
    // this is what stops the argument being dropped while the code keeps both readers.
    let unwrapped = |doc: &str| doc.split_whitespace().collect::<Vec<_>>().join(" ");
    let amendments = unwrapped(&regions().0);
    for sentence in [
        "A repository declares **what it publishes**; a host declares **what it waits on**",
        "Reconciling them into one format would make one of those two facts unstateable.",
    ] {
        assert!(
            amendments.contains(&unwrapped(sentence)),
            "the producer amendment no longer says why the two documents stay two \
             formats: {sentence}"
        );
    }
}

#[test]
fn not_answered_and_not_released_are_distinct_values_wherever_they_travel() {
    // The single most damaging thing this could get wrong, held as a shape rather
    // than as prose: neither the probe's answer nor the status can render one as the
    // other, because they are different tags in the JSON a consumer routes on.
    assert_eq!(
        serde_json::to_value(ReleaseAnswer::NoRelease).expect("it serializes"),
        json!({"state": "no-release"})
    );
    assert_eq!(
        serde_json::to_value(ReleaseAnswer::NotAnswered {
            reason: "the shell probe timed out after 60s".to_owned(),
        })
        .expect("it serializes"),
        json!({"state": "not-answered", "reason": "the shell probe timed out after 60s"})
    );
    assert_eq!(
        serde_json::to_value(ReleaseStatus::NotReleased {
            at_landing: Baseline::At {
                version: "0.12.2".to_owned(),
            },
            now: "0.12.2".to_owned(),
        })
        .expect("it serializes"),
        json!({"state": "not-released", "at_landing": {"state": "at", "version": "0.12.2"},
               "now": "0.12.2"})
    );
    assert_eq!(
        serde_json::to_value(ReleaseStatus::NotReleased {
            at_landing: Baseline::NoRelease,
            now: String::new(),
        })
        .expect("it serializes"),
        json!({"state": "not-released", "at_landing": {"state": "no-release"}, "now": ""}),
        "no release at landing is a state the answer can express, and an empty `now` \
         is no release right now"
    );
    assert_eq!(
        serde_json::to_value(ReleaseStatus::NotAnswered {
            reason: "no baseline was captured".to_owned(),
        })
        .expect("it serializes"),
        json!({"state": "not-answered", "reason": "no baseline was captured"})
    );
    assert_eq!(
        serde_json::to_value(ReleaseStatus::NotLanded).expect("it serializes"),
        json!({"state": "not-landed"})
    );
}

#[test]
fn a_baseline_is_persisted_as_one_of_three_states_rather_than_a_bare_version() {
    // The three the amendment's own `baselines` fixture spells, read back out of it:
    // a bare string could express only the first, and conflating any pair of them is
    // how a change gets reported as released when it is not.
    let fixture = amendment_block_declaring("jsonc", "unestablished");
    let baselines: Value = serde_json::from_str(&format!("{{{fixture}}}"))
        .or_else(|_| serde_json::from_str(&fixture))
        .expect("the baselines fixture is JSON");
    let baselines = &baselines["baselines"];
    let read = |target: &str| -> BaselineRecord {
        let landing = baselines[target]
            .as_object()
            .expect("one landing per target")
            .values()
            .next()
            .expect("the fixture names a landing")
            .clone();
        serde_json::from_value(landing).expect("a baseline record reads back")
    };
    assert_eq!(
        read("crate"),
        BaselineRecord::Established(Baseline::At {
            version: "0.12.2".to_owned(),
        })
    );
    assert_eq!(
        read("wheel"),
        BaselineRecord::Established(Baseline::NoRelease)
    );
    assert_eq!(
        read("npm"),
        BaselineRecord::Unestablished {
            reason: "probe timed out after 60s".to_owned(),
            attempted_at: "2026-08-23T17:04:11.412Z".to_owned(),
        }
    );
    // …and each writes back exactly what it read.
    for target in ["crate", "wheel", "npm"] {
        let written = serde_json::to_value(read(target)).expect("a record serializes");
        let expected = baselines[target]
            .as_object()
            .expect("one landing per target")
            .values()
            .next()
            .expect("the fixture names a landing");
        assert_eq!(&written, expected);
    }
}

#[test]
fn a_v6_registry_round_trips_and_carries_the_rules_reference() {
    let document = json!({
        "version": 6,
        "identities": {
            "github.com/nickderobertis/onevcs": {
                "origin": "https://github.com/nickderobertis/onevcs",
                "gate": "just gate",
            },
            "github.com/acme-corp/service": {
                "origin": "https://github.com/acme-corp/service",
                "gate": "just check",
            },
        },
        "checkouts": {
            "nickderobertis/onevcs": {
                "path": "/home/agent/projects/onevcs",
                "identity": "github.com/nickderobertis/onevcs",
            },
        },
        "rules": "/home/agent/.config/onevcs/rules.yaml",
    });

    let registry: Registry =
        serde_json::from_value(document.clone()).expect("a v6 document must deserialize");
    assert_eq!(registry.version, 6);
    assert_eq!(
        registry.identities["github.com/acme-corp/service"],
        Identity::new("https://github.com/acme-corp/service", "just check")
    );
    assert_eq!(
        registry.checkouts["nickderobertis/onevcs"],
        Checkout {
            path: PathBuf::from("/home/agent/projects/onevcs"),
            identity: "github.com/nickderobertis/onevcs".to_owned(),
        }
    );
    assert_eq!(
        registry.rules,
        Some(PathBuf::from("/home/agent/.config/onevcs/rules.yaml"))
    );

    let round_tripped = serde_json::to_value(&registry).expect("a registry serializes");
    assert_eq!(round_tripped, document);
}

#[test]
fn a_registry_without_a_rules_reference_omits_the_field() {
    let document = json!({"version": 6, "identities": {}, "checkouts": {}});
    let registry: Registry = serde_json::from_value(document.clone()).expect("rules is optional");
    assert_eq!(registry.rules, None);
    assert_eq!(
        serde_json::to_value(&registry).expect("a registry serializes"),
        document
    );
}

#[test]
fn the_registry_names_no_release_targets_reference_at_any_version() {
    // The release-targets document is found at its conventional path under the state
    // root and nowhere else, so this document is the same whether or not a host
    // configures one. An optional key here would have been safe only until somebody
    // used it: every `onevcs` already in the field declares `deny_unknown_fields`, so
    // the first host to configure a target would stop every older build on it, for
    // every verb. Withdrawing the key is what makes that failure stop existing rather
    // than be postponed — and the version does not move either, for the same reason.
    let written = json!({"version": 6, "identities": {}, "checkouts": {}});
    let registry: Registry =
        serde_json::from_value(written.clone()).expect("a registry without a rules key loads");
    assert_eq!(
        serde_json::to_value(&registry).expect("a registry serializes"),
        written,
        "a registry this build writes carries nothing about release targets"
    );

    let fields = serde_json::to_value(Registry {
        version: 6,
        identities: BTreeMap::new(),
        checkouts: BTreeMap::new(),
        rules: Some(PathBuf::from("/home/agent/.config/onevcs/rules.yaml")),
    })
    .expect("a registry serializes");
    let keys: Vec<&String> = fields
        .as_object()
        .expect("the registry is a JSON object")
        .keys()
        .collect();
    assert_eq!(
        keys,
        ["version", "identities", "checkouts", "rules"],
        "the registry declares no release-targets key"
    );
}

#[test]
fn a_malformed_registry_is_rejected_at_the_boundary() {
    let cases = [
        // An identity with no gate.
        json!({"version": 6, "identities": {"k": {"origin": "o"}}, "checkouts": {}}),
        // An identity with no origin.
        json!({"version": 6, "identities": {"k": {"gate": "g"}}, "checkouts": {}}),
        // A checkout pointing nowhere.
        json!({"version": 6, "identities": {}, "checkouts": {"a": {"path": "/tmp/x"}}}),
    ];
    for case in cases {
        assert!(
            serde_json::from_value::<Registry>(case.clone()).is_err(),
            "this must be rejected: {case}"
        );
    }
}

#[test]
fn the_declared_structs_have_exactly_the_declared_fields() {
    // Constructing them with every field named is the assertion: a field that
    // was added, removed, or renamed stops this compiling.
    let change = ChangeRequest {
        id: ChangeId("42".to_owned()),
        url: Url::parse("https://github.com/nickderobertis/onevcs/pull/42").expect("a valid URL"),
        head_sha: Sha("0f1e2d3".to_owned()),
        base: "main".to_owned(),
    };
    let session = Session {
        sealed_bundle: None,
        worktree_reuse: None,
        token: SessionToken("s-7f3a".to_owned()),
        worktree: PathBuf::from("/run/onevcs/s-7f3a/worktree"),
        branch: "feature".to_owned(),
        base: "main".to_owned(),
        conflict: None,
    };

    let declarations = block("rust");
    for declared in [
        "pub struct ChangeRequest { pub id: ChangeId, pub url: Url, pub head_sha: Sha, pub base: String }",
        "pub token: SessionToken, pub worktree: PathBuf, pub branch: String, pub base: String",
    ] {
        assert!(
            declarations.contains(declared),
            "the contract no longer declares: {declared}"
        );
    }

    assert_eq!(change.base, session.base);
}

#[test]
fn stack_metadata_is_host_neutral() {
    let preserved = PreservedBranch {
        branch: "feature".to_owned(),
        base: "main".to_owned(),
        provenance: Provenance::IncompleteStep,
        change_url: Some(
            Url::parse("https://github.com/nickderobertis/onevcs/pull/42").expect("a valid URL"),
        ),
        change_base: Some("feature-below".to_owned()),
    };
    let value = serde_json::to_value(&preserved).expect("a preserved branch serializes");
    let object = value.as_object().expect("an object");

    assert!(object.contains_key("change_url"), "{value}");
    assert!(object.contains_key("change_base"), "{value}");
    for host_specific in ["pr_url", "pr_base", "pull_request", "merge_request"] {
        assert!(
            !object.contains_key(host_specific),
            "`{host_specific}` names one host; the contract is host-neutral"
        );
    }
    assert_eq!(value["provenance"], json!("incomplete-step"));
}

/// The two declared implementations satisfy the two declared traits.
///
/// A compile-time assertion on purpose: what the contract fixes here is the seam,
/// not what either side does behind it. The behaviour is driven through the real
/// binary in `tests/e2e`, against real git and a real origin.
#[test]
fn the_declared_implementations_satisfy_the_declared_traits() {
    fn repository<T: Vcs>(_: &T) {}
    fn host<T: RemoteHost>(_: &T) {}
    repository(&Git);
    host(&GitHub::new("nickderobertis/onevcs").expect("a repository named owner/name"));

    // The values every method signature names are constructible from outside the
    // crate, which is what makes the seam usable by a second implementation.
    let session = Session {
        sealed_bundle: None,
        worktree_reuse: None,
        token: SessionToken("s-7f3a".to_owned()),
        worktree: PathBuf::from("/run/onevcs/s-7f3a/worktree"),
        branch: "feature".to_owned(),
        base: "main".to_owned(),
        conflict: None,
    };
    let request = SessionRequest {
        placement: onevcs::Placement::Shared,
        resume_bundle: None,
        worktree_of: None,
        repo: "nickderobertis/onevcs".to_owned(),
        branch: None,
        branch_name: None,
        branch_prefix: None,
        base: None,
        execution_checkout: None,
        pool: None,
        overflow: None,
        labels: Default::default(),
        refuse_conflicts: false,
        caller_merges_base: false,
    };
    let change = ChangeRequest {
        id: ChangeId("42".to_owned()),
        url: Url::parse("https://github.com/nickderobertis/onevcs/pull/42").expect("a valid URL"),
        head_sha: Sha("0f1e2d3".to_owned()),
        base: "main".to_owned(),
    };
    let check = Check {
        name: "gate".to_owned(),
        status: "completed".to_owned(),
        conclusion: Some("success".to_owned()),
        required: true,
        head: Some(Sha("0f1e2d3".to_owned())),
        url: Url::parse("https://github.com/nickderobertis/onevcs/runs/7").ok(),
        started_at: None,
        completed_at: None,
    };
    let spec = ChangeSpec {
        head: "feature".to_owned(),
        base: "main".to_owned(),
        title: "feat: add the seam".to_owned(),
        body: None,
        draft: None,
        draft_awaiting_checks: false,
    };
    assert_eq!(session.branch, "feature");
    assert_eq!(request.repo, "nickderobertis/onevcs");
    assert_eq!(change.base, spec.base);
    assert!(check.required);
    assert_eq!(Provenance::Complete, Provenance::Complete);
    assert_eq!(Scope::All, Scope::All);
    assert_ne!(Scope::All, Scope::Repo("x".to_owned()));
    assert_eq!(
        MergeOutcome::Merged(Sha("abc".to_owned())),
        MergeOutcome::Merged(Sha("abc".to_owned()))
    );
}

#[test]
fn every_error_says_what_failed_and_which_exit_code_it_is() {
    let cases = [
        (
            Error::NotImplemented {
                operation: "Vcs::open_session",
            },
            "Vcs::open_session is not implemented yet",
        ),
        (
            Error::GateFailed {
                reason: "check `gate` concluded failure".to_owned(),
            },
            "gate failed: check `gate` concluded failure",
        ),
        (
            Error::Invalid {
                reason: "no such registered alias `nope`".to_owned(),
            },
            "invalid input: no such registered alias `nope`",
        ),
        (
            Error::SyncConflict {
                reason: "main moved twice during requeue".to_owned(),
            },
            "sync conflict: main moved twice during requeue",
        ),
        (
            Error::ChecksFailed {
                reason: "required check \"gate\" concluded failure".to_owned(),
            },
            "required check failed: required check \"gate\" concluded failure",
        ),
        (
            Error::ChecksUnsettled {
                reason: "still unsettled: \"gate\"".to_owned(),
            },
            "checks unsettled: still unsettled: \"gate\"",
        ),
        (
            Error::PushRejected {
                reason: "[remote rejected] (pre-receive hook declined)".to_owned(),
            },
            "push rejected: [remote rejected] (pre-receive hook declined)",
        ),
        (
            Error::PushedUnverified {
                reason: "\"feature/x\" is on origin at 0f1e2d3".to_owned(),
            },
            "pushed, merge path unverified: \"feature/x\" is on origin at 0f1e2d3",
        ),
        (
            Error::HostPrerequisite {
                reason: "gh is not installed; install it from https://cli.github.com".to_owned(),
            },
            "host prerequisite missing: gh is not installed; install it from \
             https://cli.github.com",
        ),
        (
            Error::Cancelled {
                reason: "the caller cancelled the publication".to_owned(),
            },
            "publication cancelled: the caller cancelled the publication",
        ),
        (
            Error::PoolExhausted {
                reason: "no session of github.com/acme/x can be placed now".to_owned(),
            },
            "pool exhausted: no session of github.com/acme/x can be placed now",
        ),
        // Deliberately `Invalid`'s own prefix: the amendment fixes what an operator
        // reads for this case as unchanged, and the kind is what a router reads.
        (
            Error::UnresolvableReference {
                reference: "0f1e2d3".to_owned(),
                reason: "\"0f1e2d3\" names no work this host knows".to_owned(),
            },
            "invalid input: \"0f1e2d3\" names no work this host knows",
        ),
    ];
    for (error, expected) in cases {
        assert!(
            error.to_string().starts_with(expected),
            "{error} does not start with {expected:?}"
        );
    }
}

#[test]
fn the_reported_shapes_serialize_the_way_a_json_consumer_reads_them() {
    let recoverable = Recoverable {
        identity: "github.com/nickderobertis/onevcs".to_owned(),
        branch: PreservedBranch {
            branch: "feature".to_owned(),
            base: "main".to_owned(),
            provenance: Provenance::Complete,
            change_url: None,
            change_base: None,
        },
        checkout: PathBuf::from("/home/agent/projects/onevcs"),
        tip: None,
        landed: Landed::No,
        stopped_because: "the run's driver died".to_owned(),
        recover_command: vec![
            "onevcs".to_owned(),
            "recover".to_owned(),
            "feature".to_owned(),
        ],
        held_by: None,
        net_negative: None,
        session: None,
        labels: BTreeMap::new(),
        on_origin: None,
        retirement: None,
    };
    let value = serde_json::to_value(&recoverable).expect("a recoverable serializes");
    assert_eq!(value["branch"]["provenance"], json!("complete"));
    assert_eq!(value["recover_command"][0], json!("onevcs"));
    assert_eq!(value["stopped_because"], json!("the run's driver died"));
    // A row with nothing to warn about is the document a consumer that predates both
    // marks already reads: absent rather than written as null, the way every other
    // optional field in this crate's reported shapes is.
    assert!(
        value.get("held_by").is_none()
            && value.get("net_negative").is_none()
            && value.get("on_origin").is_none(),
        "an unmarked row carries none of the three marks: {value}"
    );
    // …and a marked one reads back as what it said, so a caller that parses `--json`
    // into the type keeps both marks rather than dropping them into a lossy read.
    let marked = Recoverable {
        held_by: Some(HeldBy {
            token: Some(SessionToken("s-0123456789ab".to_owned())),
            worktree: PathBuf::from("/home/agent/.onevcs/workspaces/run/worktree"),
            holding: Holding::OwnerRunning,
        }),
        net_negative: NetNegative::new(LineChange {
            added: 3,
            removed: 481,
        }),
        // Additive and absent for every row nothing preserved, so a marked row is where
        // a consumer that parses `--json` into the type has to keep it rather than drop
        // it into a lossy read.
        on_origin: Some(OnOrigin {
            remote: "https://github.com/nickderobertis/onevcs.git".to_owned(),
            commit: "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c".to_owned(),
        }),
        ..recoverable
    };
    // The one answer every row carries, and the reason the row is a row: `no` is
    // work that has not reached its base, and it is spelled without evidence because
    // there is none to name — only a landing has a record behind it.
    assert_eq!(value["landed"], json!({"state": "no"}));
    let value = serde_json::to_value(&marked).expect("a marked recoverable serializes");
    assert_eq!(value["held_by"]["holding"], json!("owner-running"));
    assert_eq!(value["held_by"]["token"], json!("s-0123456789ab"));
    assert_eq!(value["net_negative"], json!({"added": 3, "removed": 481}));
    assert_eq!(
        value["on_origin"],
        json!({
            "remote": "https://github.com/nickderobertis/onevcs.git",
            "commit": "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c",
        })
    );
    assert_eq!(
        serde_json::from_value::<Recoverable>(value.clone()).expect("a marked row reads back"),
        marked
    );
    // A running publication holds a branch under no session: its token is written as
    // `null` rather than omitted, so a reader meets the key on every hold, and the row
    // reads back as the hold it was.
    let publishing = Recoverable {
        held_by: Some(HeldBy {
            token: None,
            worktree: PathBuf::from(
                "/home/agent/.onevcs/workspaces/publications/feature-1/worktree",
            ),
            holding: Holding::PublicationRunning,
        }),
        ..marked.clone()
    };
    let published = serde_json::to_value(&publishing).expect("a held row serializes");
    assert_eq!(
        published["held_by"],
        json!({
            "token": null,
            "worktree": "/home/agent/.onevcs/workspaces/publications/feature-1/worktree",
            "holding": "publication-running",
        })
    );
    assert_eq!(
        serde_json::from_value::<Recoverable>(published).expect("a publication's hold reads back"),
        publishing
    );
    // …and a hold whose token and holding disagree is refused where it is read, both
    // ways round: a session's hold that names no session, and a publication's that
    // names one.
    for (token, holding) in [
        (json!(null), "owner-running"),
        (json!("s-0123456789ab"), "publication-running"),
    ] {
        let mut lying = serde_json::to_value(&publishing).expect("a held row serializes");
        lying["held_by"]["token"] = token;
        lying["held_by"]["holding"] = json!(holding);
        let refused = serde_json::from_value::<Recoverable>(lying)
            .expect_err("a hold that contradicts itself is not one this reads")
            .to_string();
        assert!(
            refused.contains("the one hold that names none"),
            "the refusal says what was wrong with it: {refused}"
        );
    }
    assert_eq!(
        Holding::PublicationRunning.because(),
        "a publication is running on this branch right now"
    );
    // The mark carries its own rule, so a count that is not net-negative is not a mark
    // this reads back — neither from a document nor from a caller holding the type.
    let mut lying = value;
    lying["net_negative"] = json!({"added": 481, "removed": 3});
    let refused = serde_json::from_value::<Recoverable>(lying)
        .expect_err("a mark that is not net-negative is not one this reads")
        .to_string();
    assert!(
        refused.contains("not a net-negative change"),
        "the refusal says what was wrong with it: {refused}"
    );
    // Both sides of the boundary, because the boundary is the rule: a change that
    // removes fewer lines than it adds is not a mark, and neither is one that trades a
    // line for a line.
    for lines in [(481, 3), (5, 5)] {
        assert!(
            NetNegative::new(LineChange {
                added: lines.0,
                removed: lines.1,
            })
            .is_none(),
            "{lines:?} added and removed is not a net-negative change"
        );
    }

    // A row whose work reached its base says which tier decided that and names the
    // commit that is the evidence — and carries no argv at all, because the row is
    // read to be pasted and pasting this one re-opens a change request for work the
    // base already carries.
    let landed = Recoverable {
        landed: Landed::Yes {
            evidence: LandingEvidence::ChangeRequest {
                commit: Sha("0f1e2d3".to_owned()),
                change_url: Url::parse("https://github.com/nickderobertis/onevcs/pull/58")
                    .expect("a URL"),
            },
        },
        recover_command: Vec::new(),
        ..marked
    };
    let value = serde_json::to_value(&landed).expect("a landed recoverable serializes");
    assert_eq!(
        value["landed"],
        json!({
            "state": "yes",
            "evidence": {
                "tier": "change-request",
                "commit": "0f1e2d3",
                "change_url": "https://github.com/nickderobertis/onevcs/pull/58",
            },
        })
    );
    assert_eq!(value["recover_command"], json!([]));
    assert_eq!(
        serde_json::from_value::<Recoverable>(value).expect("a landed row reads back"),
        landed
    );
    // …and the third answer, which is the whole reason there are three: a branch that
    // landed with no change request and not through this crate leaves nothing in
    // history to read, and that is not a `no`.
    assert_eq!(
        serde_json::to_value(Landed::Unknown).expect("an answer serializes"),
        json!({"state": "unknown"})
    );
    // …and the fourth, which carries a count of what its landing does not cover.
    // Zero is not one of the counts it can carry: a landing with nothing above it is
    // a landing, so a document claiming otherwise is refused where it is read rather
    // than becoming an in-part answer with nothing in part about it.
    assert_eq!(
        serde_json::to_value(Landed::InPart {
            evidence: LandingEvidence::Trailer {
                commit: Sha("0f1e2d3".to_owned()),
            },
            unlanded: NonZeroUsize::new(3).expect("three is not zero"),
        })
        .expect("an answer serializes"),
        json!({
            "state": "in-part",
            "evidence": {"tier": "trailer", "commit": "0f1e2d3"},
            "unlanded": 3,
        })
    );
    let refused = serde_json::from_value::<Landed>(json!({
        "state": "in-part",
        "evidence": {"tier": "trailer", "commit": "0f1e2d3"},
        "unlanded": 0,
    }))
    .expect_err("an in-part landing of nothing is not an answer this reads")
    .to_string();
    assert!(
        refused.contains("nonzero"),
        "the refusal says what was wrong with the count: {refused}"
    );

    // The row is read to be pasted, so the one contradiction it could carry is not a
    // row this reads: an answer saying the work is on the base, beside the argv that
    // publishes it again.
    let mut contradictory = serde_json::to_value(&landed).expect("a landed recoverable");
    contradictory["recover_command"] = json!(["onevcs", "publish-branch", "feature"]);
    let refused = serde_json::from_value::<Recoverable>(contradictory)
        .expect_err("a landed row carrying a command is not one this reads")
        .to_string();
    assert!(
        refused.contains("a row that landed carries no command"),
        "the refusal says what was wrong with it: {refused}"
    );

    assert_eq!(
        serde_json::to_value(MergeOutcome::Merged(Sha("0f1e2d3".to_owned())))
            .expect("an outcome serializes"),
        json!({"merged": "0f1e2d3"})
    );
    assert_eq!(
        serde_json::to_value(MergeOutcome::Queued).expect("an outcome serializes"),
        json!("queued")
    );
    assert_eq!(
        serde_json::to_value(MergeOutcome::Open).expect("an outcome serializes"),
        json!("open")
    );
    assert_eq!(
        serde_json::to_value(Scope::Repo("x".to_owned())).expect("a scope serializes"),
        json!({"repo": "x"})
    );
    assert_eq!(
        serde_json::to_value(Scope::All).expect("a scope serializes"),
        json!("all")
    );
    assert_eq!(
        serde_json::to_value(SessionRequest {
            placement: onevcs::Placement::Shared,
            resume_bundle: None,
            worktree_of: None,
            repo: "onevcs".to_owned(),
            branch: Some("feature".to_owned()),
            branch_name: None,
            branch_prefix: None,
            base: Some("main".to_owned()),
            execution_checkout: Some("isolated".to_owned()),
            pool: None,
            overflow: None,
            labels: Default::default(),
            refuse_conflicts: false,
            caller_merges_base: false,
        })
        .expect("a session request serializes"),
        json!({
            "repo": "onevcs",
            "branch": "feature",
            "base": "main",
            "execution_checkout": "isolated",
        })
    );
}

/// Every command name the two documents spell.
///
/// The approved text is committed verbatim and is never edited, so a verb that
/// closes a gap in it is recorded in `docs/inferred-surface.md` until the contract
/// owner amends the contract. Both are read here, and the assertion over them stays
/// the equality it was: a command the parser has that neither document writes down
/// is a departure, and so is one either writes down that the parser does not have.
fn documented_commands() -> BTreeSet<String> {
    usage_blocks()
        .iter()
        .flat_map(|usage| commands_in(usage))
        .collect()
}

/// Every usage block the two documents spell: the approved contract's, the ones its
/// amendments spell for the verbs they add, and the ones `docs/inferred-surface.md`
/// records as an inference awaiting confirmation.
fn usage_blocks() -> Vec<String> {
    let mut blocks = vec![block("")];
    let amended = usage_in(&regions().0);
    assert!(
        !amended.is_empty(),
        "the amendments spell no command surface; the held-draft amendment did, and this \
         reader is what has to move if that block moved"
    );
    blocks.extend(amended);
    let inferred = usage_in(&repo_file("docs/inferred-surface.md"));
    assert!(
        !inferred.is_empty(),
        "docs/inferred-surface.md records no command surface; if the contract has \
         since absorbed it, this reader is what has to move with it"
    );
    blocks.extend(inferred);
    blocks
}

/// Every bare fenced block in a document that is spelled as `onevcs` usage.
fn usage_in(doc: &str) -> Vec<String> {
    fenced_blocks(doc)
        .into_iter()
        .filter(|(language, body)| {
            language.is_empty()
                && body
                    .lines()
                    .next()
                    .is_some_and(|line| line.starts_with("onevcs "))
        })
        .map(|(_, body)| body)
        .collect()
}

/// The command names one usage block spells.
fn commands_in(usage: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for line in usage.lines() {
        for alternative in line.split('|') {
            let segment = alternative
                .trim()
                .strip_prefix("onevcs ")
                .unwrap_or_else(|| alternative.trim());
            if let Some(name) = segment.split_whitespace().next() {
                // A command name, never an option: `[--body TEXT | --body-file PATH]`
                // puts an option first in an alternative, and it names no command.
                if !name.is_empty()
                    && !name.starts_with('-')
                    && name.chars().all(|c| c.is_ascii_lowercase() || c == '-')
                {
                    names.insert(name.to_owned());
                }
            }
        }
    }
    names
}

#[test]
fn the_contract_and_clap_name_the_same_commands() {
    let implemented: BTreeSet<String> = Cli::command()
        .get_subcommands()
        .map(|c| c.get_name().to_owned())
        .collect();
    assert_eq!(
        documented_commands(),
        implemented,
        "the parser and the two documents that write the command surface down — \
         docs/contract.md and docs/inferred-surface.md — disagree"
    );
}

#[test]
fn every_flag_the_contract_spells_exists_on_the_command_that_takes_it() {
    let mut implemented = BTreeSet::new();
    collect_long_flags(&Cli::command(), &mut implemented);

    let mut documented = BTreeSet::new();
    for usage in usage_blocks() {
        for token in usage.split(|c: char| c.is_whitespace() || c == '[' || c == ']') {
            if let Some(flag) = token.strip_prefix("--") {
                if !flag.is_empty() {
                    documented.insert(flag.to_owned());
                }
            }
        }
    }
    assert!(!documented.is_empty(), "the usage block spells no flags");
    for flag in &documented {
        assert!(
            implemented.contains(flag),
            "the contract spells --{flag}, but no command takes it"
        );
    }
}

fn collect_long_flags(command: &clap::Command, into: &mut BTreeSet<String>) {
    for arg in command.get_arguments() {
        if let Some(long) = arg.get_long() {
            into.insert(long.to_owned());
        }
    }
    for sub in command.get_subcommands() {
        collect_long_flags(sub, into);
    }
}

#[test]
fn the_recoverable_usage_block_spells_exactly_the_flags_its_parser_takes() {
    // The gate above asks whether a documented flag exists on *some* command, and
    // `--repo` exists on several — so dropping it from this block, or adding a flag to
    // this parser without recording it, would pass there. `recoverable`'s flags are
    // consumed by a wrapper that forwards every argument untouched, so this one
    // command is held to its own record, in both directions.
    let usage = usage_in(&repo_file("docs/inferred-surface.md"))
        .into_iter()
        .find(|body| body.starts_with("onevcs recoverable "))
        .expect("docs/inferred-surface.md spells a `recoverable` usage block");
    let documented: BTreeSet<String> = usage
        .split(|c: char| c.is_whitespace() || c == '[' || c == ']')
        .filter_map(|token| token.strip_prefix("--"))
        .filter(|flag| !flag.is_empty())
        .map(str::to_owned)
        .collect();
    let parser = Cli::command();
    let implemented: BTreeSet<String> = parser
        .find_subcommand("recoverable")
        .expect("the parser has `recoverable`")
        .get_arguments()
        .filter_map(|arg| arg.get_long())
        .filter(|long| *long != "help")
        .map(str::to_owned)
        .collect();
    assert_eq!(
        documented, implemented,
        "docs/inferred-surface.md's `recoverable` usage block and the parser disagree about \
         its flags"
    );
}

/// The long flags one command's parser takes, by its path under `onevcs`.
fn parser_flags(path: &[&str]) -> BTreeSet<String> {
    let mut command = Cli::command();
    for name in path {
        command = command
            .find_subcommand(name)
            .unwrap_or_else(|| panic!("the parser has `{}`", path.join(" ")))
            .clone();
    }
    command
        .get_arguments()
        .filter_map(|arg| arg.get_long())
        .filter(|long| *long != "help")
        .map(str::to_owned)
        .collect()
}

/// The long flags one usage line spells.
fn spelled_flags(line: &str) -> BTreeSet<String> {
    line.split(|c: char| c.is_whitespace() || c == '[' || c == ']')
        .filter_map(|token| token.strip_prefix("--"))
        .filter(|flag| !flag.is_empty())
        .map(str::to_owned)
        .collect()
}

#[test]
fn the_history_reads_amendment_spells_exactly_the_flags_each_host_verb_takes() {
    // The gate above asks whether a documented flag exists on *some* command, and
    // `--repo`, `--after` and `--max-pages` exist on several, so a flag dropped from one
    // of these lines or added to one of these parsers would pass there. Budget nodes in
    // other repositories name these command lines, so each is held to its own parser in
    // both directions.
    let usage = usage_in(&regions().0)
        .into_iter()
        .find(|body| body.starts_with("onevcs host artifacts "))
        .expect("the history reads amendment spells the `host artifacts` usage");
    let mut held = BTreeSet::new();
    for line in usage.lines() {
        let Some(rest) = line.strip_prefix("onevcs host ") else {
            continue;
        };
        let verb = rest.split_whitespace().next().expect("a verb");
        assert_eq!(
            spelled_flags(line),
            parser_flags(&["host", verb]),
            "the amendment's `host {verb}` usage and the parser disagree about its flags"
        );
        held.insert(verb.to_owned());
    }
    assert_eq!(
        held,
        ["artifacts", "commits", "merged-change"]
            .map(str::to_owned)
            .into(),
        "the block spells `host artifacts`, `host commits` and `host merged-change`"
    );
}

#[test]
fn the_labels_amendment_spells_exactly_the_flags_the_session_verbs_take() {
    // The gate above asks whether a documented flag exists on *some* command, and a
    // `--label` on one verb would answer for the other. The amendment that added
    // labels spells both verbs' whole surface, so each line is held to its own
    // parser in both directions — a flag added to either parser without recording
    // it, or recorded without existing, fails here.
    let usage = usage_in(&regions().0)
        .into_iter()
        .find(|body| body.starts_with("onevcs session open ") && body.contains("--label"))
        .expect("the labels amendment spells the `session open` and `session holders` usage");
    let mut held = 0;
    for line in usage.lines() {
        let Some(rest) = line.strip_prefix("onevcs session ") else {
            continue;
        };
        let verb = rest.split_whitespace().next().expect("a verb");
        assert_eq!(
            spelled_flags(line),
            parser_flags(&["session", verb]),
            "the amendment's `session {verb}` usage and the parser disagree about its flags"
        );
        held += 1;
    }
    assert_eq!(
        held, 2,
        "the block spells `session open` and `session holders`"
    );

    let declarations = amendment_declaring("SessionRequest  pub labels");
    for declared in [
        "SessionRequest  pub labels: BTreeMap<String, String>",
        "SessionHolder   pub labels: BTreeMap<String, String>",
    ] {
        assert!(
            declarations.contains(declared),
            "the amendment no longer declares: {declared}"
        );
    }
}

#[test]
fn the_labels_amendment_spells_exactly_the_flags_recoverable_takes_and_the_fields_it_added() {
    // `recoverable`'s own flags are already held to `docs/inferred-surface.md` above.
    // This holds them to the *contract*, which is where the two filters and the two
    // row fields are stated and what six repositories read — so a flag added to the
    // parser without amending the contract, or amended without existing, fails here.
    let usage = usage_in(&regions().0)
        .into_iter()
        .find(|body| body.starts_with("onevcs recoverable "))
        .expect("the labels amendment spells the `recoverable` usage");
    assert_eq!(
        spelled_flags(&usage),
        parser_flags(&["recoverable"]),
        "the amendment's `recoverable` usage and the parser disagree about its flags"
    );

    let declarations = amendment_declaring("Recoverable  pub session");
    for declared in [
        "fn recoverable_matching(&self, scope: Scope, selection: &Selection)",
        "fn preserved_matching(&self, scope: Scope, selection: &Selection)",
        "pub struct Selection { pub sessions: Vec<SessionToken>,",
        "Recoverable  pub session: Option<SessionToken>",
        "Recoverable  pub labels: BTreeMap<String, String>",
    ] {
        assert!(
            declarations.contains(declared),
            "the amendment no longer declares: {declared}"
        );
    }

    // …and the two fields are written on every row, `null` and `{}` included, which is
    // what the amendment promises a reader routing on them.
    let value = serde_json::to_value(Recoverable {
        identity: "github.com/acme/project".to_owned(),
        branch: PreservedBranch {
            branch: "feature/x".to_owned(),
            base: "main".to_owned(),
            provenance: Provenance::Complete,
            change_url: None,
            change_base: None,
        },
        checkout: PathBuf::from("/tmp/project"),
        tip: None,
        landed: Landed::No,
        stopped_because: "session s-1 closed without publishing".to_owned(),
        recover_command: Vec::new(),
        held_by: None,
        net_negative: None,
        session: None,
        labels: BTreeMap::new(),
        on_origin: None,
        retirement: None,
    })
    .expect("a recoverable serializes");
    assert_eq!(value["session"], Value::Null);
    assert_eq!(value["labels"], json!({}));

    // The selection is the shape the amendment declares, and an empty one asks for
    // everything — which is what every caller before these flags existed asked for.
    assert!(Selection::default().is_empty());
    assert_eq!(
        serde_json::to_value(Selection {
            detail: onevcs::Detail::Full,
            sessions: vec![SessionToken("s-1".to_owned())],
            labels: BTreeMap::from([("run".to_owned(), "r-1".to_owned())]),
            branch: None,
        })
        .expect("a selection serializes"),
        json!({"detail": "full", "sessions": ["s-1"], "labels": {"run": "r-1"}})
    );
}

/// The age floor `onevcs sweep` applies when a caller says nothing.
///
/// Read out of the record rather than repeated here, and held to the parser below.
/// It is the half of a surface shared with `oneagentgraph sweep` that nobody ever
/// types, which makes it the half that can move without a reader noticing — and a
/// caller forwarding one argument set to two tools would then get two different
/// windows from the same invocation.
#[test]
fn the_sweep_age_floor_defaults_to_the_number_the_record_states() {
    const OPENS: &str = "The age floor's default is ";
    let record = repo_file("docs/inferred-surface.md");
    let line = record
        .lines()
        .find(|line| line.starts_with(OPENS))
        .expect("docs/inferred-surface.md states the age floor's default");
    let documented = line[OPENS.len()..]
        .split('`')
        .nth(1)
        .expect("the documented default is written in backticks");

    let cli = Cli::command();
    let sweep = cli
        .get_subcommands()
        .find(|sub| sub.get_name() == "sweep")
        .expect("the parser has a sweep to take an age floor");
    let argument = sweep
        .get_arguments()
        .find(|arg| arg.get_long() == Some("min-age-hours"))
        .expect("`onevcs sweep` takes --min-age-hours");
    let defaults: Vec<String> = argument
        .get_default_values()
        .iter()
        .map(|value| value.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        defaults,
        vec![documented.to_owned()],
        "docs/inferred-surface.md states an age floor of {documented:?} and the parser \
         defaults to {defaults:?}; the number is shared with `oneagentgraph sweep`, so \
         moving it in one place alone is how the two come to answer differently"
    );
}

/// The two lengths this crate holds a name to, and the documents that state them.
///
/// Both are restated in prose an operator reads — a `TargetName`'s in
/// `docs/inferred-surface.md`, an actor's in the approved amendment — so both are a
/// second statement of a number the code decides. Neither constant is public, and
/// neither should be: what the limit *is* is nobody's business outside this crate,
/// and what a caller meets is the conversion. So the gate is driven through the
/// conversion instead, at exactly the length the document promises and one character
/// past it, which is the pair a number that moved cannot satisfy.
#[test]
fn a_name_is_held_to_the_length_the_documents_state() {
    let documented = |record: &str, opens: &str| -> usize {
        let text = repo_file(record);
        let at = text
            .find(opens)
            .unwrap_or_else(|| panic!("{record} states {opens:?}"));
        text[at + opens.len()..]
            .split_whitespace()
            .next()
            .and_then(|number| number.parse().ok())
            .unwrap_or_else(|| panic!("{record} writes a number after {opens:?}"))
    };

    let longest = documented(
        "docs/inferred-surface.md",
        "`TargetName` | non-empty, at most ",
    );
    TargetName::try_from("c".repeat(longest)).expect("a name of the documented length is one");
    TargetName::try_from("c".repeat(longest + 1))
        .expect_err("a name one character past the documented length is not");

    // An actor's limit is reached through no type — it is read out of the
    // environment where a release is acknowledged — so `tests/e2e/releases.rs` drives
    // this half over the real binary. What is asserted here is that the number is
    // stated where that journey reads it.
    assert!(
        documented("docs/contract.md", "one line, not blank, at most ") > 0,
        "the amendment states the length an actor is held to"
    );
}

/// Every word the landing answer travels as, and the record that documents them.
///
/// The record describes a surface that leaves this process — the tiers a `landed`
/// answer names and the three answers themselves — which makes it a second statement
/// of a vocabulary the types already spell. This is the gate that keeps the two the
/// same one: every spelling is taken from the *types*, by serializing each variant,
/// and the record has to name each in backticks. Rename a variant and this fails
/// naming the word the record still teaches.
#[test]
fn the_record_names_every_word_the_landing_answer_travels_as() {
    let record = repo_file("docs/inferred-surface.md");
    let mut spellings: Vec<String> = Vec::new();
    for answer in [
        Landed::No,
        Landed::Unknown,
        Landed::Yes {
            evidence: LandingEvidence::RecordedLanding {
                commit: Sha("0f1e2d3".to_owned()),
            },
        },
        Landed::Yes {
            evidence: LandingEvidence::ChangeRequest {
                commit: Sha("0f1e2d3".to_owned()),
                change_url: Url::parse("https://example.invalid/changes/1").expect("a URL"),
            },
        },
        Landed::Yes {
            evidence: LandingEvidence::Trailer {
                commit: Sha("0f1e2d3".to_owned()),
            },
        },
        Landed::InPart {
            evidence: LandingEvidence::RecordedLanding {
                commit: Sha("0f1e2d3".to_owned()),
            },
            unlanded: NonZeroUsize::new(2).expect("two is not zero"),
        },
    ] {
        let value = serde_json::to_value(&answer).expect("an answer serializes");
        let state = value["state"].as_str().expect("an answer says which it is");
        spellings.push(state.to_owned());
        if let Some(tier) = value
            .get("evidence")
            .and_then(|evidence| evidence["tier"].as_str())
        {
            spellings.push(tier.to_owned());
        }
    }
    // The state a report gives a branch the base carries and nothing records, which
    // is the value version 2 of that document added beside the seven it had — and
    // the one version 5 added beside those eight, for a branch whose landing a record
    // found and whose commits have gone on past it.
    spellings.push("maybe-landed".to_owned());
    spellings.push("landed-in-part".to_owned());
    for spelling in spellings {
        assert!(
            record.contains(&format!("`{spelling}`")),
            "docs/inferred-surface.md teaches the landing vocabulary, and {spelling:?} is a \
             word the types spell that it does not name"
        );
    }
}

/// The one sentence of approved text the command surface deliberately departs
/// from, and the record that says so.
///
/// Two documents state something about the same options and only one of them is
/// approved, which is a disagreement with nothing keeping the two aligned unless
/// something reads both. This does. Amend the contract and the first assertion
/// fails, naming the record that has to move with it; drop the paragraphs the
/// record keeps and the second fails; withdraw the options themselves and the
/// third does — so the departure cannot quietly become either a lie about what
/// the contract says or a note about options nobody has.
#[test]
fn the_record_names_the_body_sentence_the_branch_keyed_verbs_depart_from() {
    const SENTENCE: &str =
        "reached by an operator naming a branch, not by a caller that drafted a body";
    // Both documents are prose wrapped for reading, so the sentence is looked for
    // in text whose line breaks have been folded away: a paragraph re-wrapped by an
    // editor is not the contract changing its mind.
    let unwrapped = |doc: String| doc.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        unwrapped(contract()).contains(SENTENCE),
        "docs/contract.md no longer says {SENTENCE:?}; if the contract owner has \
         amended it, docs/inferred-surface.md's record of the departure is what \
         moves with it"
    );
    assert!(
        unwrapped(repo_file("docs/inferred-surface.md")).contains(SENTENCE),
        "docs/inferred-surface.md must quote the sentence the branch-keyed body \
         options depart from, so a reader of either document finds the other"
    );

    let cli = Cli::command();
    for verb in ["publish-branch", "recover"] {
        let subcommand = cli
            .get_subcommands()
            .find(|sub| sub.get_name() == verb)
            .unwrap_or_else(|| panic!("the parser has no {verb} to take a body"));
        let mut flags = BTreeSet::new();
        collect_long_flags(subcommand, &mut flags);
        for flag in ["body", "body-file"] {
            assert!(
                flags.contains(flag),
                "`onevcs {verb}` takes --{flag}: that is the departure the record \
                 states, and without it the record states nothing"
            );
        }
    }
}

#[test]
fn the_amendment_declares_the_types_the_widened_seam_gained() {
    // The amendments region says the suite reconciles it with the code the way it
    // reconciles the approved text below the rule — so it has to be reconciled, or
    // the sentence promising it is the only thing holding the two together.
    // Constructing each type with every field named is the half a compiler checks;
    // finding its declaration in the amendment is the half that keeps the text from
    // drifting from what was built.
    let record = SessionRecord {
        session: Session {
            sealed_bundle: None,
            worktree_reuse: None,
            token: SessionToken("s-7f3a".to_owned()),
            worktree: PathBuf::from("/run/onevcs/s-7f3a/worktree"),
            branch: "feature".to_owned(),
            base: "main".to_owned(),
            conflict: None,
        },
        identity: "github.com/nickderobertis/onevcs".to_owned(),
        lifecycle: Lifecycle::Open,
        provenance: Provenance::Complete,
        // The field a later amendment added, declared there rather than here — which
        // is why the assertion below reads the older amendment's declaration
        // unchanged and `the_amendment_declares_the_phase_surface_and_the_retry_link`
        // reads the newer one's.
        retried_by: None,
    };
    let request = PublishRequest {
        policy: Some(MergePolicy::ChangeOpen),
        title: Some(Subject::try_from("feat: add the seam".to_owned()).expect("a subject")),
        body: Some("Why the seam is where it is.".to_owned()),
        // The field the draft amendment added, declared there rather than here, which
        // is why the assertion below reads the older amendment's declaration unchanged.
        draft: None,
        // …and the one the public-boundary amendment added, for the same reason.
        term_scope: TermScope::Registry,
        defer_checks: false,
        adopt: None,
    };
    let publication = Publication {
        session: record.session.token.clone(),
        branch: record.session.branch.clone(),
        policy: MergePolicy::ChangeOpen,
        outcome: PublishOutcome::NothingToPublish,
    };

    let declarations = amendment_declaring("pub struct SessionRecord");
    for declared in [
        "fn session(&self, token: &SessionToken) -> Result<SessionRecord>;",
        "fn close_session(&self, token: &SessionToken) -> Result<Session>;",
        "pub struct SessionRecord { pub session: Session, pub identity: String,",
        "pub lifecycle: Lifecycle, pub provenance: Provenance }",
        "pub enum Lifecycle { Open, Closed }",
        "pub struct PublishRequest { pub policy: Option<MergePolicy>, pub title: Option<Subject>,",
        "pub body: Option<String> }",
        "pub struct Publication { pub session: SessionToken, pub branch: String,",
        "pub policy: MergePolicy, pub outcome: PublishOutcome }",
        "pub enum FailureKind { Gate, Invalid, SyncConflict, NotImplemented }",
        "pub enum Retention { HandedBack(PathBuf), Refused(PathBuf) }",
    ] {
        assert!(
            declarations.contains(declared),
            "the amendment no longer declares: {declared}"
        );
    }

    // The endings it lists are the ones the type has, by the same reconciliation the
    // README gets — the amendment is where a consumer reads them first.
    let listed: BTreeSet<String> = declarations
        .lines()
        .find(|line| line.contains("Merged(Sha)"))
        .expect("the amendment lists the endings")
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty() && word.chars().next().is_some_and(char::is_uppercase))
        .filter(|word| !matches!(*word, "Sha" | "Url"))
        .map(str::to_owned)
        .chain(std::iter::once("Failed".to_owned()))
        .collect();
    assert_eq!(
        listed,
        all_publish_outcomes()
            .into_iter()
            .map(str::to_owned)
            .collect::<BTreeSet<String>>(),
        "the amendment and PublishOutcome disagree about how a publication can end"
    );

    assert_eq!(publication.session, record.session.token);
    assert_eq!(request.policy, Some(MergePolicy::ChangeOpen));
    assert_eq!(
        request.body.as_deref(),
        Some("Why the seam is where it is.")
    );
}

#[test]
fn the_inferred_surface_row_lists_the_fields_publish_request_actually_has() {
    // That row is a rationale — why each field is the shape it is — but it names the
    // fields to do it, and a name is the thing that goes stale. The document says the
    // suite reconciles it; this is where, for the one row a consumer reads before
    // building a request. Every other row's shape is held by
    // `the_amendment_declares_the_types_the_widened_seam_gained` above.
    let row = repo_file("docs/inferred-surface.md")
        .lines()
        .find(|line| line.starts_with("| `PublishRequest` |"))
        .expect("the record has a row for PublishRequest")
        .to_owned();
    let listed: BTreeSet<String> = row
        .split('|')
        .nth(2)
        .expect("the row's inferred-shape column")
        .split(',')
        .map(|span| span.trim().trim_matches('`').to_owned())
        .filter(|span| !span.is_empty())
        .collect();

    // The fields the type has, taken off the type: a request with every one of them
    // set writes every one of them, because each is skipped only when it is absent.
    let request = PublishRequest {
        policy: Some(MergePolicy::ChangeOpen),
        title: Some(Subject::try_from("feat: add the seam".to_owned()).expect("a subject")),
        body: Some("Why the seam is where it is.".to_owned()),
        draft: Some(DraftReason::AwaitingRelease {
            awaiting: "github.com/acme-corp/upstream".to_owned(),
            target: TargetName::try_from("crate".to_owned()).expect("a target name"),
            reference: "feature/the-pinned-branch".to_owned(),
            because: "the pin moves when the release lands".to_owned(),
        }),
        term_scope: TermScope::Identities(vec!["github.com/hiddenco/quietharbor".to_owned()]),
        defer_checks: true,
        adopt: Some(
            Url::parse("https://github.com/acme-corp/widgets/pull/7").expect("a change request"),
        ),
    };
    let serialized = serde_json::to_value(&request).expect("a request serializes");
    let fields: BTreeSet<String> = serialized
        .as_object()
        .expect("a request is an object")
        .keys()
        .cloned()
        .collect();
    assert_eq!(
        listed, fields,
        "docs/inferred-surface.md and PublishRequest disagree about which options a \
         publication takes"
    );
}

#[test]
fn the_history_generator_has_the_surface_the_record_shows() {
    // Three repositories write against the block in `docs/inferred-surface.md`, so what it
    // declares is held to what the module does: each struct's public fields in order with
    // their types, and the function's signature.
    let record = repo_file("docs/inferred-surface.md");
    let block = record
        .split("```rust\n")
        .find(|block| block.contains("pub struct HistoryShape"))
        .and_then(|block| block.split("```").next())
        .expect("the record shows the history generator");
    // A signature with no body is how a record shows a function.
    let shown = block.replace("onevcs::Result<History>;", "onevcs::Result<History> {}");
    let declared = |source: &str| -> Vec<(String, String)> {
        let mut found = Vec::new();
        for item in syn::parse_file(source).expect("Rust").items {
            match item {
                syn::Item::Struct(item) if matches!(item.vis, syn::Visibility::Public(_)) => {
                    let fields: Vec<String> = item
                        .fields
                        .iter()
                        .map(|field| {
                            let (name, kind) = (&field.ident, &field.ty);
                            quote::quote!(#name: #kind).to_string()
                        })
                        .collect();
                    found.push((item.ident.to_string(), fields.join(", ")));
                }
                syn::Item::Fn(item) if matches!(item.vis, syn::Visibility::Public(_)) => {
                    let inputs = item.sig.inputs;
                    let output = match item.sig.output {
                        syn::ReturnType::Type(_, output) => quote::quote!(#output).to_string(),
                        syn::ReturnType::Default => String::new(),
                    };
                    // The crate's own alias, spelled by its full path where the record is read.
                    let output = output.replace("onevcs :: Result", "Result");
                    let signature = format!("{} -> {output}", quote::quote!(#inputs));
                    found.push((item.sig.ident.to_string(), signature));
                }
                _ => {}
            }
        }
        found
    };
    let module = repo_file("crates/onevcs-testing/src/history.rs");
    assert_eq!(declared(&shown), declared(&module));
}

#[test]
fn the_inferred_surface_row_lists_the_fields_a_change_spec_actually_has() {
    // The row a consumer implementing `RemoteHost` reads before it writes
    // `open_change`, and — like the two rows below it — a restatement of a type, which
    // is the thing that goes stale. The document says the suite reconciles it; this is
    // where, for the seam's own side of a publication.
    let row = repo_file("docs/inferred-surface.md")
        .lines()
        .find(|line| line.starts_with("| `ChangeSpec` |"))
        .expect("the record has a row for ChangeSpec")
        .to_owned();
    let listed: BTreeSet<String> = row
        .split('|')
        .nth(2)
        .expect("the row's inferred-shape column")
        .split(',')
        .map(|span| span.trim().trim_matches('`').to_owned())
        .filter(|span| !span.is_empty())
        .collect();

    // Taken off the type: a spec with every field set writes every one of them,
    // because each is skipped only when it is absent.
    let spec = ChangeSpec {
        head: "feature".to_owned(),
        base: "main".to_owned(),
        title: "feat: add the seam".to_owned(),
        body: Some("Why the seam is where it is.".to_owned()),
        draft: Some(DraftReason::AwaitingRelease {
            awaiting: "github.com/acme-corp/upstream".to_owned(),
            target: TargetName::try_from("crate".to_owned()).expect("a target name"),
            reference: "feature/the-pinned-branch".to_owned(),
            because: "the pin moves when the release lands".to_owned(),
        }),
        draft_awaiting_checks: true,
    };
    let serialized = serde_json::to_value(&spec).expect("a spec serializes");
    let fields: BTreeSet<String> = serialized
        .as_object()
        .expect("a spec is an object")
        .keys()
        .cloned()
        .collect();
    assert_eq!(
        listed, fields,
        "docs/inferred-surface.md and ChangeSpec disagree about what a change request is \
         opened with"
    );
}

#[test]
fn the_inferred_surface_row_lists_every_ending_publish_outcome_actually_has() {
    // The third copy of the endings, after the amendment and the README, and the one
    // nothing reconciled: a row that restates a type is the thing that goes stale,
    // and this row is what a consumer reads before it writes the match.
    let row = repo_file("docs/inferred-surface.md")
        .lines()
        .find(|line| line.starts_with("| `PublishOutcome` |"))
        .expect("the record has a row for PublishOutcome")
        .to_owned();
    let listed: BTreeSet<String> = row
        .split('|')
        .nth(2)
        .expect("the row's inferred-shape column")
        .split('/')
        .map(|span| span.trim().trim_matches('`').to_owned())
        .filter(|span| !span.is_empty())
        .collect();

    // Taken off the type, through the serialization the row is written in: the row
    // spells the wire words, and the endings are what the enum serializes as.
    let spelled: BTreeSet<String> = all_publish_outcomes()
        .into_iter()
        .map(|variant| {
            let mut wire = String::new();
            for (at, letter) in variant.char_indices() {
                if letter.is_ascii_uppercase() {
                    if at > 0 {
                        wire.push('-');
                    }
                    wire.push(letter.to_ascii_lowercase());
                } else {
                    wire.push(letter);
                }
            }
            wire
        })
        .collect();
    assert_eq!(
        listed, spelled,
        "docs/inferred-surface.md and PublishOutcome disagree about how a publication can end"
    );
}

#[test]
fn the_amendment_names_every_option_publish_takes_that_the_approved_usage_does_not() {
    // The approved usage block is committed verbatim and spells `publish` with two
    // options, so an option added since is written down in an amendment or nowhere.
    // `every_flag_the_contract_spells_exists_on_the_command_that_takes_it` holds the
    // other direction — a documented flag the parser lacks — and could not hold this
    // one: a flag nobody wrote down is a flag nothing reads.
    let approved: BTreeSet<String> = block("")
        .lines()
        .filter(|line| line.starts_with("onevcs publish "))
        .flat_map(|line| line.split(|c: char| c.is_whitespace() || c == '[' || c == ']'))
        .filter_map(|token| token.strip_prefix("--").map(str::to_owned))
        .collect();
    assert!(
        approved.contains("title"),
        "the approved usage no longer spells `onevcs publish`'s options: {approved:?}"
    );

    let mut implemented = BTreeSet::new();
    collect_long_flags(
        Cli::command()
            .get_subcommands()
            .find(|command| command.get_name() == "publish")
            .expect("the parser has a publish command"),
        &mut implemented,
    );
    // clap's own, on every command it generates — not part of anybody's contract.
    implemented.remove("help");

    // Three amendments each add options to `publish`, and each says so on a line that
    // opens with the command: the body's, the held draft's, and the term scope's.
    let amended: BTreeSet<String> = backticked_on_line("`onevcs publish` takes the body two ways")
        .into_iter()
        .chain(backticked_on_line("`onevcs publish` takes a draft as"))
        .chain(backticked_on_line("`onevcs publish` takes a term scope as"))
        .chain(backticked_on_line(
            "`onevcs publish` takes deferred checks as",
        ))
        .filter_map(|span| span.strip_prefix("--").map(str::to_owned))
        .collect();
    assert_eq!(
        amended,
        implemented.difference(&approved).cloned().collect(),
        "the amendment and `onevcs publish` disagree about which options it takes \
         beyond the approved two"
    );
}

#[test]
fn the_amendment_declares_what_a_hosts_checks_say_about_where_they_came_from() {
    // Reconciled the same way the widened seam above is: the type is built with
    // every field named, and the amendment is held to declaring it. What makes this
    // one worth gating is that the sources are the *answer* — a caller reads them to
    // tell "every check on this change request" from "the workflow checks, and
    // whatever a third-party integration posted is invisible to this credential" —
    // so a build that stopped reporting them would still compile everywhere.
    let answer = ChangeChecks {
        checks: vec![Check {
            name: "gate".to_owned(),
            status: "completed".to_owned(),
            conclusion: Some("success".to_owned()),
            required: true,
            head: None,
            url: None,
            started_at: None,
            completed_at: None,
        }],
        sources: [CheckSource::Actions, CheckSource::BranchRules]
            .into_iter()
            .collect(),
    };
    assert!(
        !answer.complete(),
        "an answer without the host's own rollup in it has not seen every check"
    );
    assert!(
        ChangeChecks {
            checks: Vec::new(),
            sources: [CheckSource::StatusChecks].into_iter().collect(),
        }
        .complete(),
        "the host's own rollup is the complete answer, empty or not"
    );

    let declarations = amendment_declaring("pub struct ChangeChecks");
    for declared in [
        "fn change_checks(&self, cr: &ChangeRequest) -> Result<ChangeChecks>;",
        "pub struct ChangeChecks { pub checks: Vec<Check>, pub sources: BTreeSet<CheckSource> }",
        "impl ChangeChecks { pub fn complete(&self) -> bool; }",
        "pub enum CheckSource { StatusChecks, Actions, BranchRules }",
    ] {
        assert!(
            declarations.contains(declared),
            "the amendment no longer declares: {declared}"
        );
    }

    // A source is a value a consumer reads out of JSON, so the spellings the
    // amendment writes are the ones it serializes as.
    for (source, spelled) in [
        (CheckSource::StatusChecks, "status-checks"),
        (CheckSource::Actions, "actions"),
        (CheckSource::BranchRules, "branch-rules"),
    ] {
        assert_eq!(
            serde_json::to_value(source).expect("a source serializes"),
            json!(spelled)
        );
        assert!(
            declarations.contains(spelled),
            "the amendment does not spell {spelled}"
        );
    }
    assert_eq!(
        serde_json::to_value(&answer).expect("the answer serializes")["sources"],
        json!(["actions", "branch-rules"])
    );
}

#[test]
fn the_amendment_declares_the_commit_a_check_is_attached_to() {
    // Reconciled the way the amendments above are: the type is built from outside
    // the crate with every field named, and the amendment is held to declaring it.
    // What is worth gating beyond that is the *serialization*, because that is the
    // half a compiler cannot check — a consumer reads a `Check` out of JSON, and an
    // absent commit written as `null` or filled in from somewhere would read as an
    // answer the host never gave.
    let attached = Check {
        name: "gate".to_owned(),
        status: "completed".to_owned(),
        conclusion: Some("failure".to_owned()),
        required: true,
        head: Some(Sha("0f1e2d3".to_owned())),
        url: Url::parse("https://github.com/nickderobertis/onevcs/actions/runs/1/job/2").ok(),
        started_at: None,
        completed_at: None,
    };
    let unsaid = Check {
        head: None,
        url: None,
        ..attached.clone()
    };
    assert_ne!(
        attached, unsaid,
        "a check the host named a commit for is not the same answer as one it did not"
    );

    let written = serde_json::to_value(&attached).expect("a check serializes");
    assert_eq!(written["head"], json!("0f1e2d3"));
    assert_eq!(
        written["url"],
        json!("https://github.com/nickderobertis/onevcs/actions/runs/1/job/2")
    );
    assert_eq!(
        serde_json::to_value(&unsaid).expect("a check serializes"),
        json!({
            "name": "gate",
            "status": "completed",
            "conclusion": "failure",
            "required": true,
        }),
        "an absent commit is omitted rather than written as null"
    );
    // …and a check written before the fields existed still reads, as one whose
    // commit that build never recorded.
    let older: Check = serde_json::from_value(json!({
        "name": "gate",
        "status": "completed",
        "conclusion": "failure",
        "required": true,
    }))
    .expect("a check an older build wrote still reads");
    assert_eq!(older, unsaid);

    let declarations = amendment_declaring("pub head: Option<Sha>");
    for declared in [
        "pub head: Option<Sha>,               // the commit the host attached this check to",
        "pub url: Option<Url>,                // where the check is on the host",
    ] {
        assert!(
            declarations.contains(declared),
            "the amendment no longer declares: {declared}"
        );
    }
    // Two fields and no method over them: what to do about a check whose commit is
    // not the one you are holding is the caller's reading, and this crate's own is
    // private to the publication path. An amendment that declared a method here
    // would be a public item the approved contract does not name.
    assert!(
        !declarations.contains("impl Check"),
        "the amendment declares no method over the two fields: {declarations}"
    );
}

#[test]
fn the_amendment_declares_the_holder_enumeration_and_the_shape_it_answers() {
    // Reconciled the way the two amendments above are: the type is built from
    // outside the crate with every field named, and the amendment is held to
    // declaring it. What is worth gating here beyond that is the serialization —
    // `onevcs session holders --json` printed this shape before it was a public
    // type, so a rename that only touched Rust would break every reader of the
    // command while still compiling.
    let holder = SessionHolder {
        token: SessionToken("s-7f3a".to_owned()),
        identity: "github.com/nickderobertis/onevcs".to_owned(),
        branch: "feature".to_owned(),
        worktree: PathBuf::from("/run/onevcs/s-7f3a/worktree"),
        owner_pid: 4321,
        state: Lifecycle::Open,
        liveness: Liveness::Live,
        labels: BTreeMap::new(),
    };
    let value = serde_json::to_value(&holder).expect("a holder serializes");
    assert_eq!(
        value,
        json!({
            "token": "s-7f3a",
            "identity": "github.com/nickderobertis/onevcs",
            "branch": "feature",
            "worktree": "/run/onevcs/s-7f3a/worktree",
            "owner_pid": 4321,
            "state": "open",
            "liveness": "live",
            "labels": {},
        })
    );
    assert_eq!(
        serde_json::from_value::<SessionHolder>(value).expect("and reads back"),
        holder,
        "the shape the command prints is the shape a consumer parses"
    );
    for (liveness, spelled) in [(Liveness::Live, "live"), (Liveness::Stale, "stale")] {
        assert_eq!(liveness.as_str(), spelled);
        assert_eq!(
            serde_json::to_value(liveness).expect("a liveness serializes"),
            json!(spelled),
            "a caller rendering `as_str` and one reading the JSON must agree"
        );
    }

    let declarations = amendment_declaring("pub struct SessionHolder");
    for declared in [
        "pub fn session_holders(repo: &str) -> Result<Vec<SessionHolder>>;",
        "pub struct SessionHolder { pub token: SessionToken, pub identity: String,",
        "pub branch: String, pub worktree: PathBuf,",
        "pub owner_pid: u32, pub state: Lifecycle,",
        "pub liveness: Liveness }",
        "pub enum Liveness { Live, Stale }",
        "impl Liveness { pub fn as_str(&self) -> &'static str; }",
    ] {
        assert!(
            declarations.contains(declared),
            "the amendment no longer declares: {declared}"
        );
    }
}

/// Every leaf of the command surface: a top-level command with no subcommands, or
/// each subcommand of one that has them, spelled the way a user types it.
fn command_leaves() -> BTreeSet<String> {
    fn walk(command: &clap::Command, prefix: &str, into: &mut BTreeSet<String>) {
        let mut subcommands = command.get_subcommands().peekable();
        if subcommands.peek().is_none() {
            into.insert(prefix.to_owned());
            return;
        }
        for sub in subcommands {
            let named = match prefix.is_empty() {
                true => sub.get_name().to_owned(),
                false => format!("{prefix} {}", sub.get_name()),
            };
            walk(sub, &named, into);
        }
    }
    let mut leaves = BTreeSet::new();
    walk(&Cli::command(), "", &mut leaves);
    leaves
}

/// One operation of the table below: its path, type-checked, and the same path as
/// the text the table reads by.
///
/// One token produces both, so the name in the table cannot drift from the operation
/// it names — a row that has gone stale fails to compile rather than passing as a
/// string nothing resolves.
macro_rules! operation {
    ($op:expr) => {{
        let _typed = $op;
        stringify!($op)
    }};
}

/// The typed library operation each command is a rendering of.
///
/// One row per leaf of the command surface, reconciled three ways by the test below:
/// the commands must be exactly the parser's leaves, each operation must exist (the
/// macro names it as a value), and the handler `app.rs` dispatches that command to
/// must be the one that calls it. That is what stops the next command from being
/// added as a handler with its operation buried inside it.
fn operation_of() -> Vec<(&'static str, &'static str)> {
    vec![
        ("register", operation!(onevcs::register_checkout)),
        ("repos", operation!(onevcs::repositories)),
        ("resolve", operation!(onevcs::resolve_repository)),
        ("session open", operation!(<dyn Vcs>::open_session)),
        ("session adopt", operation!(<dyn Vcs>::adopt_session)),
        ("session close", operation!(onevcs::close_session)),
        (
            "session prepare-release",
            operation!(onevcs::prepare_release),
        ),
        ("session release", operation!(onevcs::release_session)),
        ("session holders", operation!(onevcs::session_holders)),
        ("publish", operation!(onevcs::publish)),
        ("publish-branch", operation!(onevcs::publish_branch)),
        ("change show", operation!(onevcs::session_change)),
        ("change describe", operation!(onevcs::describe_change)),
        ("change comments", operation!(onevcs::review_comments)),
        (
            "change comment show",
            operation!(onevcs::read_standing_comment),
        ),
        (
            "change comment upsert",
            operation!(onevcs::upsert_standing_comment),
        ),
        ("change reply", operation!(onevcs::reply_to_comment)),
        ("change standings", operation!(onevcs::change_standings)),
        ("change follow-checks", operation!(onevcs::follow_checks)),
        ("change retarget", operation!(onevcs::retarget_change)),
        ("change reopen", operation!(onevcs::reopen_change)),
        ("change close", operation!(onevcs::close_change)),
        ("change ready", operation!(onevcs::ready_change)),
        ("preserve", operation!(onevcs::preserve)),
        ("replace-branch", operation!(onevcs::replace_branch)),
        ("stack-base", operation!(onevcs::assemble_stack_base)),
        ("recover", operation!(onevcs::recover)),
        ("recoverable", operation!(<dyn Vcs>::recoverable_matching)),
        ("status", operation!(onevcs::work_status)),
        ("import", operation!(onevcs::import_branch)),
        ("integrate", operation!(onevcs::integrate)),
        ("sync", operation!(onevcs::sync)),
        ("sweep", operation!(onevcs::sweep)),
        ("events", operation!(onevcs::EventLines::open)),
        ("artifact cat", operation!(onevcs::read_artifact)),
        ("rules check", operation!(onevcs::rules_check)),
        ("release targets", operation!(onevcs::release_targets)),
        ("release discover", operation!(onevcs::release_discovery)),
        ("release latest", operation!(onevcs::release_latest)),
        ("release status", operation!(onevcs::release_status)),
        (
            "release acknowledge",
            operation!(onevcs::acknowledge_release),
        ),
        (
            "release declaration",
            operation!(onevcs::read_release_declaration),
        ),
        ("release holdup", operation!(onevcs::release_holdup)),
        ("release check-adoption", operation!(onevcs::adoption_check)),
        (
            "pool declaration",
            operation!(onevcs::repository_config::read_repository_maintenance),
        ),
        ("pool status", operation!(onevcs::pool_status)),
        ("pool prune", operation!(onevcs::pool_prune)),
        ("pool maintain", operation!(onevcs::pool_maintain)),
        ("retire", operation!(onevcs::retire)),
        ("reclaim", operation!(onevcs::retire)),
        ("retire-finished", operation!(onevcs::retire_finished)),
        ("supersede", operation!(onevcs::record_supersession)),
        ("boundary inspect", operation!(onevcs::inspect_repository)),
        ("boundary check", operation!(onevcs::check_public_output)),
        (
            "boundary sanitize",
            operation!(onevcs::sanitize_public_output),
        ),
        ("boundary terms", operation!(onevcs::declared_terms)),
        ("boundary schema", operation!(onevcs::boundary_schema)),
        ("export", operation!(onevcs::export)),
        ("rules apply", operation!(onevcs::rules_apply)),
        (
            "host release-changes",
            operation!(onevcs::host_query::release_changes),
        ),
        (
            "host change-checks",
            operation!(onevcs::host_query::change_checks),
        ),
        (
            "host commit-runs",
            operation!(onevcs::host_query::commit_runs),
        ),
        ("host run-jobs", operation!(onevcs::host_query::run_jobs)),
        ("host runs", operation!(onevcs::host_query::runs)),
        (
            "host run-artifacts",
            operation!(onevcs::host_query::run_artifacts),
        ),
        ("host artifact", operation!(onevcs::host_query::artifact)),
        (
            "host artifacts",
            operation!(onevcs::host_query::named_artifacts),
        ),
        ("host commits", operation!(onevcs::host_query::commits)),
        (
            "host merged-change",
            operation!(onevcs::host_query::merged_change),
        ),
        ("host schema", operation!(onevcs::host_query::host_schema)),
        ("link", operation!(onevcs::web_link)),
        ("gh", operation!(onevcs::usage::pass_through)),
        ("usage report", operation!(onevcs::usage::report)),
        ("usage compact", operation!(onevcs::usage::compact)),
        (
            "usage shim install",
            operation!(onevcs::usage::install_shim),
        ),
        ("usage shim remove", operation!(onevcs::usage::remove_shim)),
    ]
}

/// `app.rs`'s own dispatch, as the map from a command to the function that renders
/// it: read out of the source rather than restated, because what this reconciles is
/// which handler each command actually reaches.
fn handler_of() -> BTreeMap<String, String> {
    let source = repo_file("crates/onevcs/src/app.rs");
    let dispatch = source
        .split_once("fn dispatch(")
        .expect("app.rs dispatches the commands it renders")
        .1;
    let dispatch = dispatch.split_once("\n}\n").expect("the dispatch ends").0;
    let mut handlers = BTreeMap::new();
    let mut nested: Option<String> = None;
    let mut within: Option<String> = None;
    for line in dispatch.lines().map(str::trim) {
        // `Command::Session { command } => match command {` opens a group whose arms
        // are that command's subcommands.
        if let Some(variant) = line
            .strip_prefix("Command::")
            .and_then(|rest| rest.split_once(" { command } => match command {"))
            .map(|(variant, _)| variant)
        {
            nested = Some(kebab(variant));
            continue;
        }
        // …and `ChangeCommand::Comment { command } => …` one inside it.
        if let Some((group, _)) = line.split_once(" { command } => match command {") {
            let (_, variant) = group.split_once("::").expect("a variant opens a group");
            let outer = nested.take().expect("a group inside another");
            nested = Some(format!("{outer} {}", kebab(variant)));
            within = Some(outer);
            continue;
        }
        if line == "}," {
            nested = within.take();
            continue;
        }
        let Some((left, right)) = line.split_once(" => ") else {
            continue;
        };
        let Some((_, variant)) = left.split_once("::") else {
            continue;
        };
        let variant = variant.split(['(', ' ']).next().unwrap_or(variant);
        let handler = right.split('(').next().unwrap_or(right);
        if variant.is_empty() || handler.is_empty() {
            continue;
        }
        let command = match &nested {
            Some(prefix) => format!("{prefix} {}", kebab(variant)),
            None => kebab(variant),
        };
        handlers.insert(command, handler.to_owned());
    }
    handlers
}

/// A clap subcommand's name, which is its variant spelled in kebab-case.
fn kebab(variant: &str) -> String {
    let mut name = String::new();
    for (index, character) in variant.char_indices() {
        if character.is_ascii_uppercase() && index > 0 {
            name.push('-');
        }
        name.push(character.to_ascii_lowercase());
    }
    name
}

/// The body of one function of `app.rs`, from its signature to the closing brace in
/// the first column.
fn handler_body(source: &str, handler: &str) -> String {
    let opened = source
        .split_once(&format!("\nfn {handler}("))
        .unwrap_or_else(|| panic!("app.rs declares no `fn {handler}`"))
        .1;
    opened
        .split_once("\n}\n")
        .unwrap_or_else(|| panic!("`fn {handler}` never ends"))
        .0
        .to_owned()
}

#[test]
fn every_command_renders_a_typed_library_operation() {
    let commands = command_leaves();
    let operations = operation_of();
    let covered: BTreeSet<String> = operations
        .iter()
        .map(|(command, _)| (*command).to_owned())
        .collect();
    assert_eq!(
        commands, covered,
        "every command of this crate is a rendering of a typed library operation, and \
         this table is where the two are reconciled: a command with no row has an \
         operation nobody outside the binary can reach, and a row with no command names \
         one nothing renders"
    );

    // …and the row's operation is the one that command's own handler calls, read out
    // of `app.rs` rather than taken on trust: a row paired with the wrong operation,
    // or a handler that went back to doing the work itself, fails here.
    let source = repo_file("crates/onevcs/src/app.rs");
    let handlers = handler_of();
    for (command, operation) in &operations {
        let handler = handlers
            .get(*command)
            .unwrap_or_else(|| panic!("app.rs dispatches nothing for `onevcs {command}`"));
        let body = handler_body(&source, handler);
        // Two spellings, because an operation is reached two ways: a free function by
        // path, and a method of the seam on whichever implementation was supplied.
        let named = operation
            .trim_start_matches("<dyn ")
            .replace('>', "")
            .replace("onevcs::", "");
        let method = named
            .rsplit("::")
            .next()
            .expect("a last segment")
            .to_owned();
        assert!(
            body.contains(&named) || body.contains(&format!(".{method}(")),
            "`onevcs {command}` is dispatched to `{handler}`, which does not call \
             {operation} — the table says it renders that operation"
        );
    }
}

/// The properties a generated object schema names, in order, and which may be `null`.
fn schema_fields(schema: &serde_json::Value) -> (Vec<String>, Vec<String>) {
    let properties = schema["properties"].as_object().expect("an object schema");
    let nullable = properties
        .iter()
        .filter(|(_, property)| {
            property["type"]
                .as_array()
                .is_some_and(|types| types.iter().any(|t| t == "null"))
                || property["anyOf"]
                    .as_array()
                    .is_some_and(|any| any.iter().any(|s| s["type"] == "null"))
        })
        .map(|(name, _)| name.clone())
        .collect();
    (properties.keys().cloned().collect(), nullable)
}

#[test]
fn the_host_query_amendment_names_the_fields_the_schema_carries() {
    // docs/contract.md states the four answers' shapes for the repositories that read
    // them; the Rust types are what `host schema --json` is generated from. Each list
    // in the amendment's block is held to the generated schema, both ways and in order.
    let block: serde_json::Value =
        serde_json::from_str(&amendment_block_declaring("json", "\"release-changes\""))
            .expect("the host-query amendment's field block is JSON");
    let schema = onevcs::host_query::host_schema();
    let names = |key: &str| -> Vec<String> {
        block[key]
            .as_array()
            .unwrap_or_else(|| panic!("the block lists {key}"))
            .iter()
            .map(|name| name.as_str().expect("a field name").to_owned())
            .collect()
    };
    let nullable = |key: &str| -> Vec<String> {
        block["nullable"][key]
            .as_array()
            .map(|names| {
                names
                    .iter()
                    .map(|name| name.as_str().expect("a field name").to_owned())
                    .collect()
            })
            .unwrap_or_default()
    };
    let objects = [
        ("release-changes", &schema["release-changes"]),
        ("change-checks", &schema["change-checks"]),
        ("commit-runs", &schema["commit-runs"]),
        ("run-jobs", &schema["run-jobs"]),
        ("run", &schema["commit-runs"]["$defs"]["Run"]),
        ("job", &schema["run-jobs"]["$defs"]["Job"]),
        ("change", &schema["release-changes"]["$defs"]["Change"]),
        (
            "commit",
            &schema["release-changes"]["$defs"]["ReleaseCommit"],
        ),
        (
            "change-label",
            &schema["change-checks"]["$defs"]["ChangeLabel"],
        ),
        ("cost", &schema["run-jobs"]["$defs"]["QueryCost"]),
    ];
    for (key, generated) in objects {
        let (fields, null) = schema_fields(generated);
        assert_eq!(names(key), fields, "docs/contract.md's {key} fields");
        assert_eq!(
            nullable(key),
            null,
            "docs/contract.md's nullable {key} fields"
        );
    }
    let (checked, _) = schema_fields(&schema["change-checks"]["$defs"]["CheckedRun"]);
    let mut run = names("run");
    run.push("jobs".to_owned());
    assert_eq!(
        checked, run,
        "a change-checks run is a run object plus its jobs"
    );
    assert_eq!(
        block.as_object().expect("an object").len(),
        objects.len() + 1,
        "every list the block states is checked"
    );
}

#[test]
fn the_history_reads_amendment_names_the_fields_the_schema_carries() {
    // The amendment states the three answers' shapes for the budget consumers that read
    // them; each list is held to the generated schema, both ways and in order.
    let block: serde_json::Value =
        serde_json::from_str(&amendment_block_declaring("json", "\"commit-facts\""))
            .expect("the history-reads amendment's field block is JSON");
    let schema = onevcs::host_query::host_schema();
    let list = |value: &serde_json::Value| -> Vec<String> {
        value
            .as_array()
            .map(|names| {
                names
                    .iter()
                    .map(|name| name.as_str().expect("a field name").to_owned())
                    .collect()
            })
            .unwrap_or_default()
    };
    let objects = [
        ("artifacts", &schema["artifacts"]),
        ("artifact", &schema["artifacts"]["$defs"]["NamedArtifact"]),
        ("commits", &schema["commits"]),
        ("commit-facts", &schema["commits"]["$defs"]["CommitFacts"]),
        ("merged-change", &schema["merged-change"]),
    ];
    for (key, generated) in objects {
        let (fields, null) = schema_fields(generated);
        assert_eq!(list(&block[key]), fields, "docs/contract.md's {key} fields");
        assert_eq!(
            list(&block["nullable"][key]),
            null,
            "docs/contract.md's nullable {key} fields"
        );
    }
    assert_eq!(
        block.as_object().expect("an object").len(),
        objects.len() + 1,
        "every list the block states is checked"
    );
    assert_eq!(schema["schema_version"], 3);
}

#[test]
fn the_history_reads_amendment_declares_the_operations_and_shapes_they_answer() {
    use onevcs::host_query::*;
    use onevcs::{Result, Sha};
    use std::path::Path;
    let _: fn(&NamedArtifactsRequest) -> HostQueryResult<NamedArtifacts> = named_artifacts;
    let _: fn(&CommitsRequest) -> HostQueryResult<HostCommits> = commits;
    let _: fn(&MergedChangeRequest) -> HostQueryResult<MergedChange> = merged_change;
    type Facts = fn(&Path, Option<&Sha>, &Sha, bool) -> Result<Vec<CommitFacts>>;
    let _: Facts = onevcs::history::commit_facts;
    // The requests are built by a consumer, field by field, as declared.
    let repo: RepositorySlug = "owner/name".parse().expect("a slug");
    let commit: CommitSha = "a".repeat(40).parse().expect("a commit");
    let _ = NamedArtifactsRequest {
        repo: repo.clone(),
        name: String::new(),
        after: None::<PositiveId>,
        if_changed_from: None::<String>,
        max_pages: 1,
    };
    let _ = CommitsRequest {
        repo: repo.clone(),
        branch: String::new(),
        after: Some(commit.clone()),
        since: None::<Timestamp>,
        max_pages: 1,
    };
    let _ = MergedChangeRequest { repo, commit };
    // Each answer's fields, by name and type; `#[non_exhaustive]` is what stops this
    // file building one.
    let _ = |a: NamedArtifact| -> (String, u64, bool, Timestamp, Option<Timestamp>) {
        (a.id, a.size_bytes, a.expired, a.created_at, a.expires_at)
    };
    let _ = |a: NamedArtifact| -> (String, Option<u64>, Option<String>, CommitSha, bool) {
        (
            a.run_id,
            a.run_attempt,
            a.head_branch,
            a.head_sha,
            a.same_repository,
        )
    };
    let _ = |a: NamedArtifacts| {
        let _: (u32, String, String, Vec<NamedArtifact>, bool) = (
            a.schema_version,
            a.repository,
            a.name,
            a.artifacts,
            a.complete,
        );
        let _: (Option<String>, bool, u32, QueryCost) =
            (a.revision, a.newest_page_unchanged, a.charged, a.cost);
    };
    let _ = |c: CommitFacts| -> (
        CommitSha,
        Vec<CommitSha>,
        String,
        String,
        Timestamp,
        Option<String>,
    ) { (c.sha, c.parents, c.summary, c.author, c.committed_at, c.url) };
    let _ = |c: HostCommits| -> (u32, String, String, Vec<CommitFacts>, bool, QueryCost) {
        (
            c.schema_version,
            c.repository,
            c.branch,
            c.commits,
            c.complete,
            c.cost,
        )
    };
    let _ = |m: MergedChange| -> (u32, String, CommitSha, Option<Change>, QueryCost) {
        (m.schema_version, m.repository, m.commit, m.change, m.cost)
    };
    // Every declaration the amendment's block makes, line for line: the closures above
    // hold each field's name and type to the code, and this holds the text to them, so
    // neither can move alone.
    let declarations = amendment_declaring("pub fn named_artifacts(");
    let stated: Vec<&str> = declarations
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("//"))
        .collect();
    assert_eq!(
        stated,
        [
            "pub struct NamedArtifactsRequest { pub repo: RepositorySlug, pub name: String, pub after: Option<PositiveId>, pub if_changed_from: Option<String>, pub max_pages: u32 }",
            "pub struct NamedArtifact {",
            "pub id: String, pub size_bytes: u64, pub expired: bool,",
            "pub created_at: Timestamp, pub expires_at: Option<Timestamp>,",
            "pub run_id: String, pub run_attempt: Option<u64>,",
            "pub head_branch: Option<String>, pub head_sha: CommitSha,",
            "pub same_repository: bool,          // false when the run's head is a fork's",
            "}",
            "pub struct NamedArtifacts { pub schema_version: u32, pub repository: String, pub name: String, pub artifacts: Vec<NamedArtifact>, pub complete: bool,",
            "pub revision: Option<String>, pub newest_page_unchanged: bool, pub charged: u32, pub cost: QueryCost }",
            "pub fn named_artifacts(request: &NamedArtifactsRequest) -> HostQueryResult<NamedArtifacts>;",
            "pub struct CommitsRequest { pub repo: RepositorySlug, pub branch: String, pub after: Option<CommitSha>, pub since: Option<Timestamp>, pub max_pages: u32 }",
            "pub struct CommitFacts { pub sha: CommitSha, pub parents: Vec<CommitSha>, pub summary: String, pub author: String, pub committed_at: Timestamp, pub url: Option<String> }",
            "pub struct HostCommits { pub schema_version: u32, pub repository: String, pub branch: String, pub commits: Vec<CommitFacts>, pub complete: bool, pub cost: QueryCost }",
            "pub fn commits(request: &CommitsRequest) -> HostQueryResult<HostCommits>;",
            "pub struct MergedChangeRequest { pub repo: RepositorySlug, pub commit: CommitSha }",
            "pub struct MergedChange { pub schema_version: u32, pub repository: String, pub commit: CommitSha, pub change: Option<Change>, pub cost: QueryCost }",
            "pub fn merged_change(request: &MergedChangeRequest) -> HostQueryResult<MergedChange>;",
            "pub fn commit_facts(repo: &Path, from: Option<&Sha>, to: &Sha, first_parent: bool) -> Result<Vec<CommitFacts>>;",
        ],
        "the history-reads amendment's declarations"
    );
    let rustdoc =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/history.rs"))
            .expect("the history module's source");
    assert!(
        rustdoc.contains("pub fn commit_facts(repo: &Path, from: Option<&Sha>, to: &Sha, first_parent: bool) -> Result<Vec<CommitFacts>>;"),
        "the history module's rustdoc restates commit_facts as the amendment declares it"
    );
}

#[test]
fn the_readme_spells_the_host_queries_as_the_amendment_does() {
    // The README's tour of `onevcs host` restates the amendment's command lines, its
    // token order and permissions, its replay seam and its exit statuses. The
    // amendment's usage block is held to the parser by `documented_commands`; this
    // holds the README's copy to the amendment. The README leaves out `[--json]`,
    // which changes nothing, and wraps its prose, so both are compared folded.
    let fold = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let readme = repo_file("README.md");
    let lines = |usage: &str| -> Vec<String> {
        usage
            .lines()
            .map(|line| fold(&line.replace(" [--json]", "")))
            .filter(|line| !line.is_empty())
            .collect()
    };
    let usage_of = |doc: &str, whose: &str| -> String {
        usage_in(doc)
            .into_iter()
            .find(|block| block.contains("onevcs host release-changes"))
            .unwrap_or_else(|| panic!("{whose} spells the host queries' usage"))
    };
    assert_eq!(
        lines(&usage_of(&readme, "the README")),
        lines(&usage_of(&regions().0, "the amendment")),
        "README.md and docs/contract.md spell the host queries differently"
    );
    let (readme, amendment) = (fold(&readme), fold(&regions().0));
    for stated in [
        "The token is `GITHUB_TOKEN`, else `GH_TOKEN`",
        "`actions: read`, `contents: read`",
        "`pull-requests: read`",
        "`ONEVCS_GH`",
        "gh api --include",
    ] {
        assert!(
            readme.contains(stated) && amendment.contains(stated),
            "README.md and docs/contract.md must both state {stated:?} about the host queries"
        );
    }
    assert!(
        amendment.contains("**Exit status.** `0` answered. `2` an invalid invocation")
            && amendment.contains("`1` everything else, with one line on stderr naming the reason and the API path")
            && readme.contains("Exit `0` is an answer, `2` an invalid invocation, and `1` anything else, with one line on stderr naming the reason and the API path"),
        "README.md and docs/contract.md disagree about what the host queries exit with"
    );
    // A failure's stdout object, spelled once in each and the same in both.
    let failure = r#"On exit 1 stdout carries one JSON object, `{"reason": "<reason>", "cost": {"graphql_points": N, "rest_requests": N, "requests": [...]}}`"#;
    assert!(
        readme.contains(failure) && amendment.contains(failure),
        "README.md and docs/contract.md must both state a failed host query's stdout: {failure}"
    );
    let error = "HostQueryError { pub reason: String, pub cost: QueryCost }";
    assert!(
        readme.contains(error) && amendment.contains(error),
        "README.md and docs/contract.md must both state {error:?}"
    );
}

#[test]
fn the_host_query_amendment_declares_the_operations_the_verbs_render() {
    use onevcs::host_query::*;
    let _: fn(&ReleaseChangesRequest) -> HostQueryResult<ReleaseChanges> = release_changes;
    let _: fn(&ChangeChecksRequest) -> HostQueryResult<ChangeChecks> = change_checks;
    let _: fn(&CommitRunsRequest) -> HostQueryResult<CommitRuns> = commit_runs;
    let _: fn(&RunJobsRequest) -> HostQueryResult<RunJobs> = run_jobs;
    let _: fn() -> serde_json::Value = host_schema;
    let _: u32 = HOST_QUERY_SCHEMA_VERSION;
    // The error's two declared fields, by name and type; `#[non_exhaustive]` is what
    // stops this file building one, which the declaration above states.
    let _: fn(HostQueryError) -> (String, QueryCost) = |error| (error.reason, error.cost);
    let _: fn(&HostQueryError) -> String = ToString::to_string;
    let declarations = amendment_declaring("pub fn release_changes(");
    for declared in [
        "pub const HOST_QUERY_SCHEMA_VERSION: u32 = 1;",
        "pub fn release_changes(request: &ReleaseChangesRequest) -> HostQueryResult<ReleaseChanges>;",
        "pub fn change_checks(request: &ChangeChecksRequest) -> HostQueryResult<ChangeChecks>;",
        "pub fn commit_runs(request: &CommitRunsRequest) -> HostQueryResult<CommitRuns>;",
        "pub fn run_jobs(request: &RunJobsRequest) -> HostQueryResult<RunJobs>;",
        "pub fn host_schema() -> serde_json::Value;",
        "pub type HostQueryResult<T> = std::result::Result<T, HostQueryError>;",
        "#[derive(Debug, Clone, PartialEq, Eq)]\n#[non_exhaustive]\n\
         pub struct HostQueryError { pub reason: String, pub cost: QueryCost }",
    ] {
        assert!(
            declarations.contains(declared),
            "the host-query amendment no longer declares: {declared}"
        );
    }
    assert_eq!(HOST_QUERY_SCHEMA_VERSION, 1);
    assert_eq!(host_schema()["schema_version"], 3);
}

#[test]
fn the_amendment_declares_the_operations_the_command_line_renders() {
    let declarations = amendment_declaring("pub fn repositories");
    for declared in [
        "pub fn register_checkout(path: &Path, origin: Option<&Url>) -> Result<Registration>;",
        "pub fn repositories(providers: &Providers<'_>, audit: GateAudit)",
        "pub enum GateAudit { Skipped, Asked }",
        "-> Result<Vec<RegisteredRepository>>;",
        "pub fn resolve_repository(providers: &Providers<'_>, repo: &str) \
         -> Result<ResolvedRepository>;",
        "pub fn publish_branch(providers: &Providers<'_>, request: &BranchPublishRequest)",
        "-> Result<PublishOutcome>;",
        "pub fn recover(providers: &Providers<'_>, request: &RecoverRequest) \
         -> Result<PublishOutcome>;",
        "pub fn work_status(providers: &Providers<'_>, reference: &str) -> Result<StatusReport>;",
        "pub fn import_branch(request: &ImportRequest) -> Result<Imported>;",
        "pub fn integrate(request: &IntegrateRequest) -> Result<Integration>;",
        "pub fn sync(branch: Option<&str>) -> Result<Synced>;",
        "pub fn sweep(sweeping: Sweeping, min_age: Duration) -> Result<SweepReport>;",
        "pub enum Sweeping { Rehearse, Reclaim }",
        "pub struct IntegrateRequest { pub branches: Vec<String>, pub push: BasePush }",
        "pub enum BasePush { Push, Keep }",
        "pub enum TrailerPrefixSource { RulesFile, BuiltIn }",
        "pub fn read_artifact(id: &ArtifactId) -> Result<String>;",
        "pub fn rules_check(repo: &str) -> Result<RulesCheck>;",
        "impl EventLines {",
        "pub fn open(session: &SessionToken, filter: Option<EventFilter>) -> Result<Self>;",
        "pub fn read(&mut self) -> Result<Vec<EventLine>>;",
        "pub fn session(&self) -> &SessionToken;",
        "pub struct EventLine { pub text: String, pub envelope: Option<Envelope> }",
    ] {
        assert!(
            declarations.contains(declared),
            "the amendment no longer declares: {declared}"
        );
    }
}

#[test]
fn the_amendment_declares_the_registered_identity_read() {
    // The signature is fixed for this plan: a sibling repository's relink replaces a
    // subprocess with exactly this call, so a rename or a retype here is a break in
    // another repository rather than a detail of this one.
    let read: fn() -> onevcs::Result<Vec<String>> = onevcs::registered_identities;
    let _ = read;

    let declarations = amendment_declaring("pub fn registered_identities");
    assert!(
        declarations.contains("pub fn registered_identities() -> Result<Vec<String>>;"),
        "the amendment no longer declares the read: {declarations}"
    );
}

#[test]
fn the_amendment_declares_the_history_module_a_consumer_is_written_against() {
    // The signatures are fixed for `llmlint-test-package`, which is written against
    // exactly these: a rename or a retype here is a break in another repository.
    use onevcs::history::{self, Change, Commit, Snapshot};
    use onevcs::{Result, Sha};
    use std::path::{Path, PathBuf};

    let _: fn(&Path, &str) -> Result<Option<Commit>> = history::commit;
    let _: fn(&Path, &Sha, &Sha) -> Result<bool> = history::is_ancestor;
    let _: fn(&Path) -> Result<bool> = history::is_shallow;
    let _: fn(&Path, Option<&Sha>, &Sha) -> Result<Vec<Change>> = history::changes;
    let _: fn(&Path, Option<&Sha>, &Sha) -> Result<Vec<u8>> = history::patch;
    type Log = fn(&Path, Option<&Sha>, &Sha, bool) -> Result<Vec<Commit>>;
    let _: Log = history::log;
    let _: fn(&Path, Option<&Sha>) -> Result<Snapshot> = Snapshot::open;
    let _: fn(&Snapshot) -> &Path = Snapshot::path;
    let _: fn(&mut Snapshot, &str) -> Result<Sha> = Snapshot::record;
    let _: fn(&mut Snapshot, &Sha, &[PathBuf]) -> Result<()> = Snapshot::restore_paths;
    let _: fn(Snapshot) -> Result<()> = Snapshot::close;
    let commit = |c: Commit| -> (Sha, Vec<Sha>, String) { (c.id, c.parents, c.summary) };
    let _ = commit;
    let change = |c: Change| -> Vec<PathBuf> {
        match c {
            Change::Added { path }
            | Change::Deleted { path }
            | Change::Modified { path }
            | Change::TypeChanged { path } => vec![path],
            Change::Renamed { from, to } => vec![from, to],
        }
    };
    let _ = change;

    let declarations = amendment_declaring("pub mod history");
    // The module's rustdoc restates the same surface for a reader of the crate's
    // docs, and is held to the amendment here so the two cannot drift.
    let rustdoc =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/history.rs"))
            .expect("the history module's source");
    for declared in [
        "pub fn commit(repo: &Path, rev: &str) -> Result<Option<Commit>>;",
        "pub fn is_ancestor(repo: &Path, ancestor: &Sha, descendant: &Sha) -> Result<bool>;",
        "pub fn is_shallow(repo: &Path) -> Result<bool>;",
        "pub fn changes(repo: &Path, from: Option<&Sha>, to: &Sha) -> Result<Vec<Change>>;",
        "pub fn patch(repo: &Path, from: Option<&Sha>, to: &Sha) -> Result<Vec<u8>>;",
        "pub fn log(repo: &Path, from: Option<&Sha>, to: &Sha, first_parent: bool) -> Result<Vec<Commit>>;",
        "pub fn open(repo: &Path, at: Option<&Sha>) -> Result<Snapshot>;",
        "pub fn path(&self) -> &Path;",
        "pub fn record(&mut self, message: &str) -> Result<Sha>;",
        "pub fn restore_paths(&mut self, source: &Sha, paths: &[PathBuf]) -> Result<()>;",
        "pub fn close(self) -> Result<()>;",
        "Renamed { from: PathBuf, to: PathBuf },",
        "TypeChanged { path: PathBuf },",
        "Added { path: PathBuf },",
        "Deleted { path: PathBuf },",
        "Modified { path: PathBuf },",
        "pub struct Commit {",
        "pub id: Sha,",
        "pub parents: Vec<Sha>,",
        "pub summary: String,",
        "pub enum Change {",
        "pub struct Snapshot { /* private */ }",
    ] {
        assert!(
            declarations.contains(declared),
            "the history amendment no longer declares {declared:?}: {declarations}"
        );
        assert!(
            rustdoc.contains(declared),
            "the history module's rustdoc no longer states {declared:?}"
        );
    }
}

#[test]
fn the_amendment_declares_the_checkout_state_read_beside_the_history_module() {
    // The history provider `onebudgetspec` reaches git through is written against these.
    use onevcs::history::{self, CheckoutState, HeadRef};
    use onevcs::{Result, Sha};
    use std::path::Path;

    let _: fn(&Path) -> Result<CheckoutState> = history::checkout_state;
    let state = |s: CheckoutState| -> (Option<String>, Sha, HeadRef, bool) {
        (s.identity, s.head, s.head_ref, s.clean)
    };
    let _ = state;
    let head_ref = |h: HeadRef| -> Option<String> {
        match h {
            HeadRef::Branch(name) => Some(name),
            HeadRef::Detached => None,
        }
    };
    let _ = head_ref;

    let declarations = amendment_declaring("pub fn checkout_state");
    let rustdoc =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/history.rs"))
            .expect("the history module's source");
    for declared in [
        "pub fn checkout_state(repo: &Path) -> Result<CheckoutState>;",
        "pub enum HeadRef { Branch(String), Detached }",
        "pub struct CheckoutState {",
        "pub identity: Option<String>,",
        "pub head: Sha,",
        "pub head_ref: HeadRef,",
        "pub clean: bool,",
    ] {
        assert!(
            declarations.contains(declared),
            "the checkout-state amendment no longer declares {declared:?}: {declarations}"
        );
        assert!(
            rustdoc.contains(declared),
            "the history module's rustdoc no longer states {declared:?}"
        );
    }
}

#[test]
fn the_history_section_declares_the_working_tree_reads_and_change_request_history() {
    // The surface a consumer that reaches git only through onevcs is written against.
    use onevcs::history::{
        self, ChangeFetch, ChangeNumber, FetchedChange, WorktreeFile, WorktreeFileKind,
    };
    use onevcs::{Result, Sha};
    use std::num::NonZeroU64;
    use std::path::{Path, PathBuf};

    let _: fn(&Path) -> Result<Option<PathBuf>> = history::worktree_root;
    let _: fn(&Path) -> Result<Vec<WorktreeFile>> = history::worktree_files;
    let _: fn(&Path) -> Result<Option<String>> = history::shallow_remedy;
    let _: fn(&Path, ChangeNumber) -> Result<Option<Sha>> = history::change_head;
    type Fetch = fn(&Path, &[ChangeNumber]) -> Result<Vec<FetchedChange>>;
    let _: Fetch = history::fetch_changes;
    let file = |f: WorktreeFile| -> (PathBuf, WorktreeFileKind) { (f.path, f.kind) };
    let _ = file;
    let kind = |k: WorktreeFileKind| match k {
        WorktreeFileKind::File | WorktreeFileKind::Symlink => (),
    };
    let _ = kind;
    let number = |n: ChangeNumber| -> NonZeroU64 { n.0 };
    let _ = number;
    let fetched = |f: FetchedChange| -> (ChangeNumber, ChangeFetch) { (f.change, f.outcome) };
    let _ = fetched;
    let outcome = |o: ChangeFetch| -> Option<String> {
        match o {
            ChangeFetch::Available { head } => Some(head.0),
            ChangeFetch::UnsupportedHost { identity } => Some(identity),
            ChangeFetch::Denied { detail } | ChangeFetch::Unreachable { detail } => Some(detail),
            ChangeFetch::NoOrigin | ChangeFetch::NotOnHost => None,
            _ => None,
        }
    };
    let _ = outcome;

    // The trait implementations `docs/inferred-surface.md` promises a caller, and that a
    // caller can build each struct: none of them is `#[non_exhaustive]`.
    fn keyed<T: std::fmt::Debug + Clone + Ord + std::hash::Hash>() {}
    fn copied<T: Copy>() {}
    fn compared<T: std::fmt::Debug + Clone + Eq>() {}
    keyed::<ChangeNumber>();
    keyed::<WorktreeFile>();
    keyed::<WorktreeFileKind>();
    copied::<ChangeNumber>();
    copied::<WorktreeFileKind>();
    compared::<FetchedChange>();
    compared::<ChangeFetch>();
    let _ = WorktreeFile {
        path: PathBuf::new(),
        kind: WorktreeFileKind::File,
    };
    let _ = FetchedChange {
        change: ChangeNumber(NonZeroU64::MIN),
        outcome: ChangeFetch::NoOrigin,
    };

    let declarations = amendment_declaring("pub mod history");
    let rustdoc =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/history.rs"))
            .expect("the history module's source");
    for declared in [
        "pub fn worktree_root(start: &Path) -> Result<Option<PathBuf>>;",
        "pub struct WorktreeFile {",
        "pub path: PathBuf,          // relative to the root, `/`-separated as git spells it",
        "pub kind: WorktreeFileKind,",
        "pub enum WorktreeFileKind { File, Symlink }",
        "pub fn worktree_files(repo: &Path) -> Result<Vec<WorktreeFile>>;",
        "pub fn shallow_remedy(repo: &Path) -> Result<Option<String>>;",
        "pub struct ChangeNumber(pub NonZeroU64);",
        "pub fn change_head(repo: &Path, change: ChangeNumber) -> Result<Option<Sha>>;",
        "pub fn fetch_changes(repo: &Path, changes: &[ChangeNumber]) -> Result<Vec<FetchedChange>>;",
        "pub struct FetchedChange { pub change: ChangeNumber, pub outcome: ChangeFetch }",
        "#[non_exhaustive]",
        "pub enum ChangeFetch {",
        "Available { head: Sha },",
        "NoOrigin,",
        "UnsupportedHost { identity: String },",
        "NotOnHost,",
        "Denied { detail: String },",
        "Unreachable { detail: String },",
    ] {
        assert!(
            declarations.contains(declared),
            "the history section no longer declares {declared:?}: {declarations}"
        );
        assert!(
            rustdoc.contains(declared),
            "the history module's rustdoc no longer states {declared:?}"
        );
    }
    // The namespace the fetch writes and the host it supports are the contract's to
    // state, since no caller names either.
    let section = &regions().0;
    for stated in [
        "refs/onevcs/changes/<N>/head",
        "GitHub is the one host it fetches change requests from",
    ] {
        assert!(
            section.contains(stated),
            "the contract no longer states {stated:?}"
        );
    }
}

/// The envelope fixture as a value, with the labels the contract stamps on it.
fn envelope(source: &str, kind: &str) -> Envelope {
    serde_json::from_value(envelope_fixture(source, kind)).expect("the fixture deserializes")
}

/// The envelope fixture with none of its labels, which is what a producer that
/// knew nothing about the run around it stamps.
fn unlabelled(source: &str, kind: &str) -> Envelope {
    Envelope {
        labels: Labels::default(),
        ..envelope(source, kind)
    }
}

#[test]
fn the_event_vocabulary_is_this_crates_own_over_the_buss_open_source() {
    // The amendment says whose the words are, because that is the thing a reader of
    // it has to know before anything else: the *shape* is the bus's and the words
    // are declared here.
    let contract = contract();
    for stated in [
        "### The envelope's shape is `onemessagebus`'s, and the words in it are this crate's",
        "crates/onevcs/src/vocabulary.rs",
        "`Source` is the bus core's **open** newtype",
    ] {
        assert!(
            contract.contains(stated),
            "the contract no longer states: {stated}"
        );
    }

    // The word this crate stamps, which a consumer merging several producers selects
    // it by. One place, and it is the word every envelope this crate writes carries.
    assert_eq!(SOURCE_WORD, "vcs");
    assert_eq!(
        Source::from(SOURCE_WORD),
        envelope("vcs", "session-opened").source
    );

    // The six reserved label keys, in the order the wire lists them, and what each
    // admits — which is what a command line typing `--label round=2` reads, and what
    // no Rust type can tell it.
    assert_eq!(
        RESERVED_LABELS
            .iter()
            .map(|reserved| (reserved.key, reserved.admits))
            .collect::<Vec<_>>(),
        vec![
            ("run_id", Admits::Text),
            ("round", Admits::Integer),
            ("node", Admits::Text),
            ("step", Admits::Text),
            ("member", Admits::Text),
            ("persona", Admits::Text),
            ("significance", Admits::Text),
        ]
    );
    assert_eq!(
        DIMENSIONS
            .iter()
            .map(|reserved| (reserved.key, reserved.admits))
            .collect::<Vec<_>>(),
        vec![("phase", Admits::Word)]
    );

    // And the source is open, which is the one behaviour the move changed. A word the
    // closed enum refused is now a matcher this crate parses, admits, and answers
    // nothing for — because it has no envelope of that source and never will.
    let billing = EventFilter::parse(r#"{"include": [{"source": "billing"}]}"#)
        .expect("a source word this crate does not produce is a filter, not a refusal");
    assert_eq!(
        billing.include[0].source,
        Some(Source::from("billing")),
        "the matcher no longer carries the word it was given"
    );
    for kind in ["session-opened", "change-opened", "push"] {
        assert!(
            !billing.matches(&envelope("vcs", kind)),
            "a filter for another producer's source admitted a {kind} of this one's"
        );
    }
    // The same word in `exclude` rejects nothing, so the filter is everything this
    // crate wrote — which is the other half of "matches no envelope of ours".
    let excluding = EventFilter::parse(r#"{"exclude": [{"source": "billing"}]}"#)
        .expect("the same word excludes as well as includes");
    for kind in ["session-opened", "change-opened", "push"] {
        assert!(
            excluding.matches(&envelope("vcs", kind)),
            "excluding another producer's source dropped a {kind} of this one's"
        );
    }
}

#[test]
fn the_amendment_declares_the_filter_a_stream_is_read_through() {
    // Reconciled the way the three amendments above are: every field is named where
    // the type is built, and the amendment is held to declaring it. What is worth
    // gating beyond that is the *grammar* — it is shared with two other repositories
    // and fixed across them, so the fixture the amendment spells is parsed here and
    // asked what it admits, rather than described.
    let filter = EventFilter {
        include: vec![EventMatcher {
            source: Some(Source::from(SOURCE_WORD)),
            kind: Some("change-*".to_owned()),
            fields: MatchFields {
                significance: None,
                phase: Some(Phase::Review),
                run_id: Some("R".to_owned()),
                node: Some("service".to_owned()),
                step: Some("implement".to_owned()),
                member: Some("worker".to_owned()),
                persona: Some("engineer".to_owned()),
            },
        }],
        exclude: vec![EventMatcher {
            kind: Some("lock-wait".to_owned()),
            ..EventMatcher::default()
        }],
    };
    assert!(filter.matches(&envelope("vcs", "change-check")));

    let grammar = amendment_yaml_spelling("exclude:");
    let parsed = EventFilter::parse(&grammar).expect("the grammar fixture must parse");
    assert_eq!(
        parsed,
        EventFilter {
            include: vec![EventMatcher {
                source: Some(Source::from(SOURCE_WORD)),
                kind: Some("gate-*".to_owned()),
                ..EventMatcher::default()
            }],
            exclude: vec![EventMatcher {
                kind: Some("lock-wait".to_owned()),
                ..EventMatcher::default()
            }],
        },
        "the filter and the grammar the amendment spells disagree"
    );
    // And it means what the amendment says it means. The grammar is the *three*
    // repositories' and its example names `gate-*`, which this crate retired with the
    // rules gate — so no envelope this build can construct carries a kind that glob
    // admits, and the semantics are shown on a matcher of the same shape over kinds
    // it does have. Whether `gate-*` still names something is the other producers'
    // question; that the fixture parses to exactly this filter is asserted above, and
    // that is the half this repository owns.
    let same_shape = EventFilter {
        include: vec![EventMatcher {
            source: Some(Source::from(SOURCE_WORD)),
            kind: Some("change-*".to_owned()),
            ..EventMatcher::default()
        }],
        exclude: parsed.exclude.clone(),
    };
    assert!(same_shape.matches(&envelope("vcs", "change-opened")));
    assert!(same_shape.matches(&envelope("vcs", "change-check")));
    assert!(!same_shape.matches(&envelope("vcs", "push")));
    assert!(!same_shape.matches(&envelope("agentgraph", "change-check")));
    // The excluded kind is rejected however it was included, which is the grammar's
    // own rule and is read off the fixture rather than restated.
    assert!(!parsed.matches(&envelope("vcs", "lock-wait")));
    assert!(!EventFilter {
        include: Vec::new(),
        exclude: parsed.exclude.clone(),
    }
    .matches(&envelope("vcs", "lock-wait")));

    let declarations = amendment_declaring("pub struct EventFilter");
    for declared in [
        "pub fn open_filtered(session: &SessionToken, filter: EventFilter) -> Result<Self>;",
        "pub struct EventFilter { pub include: Vec<EventMatcher>, pub exclude: Vec<EventMatcher> }",
        "pub type EventFilter = onemessagebus::Filter<VcsEvents>;",
        "pub type EventMatcher = onemessagebus::Matcher<VcsEvents>;",
        "pub struct EventMatcher { pub source: Option<Source>, pub kind: Option<String>,",
        "pub fields: MatchFields }",
        "pub struct MatchFields { pub significance: Option<Significance>, pub phase: Option<Phase>, pub run_id: Option<String>,",
        "pub node: Option<String>, pub step: Option<String>,",
        "pub member: Option<String>, pub persona: Option<String> }",
        "pub fn parse(spec: &str) -> Result<Self, FilterError>;",
        "pub fn matches(&self, envelope: &Envelope) -> bool;",
    ] {
        assert!(
            declarations.contains(declared),
            "the amendment no longer declares: {declared}"
        );
    }

    // The command takes the same filter, so the flag the amendment spells is a flag
    // the parser has — the approved usage block above the rule spells no `--filter`,
    // and this is what stands in its place.
    let mut flags = BTreeSet::new();
    collect_long_flags(
        Cli::command()
            .get_subcommands()
            .find(|command| command.get_name() == "events")
            .expect("the parser has an events command"),
        &mut flags,
    );
    assert!(
        flags.contains("filter"),
        "`onevcs events` takes no --filter: {flags:?}"
    );
    assert!(
        regions().0.contains("[--filter SPEC]"),
        "the amendment no longer spells the command's filter argument"
    );
}

#[test]
fn the_amendment_declares_the_phase_surface_and_the_retry_link() {
    let declarations = amendment_declaring("pub enum Phase");
    for declared in [
        "pub enum Phase { Development, Integrate, Review, Release }",
        "pub fn as_str(self) -> &'static str;",
        "pub fn every() -> [Phase; 4];",
        "pub trait PhaseOf {",
        "fn of(kind: EventKind) -> Option<Phase>;",
        "impl PhaseOf for Phase {}",
        "pub dimensions: Dimensions",
        "pub fields: MatchFields",
        "pub phase: Option<Phase>",
        "pub retried_by: Option<SessionToken>",
    ] {
        assert!(
            declarations.contains(declared),
            "the amendment no longer declares: {declared}"
        );
    }
    // The words the phases travel as, held to the amendment's own spelling of them
    // rather than to a second list here: they are a wire vocabulary shared with two
    // other repositories, and a rename would be one of them ceasing to share it.
    for phase in Phase::every() {
        assert_eq!(phase.as_str(), phase_name(phase));
        assert!(
            declarations.contains(phase.as_str()),
            "the amendment does not spell {phase}"
        );
    }
    assert_eq!(
        serde_json::from_value::<Phase>(json!("review")).expect("a phase reads"),
        Phase::Review
    );
    assert!(
        serde_json::from_value::<Phase>(json!("shipping")).is_err(),
        "a phase this contract does not name must be refused"
    );
}

#[test]
fn every_matcher_field_the_type_has_is_one_a_refusal_names_and_the_parser_takes() {
    // One vocabulary stated three times — the type's fields, the fields the parser
    // accepts, and the list a refusal offers whoever mistyped one — and nothing but
    // this holds them together. A field the type gains and the parser does not is a
    // filter silently narrower than its author wrote; one the refusal omits sends an
    // operator looking for a field that is right there.
    //
    // The literal is exhaustive on purpose: a field added to `EventMatcher` fails to
    // compile here rather than passing a gate that never looked at it.
    let every_field = EventMatcher {
        source: Some(Source::from(SOURCE_WORD)),
        kind: Some("push".to_owned()),
        fields: MatchFields {
            significance: Some(onevcs::Significance::Progress),
            phase: Some(Phase::Development),
            run_id: Some("R".to_owned()),
            node: Some("service".to_owned()),
            step: Some("implement".to_owned()),
            member: Some("worker".to_owned()),
            persona: Some("engineer".to_owned()),
        },
    };
    let Value::Object(written) = serde_json::to_value(&every_field).expect("a matcher serializes")
    else {
        panic!("a matcher is written as a mapping of its fields");
    };
    let has: BTreeSet<&str> = written.keys().map(String::as_str).collect();

    // The list the refusal names, read out of the refusal rather than repeated here: a
    // matcher naming nothing is told every field it could have named.
    let refused = EventFilter::parse("include: [{}]")
        .expect_err("a matcher naming no field is refused")
        .to_string();
    let listed = refused
        .split_once("at least one of ")
        .unwrap_or_else(|| panic!("the refusal names no field list: {refused}"))
        .1;
    let names: BTreeSet<&str> = backticked(listed);
    assert_eq!(
        names, has,
        "the fields a refusal names and the fields a matcher has disagree: {refused}"
    );
    // …and a field it does not have is told the ones beside `source` and `kind`.
    let mistyped = EventFilter::parse("include: [{kinds: push}]")
        .expect_err("a matcher field the grammar does not have is refused")
        .to_string();
    assert!(mistyped.contains("`kinds`"), "{mistyped}");
    let offered = backticked(
        mistyped
            .split_once("expected one of ")
            .unwrap_or_else(|| panic!("the refusal names no field list: {mistyped}"))
            .1,
    );
    assert_eq!(
        offered,
        has.iter()
            .copied()
            .filter(|field| !matches!(*field, "source" | "kind"))
            .collect(),
        "the fields a refusal offers and the fields a matcher has disagree: {mistyped}"
    );

    // And every one of them is a field the parser takes, so what the refusal offers
    // is the accepted vocabulary rather than a list standing beside it.
    for field in has {
        // Two fields are matched by exact equality against a closed vocabulary, and
        // serde's own refusal is what names it — so each is given a value it has
        // rather than the free-form text every other field takes.
        let value = match field {
            "source" => "vcs",
            "phase" => "review",
            "significance" => "progress",
            _ => "anything",
        };
        let spec = format!("include: [{{{field}: {value}}}]");
        EventFilter::parse(&spec)
            .unwrap_or_else(|refusal| panic!("the parser takes no {field}: {refusal}"));
    }
}

/// Every `` `word` `` a refusal spells, in the order it spells them.
fn backticked(text: &str) -> BTreeSet<&str> {
    text.split('`').skip(1).step_by(2).collect()
}

#[test]
fn the_wire_spelling_of_every_kind_is_the_one_a_filter_matches() {
    // A filter's `kind` is matched against a spelling the type answers directly,
    // never against a serialization — so nothing but this holds it to the one the
    // envelope travels as. Every kind, because a kind spelled two ways is a filter
    // that silently admits nothing for exactly one of them.
    for kind in all_event_kinds() {
        let spelled = kind_name(kind);
        // What a stream is written with is this spelling too, and what it is read back
        // as is the same kind.
        assert_eq!(Kind::from(kind).as_str(), spelled);
        let filter = EventFilter {
            include: vec![EventMatcher {
                kind: Some(spelled.clone()),
                ..EventMatcher::default()
            }],
            exclude: Vec::new(),
        };
        assert!(
            filter.matches(&envelope("vcs", &spelled)),
            "a filter naming {spelled} does not admit an event of that kind"
        );
        for other in all_event_kinds().into_iter().filter(|other| *other != kind) {
            assert!(
                !filter.matches(&envelope("vcs", &kind_name(other))),
                "a filter naming {spelled} also admits {}",
                kind_name(other)
            );
        }
    }
}

#[test]
fn an_envelope_passes_a_filter_by_the_grammar_the_amendment_spells() {
    // The four rules the grammar fixes, each on the documented envelope: include is
    // any-of, an absent include is everything, exclude wins, and the fields of one
    // matcher conjoin.
    let any_of = EventFilter::parse("include: [{kind: session-opened}, {kind: session-closed}]")
        .expect("a filter of two matchers");
    assert!(any_of.matches(&envelope("vcs", "session-opened")));
    assert!(any_of.matches(&envelope("vcs", "session-closed")));
    assert!(!any_of.matches(&envelope("vcs", "fetch")));

    let everything =
        EventFilter::parse("exclude: [{kind: fetch}]").expect("an exclude-only filter");
    assert!(everything.matches(&envelope("pipeline", "session-opened")));
    assert!(!everything.matches(&envelope("vcs", "fetch")));
    // An empty include is the same statement as an absent one.
    assert!(EventFilter::parse("include: []\nexclude: []")
        .expect("an empty filter")
        .matches(&envelope("vcs", "fetch")));
    assert!(EventFilter::default().matches(&envelope("vcs", "fetch")));

    let both =
        EventFilter::parse("include: [{kind: \"change-*\"}]\nexclude: [{kind: change-check}]")
            .expect("a filter that narrows what it includes");
    assert!(both.matches(&envelope("vcs", "change-opened")));
    assert!(both.matches(&envelope("vcs", "change-merged")));
    assert!(
        !both.matches(&envelope("vcs", "change-check")),
        "exclude wins over include"
    );

    // Every field a matcher sets must match, and a label the producer did not stamp
    // is a miss rather than a wildcard.
    let conjoined = EventFilter::parse("include: [{source: vcs, node: service, step: implement}]")
        .expect("a matcher of three fields");
    assert!(conjoined.matches(&envelope("vcs", "push")));
    assert!(!conjoined.matches(&envelope("agentgraph", "push")));
    assert!(!conjoined.matches(&unlabelled("vcs", "push")));
    for (spec, admitted) in [
        ("include: [{run_id: R}]", true),
        ("include: [{run_id: other}]", false),
        ("include: [{member: worker}]", true),
        ("include: [{persona: engineer}]", true),
        ("include: [{persona: reviewer}]", false),
    ] {
        assert_eq!(
            EventFilter::parse(spec)
                .expect("a label matcher")
                .matches(&envelope("vcs", "push")),
            admitted,
            "{spec} disagrees with the labels the envelope fixture carries"
        );
    }
}

#[test]
fn a_filter_spec_the_grammar_does_not_name_is_refused_where_it_is_read() {
    // Read leniently, each of these means everything or nothing — and a consumer
    // acts on either without ever being told it asked for something else. The same
    // posture the rules loader takes to a bound it cannot read.
    // Each refusal is `onemessagebus`'s, and each names what was wrong: the field, the
    // value, or the line and column of the node that held it.
    let cases = [
        // A matcher field nobody declared, which is usually a typo for one that matters.
        ("include: [{kind: fetch}, {kinds: push}]", "`kinds`"),
        ("exclude: [{payload: {}}]", "`payload`"),
        // The label the envelope has and the grammar deliberately does not.
        ("include: [{round: 2}]", "`round`"),
        // A matcher that is not a mapping of fields.
        (
            "include: [fetch]",
            "expected mapping start at line 1, column 11",
        ),
        (
            "exclude: [[{kind: fetch}]]",
            "expected mapping start at line 1, column 11",
        ),
        // A field compared as a string, given something that is not one.
        ("include: [{kind: 7}]", "kind: invalid type"),
        ("exclude: [{node: [service]}]", "expected a string"),
        // A list that is not one.
        (
            "include: {kind: fetch}",
            "expected sequence start at line 1, column 10",
        ),
        // A matcher that would match everything, and one that could match nothing.
        ("include: [{}]", "naming no field"),
        ("include: [{kind: \"\"}]", "`kind` is empty"),
        // A document that is not a filter at all, and one naming neither list.
        (
            "- {kind: fetch}",
            "expected mapping start at line 1, column 1",
        ),
        ("includes: [{kind: fetch}]", "`includes`"),
    ];
    for (spec, named) in cases {
        let refused = EventFilter::parse(spec)
            .expect_err(&format!("this must be refused:\n{spec}"))
            .to_string();
        assert!(
            refused.contains(named),
            "the refusal of {spec:?} does not name {named}: {refused}"
        );
    }

    // Deliberately not among them: a source word this producer does not write.
    // `Source` is the bus core's open word, so a consumer that merges several
    // producers hands one filter to each and each answers for its own envelopes —
    // `the_event_vocabulary_is_this_crates_own_over_the_buss_open_source` is where
    // that is held, and `tests/e2e/filter.rs` drives it through the binary.
    assert_eq!(
        EventFilter::parse("include: [{source: onevcs}]")
            .expect("a source word this producer does not write is a filter, not a refusal")
            .include[0]
            .source,
        Some(Source::from("onevcs"))
    );

    // And the same document, refused the same way where a consumer embeds it in a
    // configuration of its own rather than handing over the text.
    let embedded = serde_json::from_value::<EventFilter>(json!({"include": [{"kinds": "push"}]}))
        .expect_err("a filter is refused wherever it is deserialized")
        .to_string();
    assert!(embedded.contains("`kinds`"), "{embedded}");

    // The one spec 0.23.0 refused and `onemessagebus` 0.4.0 reads: a list named with
    // no value, which the bus reads as the empty list — so a filter that only says
    // `exclude:` admits everything. Recorded as a departure in the adoption
    // amendment, and asserted as it stands so this fails when the bus refuses it.
    assert_eq!(
        EventFilter::parse("exclude:").expect("0.4.0 reads an empty list here"),
        EventFilter::default()
    );
}

#[test]
fn a_filter_round_trips_through_the_grammar_and_writes_only_what_was_set() {
    // A filter is a value a consumer stores, ships, and reads back — `onepipeline`
    // carries one through a configuration of its own — so what this crate writes has
    // to be exactly what it reads. The fixture is the one the amendment spells,
    // extracted rather than repeated, which is the same reconciliation the rules
    // file gets.
    let fixture = amendment_yaml_spelling("exclude:");
    let filter = EventFilter::parse(&fixture).expect("the grammar fixture parses");

    let expected: serde_json::Value = yaml(&fixture).expect("the fixture is YAML");
    let round_tripped = serde_json::to_value(&filter).expect("a filter serializes back to YAML");
    assert_eq!(
        round_tripped, expected,
        "the filter lost or added a field on its way back to the grammar"
    );
    assert_eq!(
        serde_json::from_value::<EventFilter>(round_tripped).expect("and reads back"),
        filter,
        "what this crate writes is not what it reads"
    );

    // The golden shape a consumer meets over JSON, field for field. It is also the
    // omission assertion for a matcher: the fixture's matchers set two fields and
    // one, and the five and six they leave unset are absent rather than null — a
    // `node: null` reaching a stricter reader is a filter that stopped parsing, and
    // reaching a lenient one is a filter that quietly matches nothing.
    let as_json = serde_json::to_value(&filter).expect("a filter serializes as JSON");
    assert_eq!(
        as_json,
        json!({
            "include": [{"source": "vcs", "kind": "gate-*"}],
            "exclude": [{"kind": "lock-wait"}],
        })
    );
    assert_eq!(
        serde_json::from_value::<EventFilter>(as_json).expect("and reads back"),
        filter
    );

    // An empty filter writes neither list. "Absent or empty" is one statement to a
    // reader of this grammar, but a filter that grew an `include: []` every time it
    // passed through a configuration would be telling every *other* reader that
    // somebody had narrowed something.
    let empty = EventFilter::default();
    assert_eq!(
        serde_json::to_value(&empty).expect("an empty filter serializes"),
        json!({})
    );
    let written = serde_saphyr::to_string(&empty).expect("an empty filter serializes as YAML");
    assert!(
        !written.contains("include") && !written.contains("exclude"),
        "an empty filter wrote a list nobody set:\n{written}"
    );
    assert_eq!(
        EventFilter::parse(&written).expect("an empty filter reads back"),
        empty
    );

    // And a filter that only excludes writes only an exclude, so the two halves are
    // independently omitted rather than as a pair.
    let exclude_only = EventFilter::parse("exclude: [{step: implement}]").expect("a filter");
    assert_eq!(
        serde_json::to_value(&exclude_only).expect("it serializes"),
        json!({"exclude": [{"step": "implement"}]})
    );

    // The grammar carries no version field, and that is deliberate across all three
    // repositories rather than an omission this crate could close on its own: a
    // version one of them writes and the others refuse is a filter that stops being
    // shared. So nothing here writes one, and a document that names one is refused
    // by the same rule as any other key the grammar does not have — fail-closed,
    // which is what makes an unversioned document safe to hand between builds.
    assert!(
        !expected
            .as_object()
            .expect("the fixture is a mapping")
            .contains_key("version"),
        "the grammar fixture names a version; the shared grammar has none"
    );
    let versioned = EventFilter::parse("version: 1\ninclude: []")
        .expect_err("a version nobody agreed on is not read as one")
        .to_string();
    assert!(versioned.contains("`version`"), "{versioned}");
}

/// Every failure a publication can end with, taken off the type.
///
/// Exhaustive by the same device [`all_publish_outcomes`] uses: the match below is
/// what makes the list complete, so a kind added to the enum cannot reach a consumer
/// without appearing in the amendment that declares it.
fn all_failure_kinds() -> Vec<(&'static str, u8)> {
    [
        FailureKind::Gate,
        FailureKind::Invalid,
        FailureKind::SyncConflict,
        FailureKind::NotImplemented,
        FailureKind::ChecksFailed,
        FailureKind::ChecksUnsettled,
        FailureKind::PushRejected,
        FailureKind::PushedUnverified,
        FailureKind::HostPrerequisite,
        FailureKind::Cancelled,
    ]
    .into_iter()
    .map(|kind| {
        let named = match kind {
            FailureKind::Gate => "Gate",
            FailureKind::Invalid => "Invalid",
            FailureKind::SyncConflict => "SyncConflict",
            FailureKind::NotImplemented => "NotImplemented",
            FailureKind::ChecksFailed => "ChecksFailed",
            FailureKind::ChecksUnsettled => "ChecksUnsettled",
            FailureKind::PushRejected => "PushRejected",
            FailureKind::PushedUnverified => "PushedUnverified",
            FailureKind::HostPrerequisite => "HostPrerequisite",
            FailureKind::Cancelled => "Cancelled",
        };
        (named, kind.exit_code())
    })
    .collect()
}

#[test]
fn the_amendment_declares_every_failure_a_publication_can_end_with_and_its_exit_code() {
    // The amendment is where a consumer reads the failure vocabulary first, and a
    // downstream router branches on exactly these names — so the enum and the text
    // are held together here rather than being two lists that drift. The exit codes
    // matter as much as the names: four of the eight are new and every one of them
    // keeps the code the contract already fixes for a verification failure, so a
    // process that only reads the code sees nothing change.
    let declared = amendment_declaring("HostPrerequisite, Cancelled }");
    let kinds = all_failure_kinds();
    for (named, _) in &kinds {
        assert!(
            declared.contains(named),
            "the amendment no longer declares the failure kind {named}"
        );
    }
    let codes: Vec<String> = kinds
        .iter()
        .map(|(_, code)| code.to_string())
        .collect::<Vec<String>>();
    assert!(
        declared.contains(&codes.join(" | ")),
        "the amendment's exit-code row {declared:?} disagrees with FailureKind::exit_code, \
         which reads {}",
        codes.join(" | ")
    );
}

#[test]
fn the_host_prerequisite_marker_has_one_spelling_and_the_amendment_states_it() {
    // Two consumers outside this repository hold to this line — a hook that writes it
    // and a router that settles on the kind it produces — so the constant a reader and
    // every test use and the text a hook's author reads are held to each other here.
    let declared = amendment_declaring("pub const HOST_PREREQUISITE_MARKER");
    assert!(
        declared.contains(&format!(
            "pub const HOST_PREREQUISITE_MARKER: &str = {:?};",
            onevcs::HOST_PREREQUISITE_MARKER
        )),
        "the amendment declares a marker other than {:?}: {declared}",
        onevcs::HOST_PREREQUISITE_MARKER
    );
    let text = regions().0;
    assert!(
        text.contains(&format!(
            "    {} <what is missing and how to install it>",
            onevcs::HOST_PREREQUISITE_MARKER
        )),
        "the amendment no longer shows the line a hook prints with the crate's marker"
    );
    for stated in [
        "only** for a missing host tool or credential, **never** for a\ncheck whose outcome \
         depends on the tree being pushed",
        "`HostPrerequisite` serializes as `host-prerequisite` and keeps **exit code 1**",
    ] {
        assert!(
            text.contains(stated),
            "the amendment no longer states: {stated}"
        );
    }
    assert_eq!(
        serde_json::to_value(FailureKind::HostPrerequisite).expect("a kind serializes"),
        "host-prerequisite"
    );
    assert_eq!(FailureKind::HostPrerequisite.exit_code(), 1);
    assert_eq!(
        FailureKind::of(&Error::HostPrerequisite {
            reason: String::new()
        }),
        FailureKind::HostPrerequisite
    );
}

#[test]
fn the_cancellation_amendment_declares_its_surface_and_the_conflict_it_ends_a_watch_on() {
    // Two consumers hold to this amendment's text — onepipeline imports the entry point
    // and routes on the kind — so what it declares is what the crate exports, and the
    // promises it makes in prose are the ones the journeys in
    // `tests/e2e/publication_watch.rs` hold the code to.
    let declared = amendment_declaring("pub trait PublicationCancellation");
    for line in [
        "pub trait PublicationCancellation { fn is_cancelled(&self) -> bool; }",
        "pub fn publish_with_cancellation(",
        "    providers: &Providers<'_>,",
        "    token: &SessionToken,",
        "    request: &PublishRequest,",
        "    cancellation: &dyn PublicationCancellation,",
        ") -> Result<Publication>;",
        "fn publish_with_cancellation(&self, token: &SessionToken, request: &PublishRequest,",
        "hosting: &dyn Hosting, cancellation: &dyn PublicationCancellation)",
    ] {
        assert!(
            declared.contains(line),
            "the amendment no longer declares: {line}"
        );
    }
    let entry: fn(
        &Providers<'_>,
        &SessionToken,
        &PublishRequest,
        &dyn onevcs::PublicationCancellation,
    ) -> onevcs::Result<Publication> = onevcs::publish_with_cancellation;
    let _ = entry;

    let host = amendment_declaring("pub enum Mergeability");
    for line in [
        "fn mergeability(&self, cr: &ChangeRequest) -> Result<Mergeability>;",
        "#[non_exhaustive]",
        "Mergeable,",
        "Conflicting { reported: String },",
        "Unknown,",
    ] {
        assert!(
            host.contains(line),
            "the amendment no longer declares: {line}"
        );
    }
    let reported = |answer: onevcs::Mergeability| match answer {
        onevcs::Mergeability::Conflicting { reported } => Some(reported),
        // Non-exhaustive, so a consumer reads anything it does not name as no conflict.
        _ => None,
    };
    assert_eq!(
        reported(onevcs::Mergeability::Conflicting {
            reported: "mergeable: CONFLICTING".to_owned()
        })
        .as_deref(),
        Some("mergeable: CONFLICTING")
    );

    let text = regions().0;
    for stated in [
        "ends the publication as the\nexisting `PublishOutcome::Failed { kind: FailureKind::SyncConflict, reason, retained }`",
        "GitHub's `UNKNOWN` — is **never** read as a conflict",
        "Publication cancellation interrupts a pending publishing push and reaps its hook descendants.",
        "completed remote updates are reported as\ncompleted, never undone",
        "`Cancelled` serializes as `cancelled`",
    ] {
        assert!(
            text.contains(stated),
            "the amendment no longer states: {stated}"
        );
    }
    assert_eq!(
        serde_json::to_value(FailureKind::Cancelled).expect("a kind serializes"),
        "cancelled"
    );
    assert_eq!(FailureKind::Cancelled.exit_code(), 75);
    assert_eq!(
        FailureKind::of(&Error::Cancelled {
            reason: String::new()
        }),
        FailureKind::Cancelled
    );
}

#[test]
fn the_draft_lifecycle_amendment_declares_its_surface_and_every_check_has_one_state() {
    // The amendment is where a consumer reads the lifecycle first — onepipeline
    // settles on the new ending and onepipeline-ui holds its copy of the green
    // conclusions to `CheckState` — so what it declares is what the code has.
    let declared = amendment_declaring("pub enum CheckState");
    for line in [
        "pub enum CheckState { Passed, Failed, Skipped, Pending, NoVerdict }",
        "impl Check { pub fn state(&self) -> CheckState; }",
    ] {
        assert!(
            declared.contains(line),
            "the amendment no longer declares: {line}"
        );
    }
    let rules = amendment_declaring("pub struct Drafts");
    for line in [
        "#[serde(deny_unknown_fields)]",
        "pub struct Drafts { pub disabled: Option<bool>, pub warn_on_early_lift: Option<bool> }",
        "Rule     pub drafts: Option<Drafts>",
        "Policy   pub drafts: Option<Drafts>",
        "pub drafts_disabled: bool,     pub drafts_disabled_from: String,",
        "pub warn_on_early_lift: bool,  pub warn_on_early_lift_from: String,",
    ] {
        assert!(
            rules.contains(line),
            "the amendment no longer declares: {line}"
        );
    }

    // One classifier, and a skipped check is never passed by it or by anything that
    // follows it.
    let with = |status: &str, conclusion: Option<&str>| Check {
        name: "gate".to_owned(),
        status: status.to_owned(),
        conclusion: conclusion.map(str::to_owned),
        required: true,
        head: None,
        url: None,
        started_at: None,
        completed_at: None,
    };
    for (status, conclusion, state) in [
        ("completed", Some("success"), CheckState::Passed),
        ("completed", Some("NEUTRAL"), CheckState::Passed),
        ("completed", Some("skipped"), CheckState::Skipped),
        ("completed", Some("cancelled"), CheckState::NoVerdict),
        ("completed", Some("stale"), CheckState::NoVerdict),
        ("completed", Some("failure"), CheckState::Failed),
        ("completed", Some("timed_out"), CheckState::Failed),
        ("completed", Some("action_required"), CheckState::Failed),
        ("completed", None, CheckState::Failed),
        ("in_progress", None, CheckState::Pending),
        ("queued", Some("success"), CheckState::Pending),
    ] {
        let check = with(status, conclusion);
        assert_eq!(check.state(), state, "{status} {conclusion:?}");
        assert_eq!(check.green(), state == CheckState::Passed);
        assert_eq!(check.red(), state == CheckState::Failed);
    }
    let skipped = with("completed", Some("skipped"));
    assert!(!skipped.green(), "a skipped check is never read as passed");

    // A run's start, which is what tells a re-run from the draft's run of the same
    // check: declared by the amendment as the manager's ruling, omitted when the host
    // gave none, and read back from a check an earlier build wrote without it.
    let started = amendment_declaring("pub started_at: Option<String>");
    assert!(
        started.contains(
            "pub started_at: Option<String>,      // when the host says this run started"
        ),
        "the amendment no longer declares a run's start"
    );
    assert!(
        contract()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .contains("never by comparing conclusion values"),
        "the amendment no longer states how a post-lift run is told apart"
    );
    let rerun = Check {
        started_at: Some("2026-09-30T12:02:00Z".to_owned()),
        ..skipped.clone()
    };
    let written = serde_json::to_value(&rerun).expect("a check serializes");
    assert_eq!(written["started_at"], json!("2026-09-30T12:02:00Z"));
    assert_eq!(
        serde_json::from_value::<Check>(written).expect("it reads back"),
        rerun
    );
    let unstarted = serde_json::to_value(&skipped).expect("a check serializes");
    assert!(
        unstarted.get("started_at").is_none(),
        "an absent start is omitted: {unstarted}"
    );
    assert_eq!(
        serde_json::from_value::<Check>(unstarted).expect("an older check reads"),
        skipped
    );
    // Serialized kebab-case, which is what every payload and report spells.
    assert_eq!(
        [
            CheckState::Passed,
            CheckState::Failed,
            CheckState::Skipped,
            CheckState::Pending,
            CheckState::NoVerdict,
        ]
        .iter()
        .map(|state| serde_json::to_value(state).expect("a state serializes"))
        .collect::<Vec<Value>>(),
        vec![
            json!("passed"),
            json!("failed"),
            json!("skipped"),
            json!("pending"),
            json!("no-verdict"),
        ]
    );

    // The new ending, as it travels and as it reads.
    let url = Url::parse("https://github.com/nickderobertis/onevcs/pull/42").expect("a URL");
    let kept = PublishOutcome::ChangeReviewDraft(url.clone());
    assert_eq!(
        serde_json::to_value(&kept).expect("an outcome serializes"),
        json!({"change-review-draft": url.to_string()})
    );
    assert!(
        kept.describe().contains("checks are green"),
        "{}",
        kept.describe()
    );
    assert!(
        kept.describe()
            .contains("kept as a draft for its user's review"),
        "{}",
        kept.describe()
    );

    // The `drafts:` fixture reads as the type declares, and a key it does not know is
    // refused by the type too.
    let fixture = amendment_yaml_spelling("drafts: {disabled: true}");
    let file: RulesFile = yaml(&format!("version: 3\n{fixture}"))
        .expect("the amendment's drafts fixture is a rules file at version 3");
    assert_eq!(
        file.default.drafts,
        Some(Drafts {
            disabled: None,
            warn_on_early_lift: Some(false),
        })
    );
    assert_eq!(
        file.rules[0].drafts,
        Some(Drafts {
            disabled: Some(true),
            warn_on_early_lift: None,
        })
    );
    assert!(
        yaml::<Drafts>("{disable: true}").is_err(),
        "an unknown key inside drafts is refused"
    );
    // A file naming no drafts writes none back.
    let plain: RulesFile =
        yaml("version: 3\nrules: []\ndefault: {publication: change-open, approvals: required}\n")
            .expect("a plain rules file");
    assert!(!serde_saphyr::to_string(&plain)
        .expect("it writes")
        .contains("drafts"));

    // The spec a lifecycle publication hands a host, and the grace window's default.
    let spec = ChangeSpec {
        head: "feature".to_owned(),
        base: "main".to_owned(),
        title: "feat: the thing".to_owned(),
        body: None,
        draft: None,
        draft_awaiting_checks: false,
    };
    assert!(
        serde_json::to_value(&spec)
            .expect("a spec serializes")
            .get("draft_awaiting_checks")
            .is_none(),
        "false is omitted, so a spec written before the field reads and writes as it did"
    );
    let grace = repo_file("crates/onevcs/src/gh.rs")
        .lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("pub const DEFAULT_DRAFT_GRACE_SECONDS: f64 = ")?
                .strip_suffix(";")
                .map(str::to_owned)
        })
        .expect("gh.rs declares the default grace window");
    let seconds: f64 = grace.parse().expect("a number of seconds");
    let amendments = regions().0.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        amendments.contains(&format!(
            "`ONEVCS_DRAFT_CHECKS_GRACE_SECONDS` elapses — it defaults to **{seconds:.0} \
             seconds**"
        )),
        "the amendment no longer states the {seconds:.0}-second grace window"
    );
    // …and the payload each added kind carries is stated beside it.
    for payload in [
        "`draft-kept-for-review` — `{url, id, base}`",
        "`draft-lifted-early` — `{url, id, base, awaited, grace_seconds, warned}`",
        "`checks-settled` — `{url, id, head, verdict, skipped}`",
        "whose payload is `{url, id, base, kind}`",
    ] {
        assert!(
            amendments.contains(payload),
            "the amendment no longer states {payload}"
        );
    }
}

#[test]
fn the_amendment_states_the_interval_this_build_asks_the_host_at() {
    // The interval is an operator-visible cost, not an implementation detail: every
    // ask is a `gh` subprocess and at least one API call, so a publication watching a
    // half-hour CI run spends hundreds of them. The amendment states the number, the
    // constant is the number, and neither can move without the other.
    //
    // Read out of the source rather than through the type, because the module is
    // private — the constant is this build's answer and not part of the surface, and
    // making it public to reconcile it would widen the surface to test it.
    let declared = repo_file("crates/onevcs/src/gh.rs")
        .lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("pub const DEFAULT_CHECKS_POLL_SECONDS: f64 = ")?
                .strip_suffix(";")
                .map(str::to_owned)
        })
        .expect("gh.rs declares the default poll interval");
    let seconds: f64 = declared
        .parse()
        .expect("the default is a number of seconds");
    assert!(
        regions()
            .0
            .contains(&format!("defaults to **{seconds:.0} seconds**")),
        "the amendment no longer states the {seconds:.0}-second interval this build polls at"
    );
}

#[test]
fn the_amendment_declares_the_question_a_watched_publication_asks_its_host() {
    // The seventh method, and the one thing this crate cannot learn any other way:
    // under `change-auto` the host performs the merge, out of a tree this process
    // never held, so where the change landed is the host's answer or it is nobody's.
    let declared = amendment_declaring("fn merged_at");
    assert!(
        declared.contains("fn merged_at(&self, cr: &ChangeRequest) -> Result<Option<Sha>>;"),
        "the amendment no longer declares the method a watch asks: {declared}"
    );
    // Defaulted, so the seam stays additive — and defaulted to the refusal this
    // repository reserves for a seam with no body.
    struct Earlier;
    impl RemoteHost for Earlier {
        fn authenticated_user(&self) -> onevcs::Result<String> {
            unreachable!("the earlier surface is not driven here")
        }
        fn open_change(&self, _: ChangeSpec) -> onevcs::Result<ChangeRequest> {
            unreachable!("the earlier surface is not driven here")
        }
        fn find_changes(&self, _: &str, _: &str) -> onevcs::Result<Vec<ChangeRequest>> {
            unreachable!("the earlier surface is not driven here")
        }
        fn change_checks(&self, _: &ChangeRequest) -> onevcs::Result<ChangeChecks> {
            unreachable!("the earlier surface is not driven here")
        }
        fn check_log(&self, _: &ChangeRequest, _: &Check) -> onevcs::Result<ArtifactId> {
            unreachable!("the earlier surface is not driven here")
        }
        fn merge(&self, _: &ChangeRequest, _: MergePolicy) -> onevcs::Result<MergeOutcome> {
            unreachable!("the earlier surface is not driven here")
        }
    }
    let change = ChangeRequest {
        id: ChangeId("42".to_owned()),
        url: Url::parse("https://github.com/nickderobertis/onevcs/pull/42").expect("a URL"),
        head_sha: Sha("0f1e2d3".to_owned()),
        base: "main".to_owned(),
    };
    assert!(
        matches!(
            Earlier.merged_at(&change),
            Err(Error::NotImplemented { operation }) if operation.contains("merged_at")
        ),
        "a host that was never taught to answer must refuse rather than say `not yet`"
    );
}

#[test]
fn the_amendment_declares_the_merged_head_a_retirement_asks_and_its_default_refuses() {
    // A branch is merged only where the head the host merged carries it, and that head
    // is the host's answer or nobody's — so the method is spelled where the merged proof
    // is, exported with the type it answers, and defaulted to the refusal a seam with no
    // body gives rather than to `None`, which would read as "not merged".
    let declared = amendment_declaring("fn merged_head");
    for spelled in [
        "fn merged_head(&self, cr: &ChangeRequest) -> Result<Option<MergedChange>>;",
        "pub commit: Sha,",
        "pub head: Sha,",
    ] {
        assert!(
            declared.contains(spelled),
            "the amendment no longer declares {spelled}: {declared}"
        );
    }
    let merged = onevcs::MergedChange {
        commit: Sha("9f8e7d6".to_owned()),
        head: Sha("0f1e2d3".to_owned()),
    };
    assert_eq!(
        serde_json::to_value(&merged).expect("a merged change"),
        json!({"commit": "9f8e7d6", "head": "0f1e2d3"})
    );
    struct Earlier;
    impl RemoteHost for Earlier {
        fn authenticated_user(&self) -> onevcs::Result<String> {
            unreachable!("the earlier surface is not driven here")
        }
        fn open_change(&self, _: ChangeSpec) -> onevcs::Result<ChangeRequest> {
            unreachable!("the earlier surface is not driven here")
        }
        fn find_changes(&self, _: &str, _: &str) -> onevcs::Result<Vec<ChangeRequest>> {
            unreachable!("the earlier surface is not driven here")
        }
        fn change_checks(&self, _: &ChangeRequest) -> onevcs::Result<ChangeChecks> {
            unreachable!("the earlier surface is not driven here")
        }
        fn check_log(&self, _: &ChangeRequest, _: &Check) -> onevcs::Result<ArtifactId> {
            unreachable!("the earlier surface is not driven here")
        }
        fn merge(&self, _: &ChangeRequest, _: MergePolicy) -> onevcs::Result<MergeOutcome> {
            unreachable!("the earlier surface is not driven here")
        }
    }
    let change = ChangeRequest {
        id: ChangeId("42".to_owned()),
        url: Url::parse("https://github.com/nickderobertis/onevcs/pull/42").expect("a URL"),
        head_sha: Sha("0f1e2d3".to_owned()),
        base: "main".to_owned(),
    };
    assert!(
        matches!(
            Earlier.merged_head(&change),
            Err(Error::NotImplemented { operation }) if operation.contains("merged_head")
        ),
        "a host never taught which head merged must refuse rather than say `not merged`"
    );
    // The landing record a host report writes carries that head, as the amendment fences it.
    let fenced: Value = serde_json::from_str(&amendment_block_declaring(
        "json",
        "2026-10-12T11:28:05.000Z",
    ))
    .expect("the landing record is JSON");
    for key in ["url", "sha", "head", "landed_at", "landing"] {
        assert!(fenced.get(key).is_some(), "the fenced landing names {key}");
    }
}

#[test]
fn the_amendment_declares_the_merged_lookup_and_its_default_is_unanswered() {
    // The one additive host read the screened-head amendment adds: spelled where it is
    // declared, defaulted so a host written before it still compiles, and defaulted to
    // the refusal a seam with no body gives — never an empty list, which a caller would
    // read as "nothing merged".
    let declared = amendment_declaring("fn find_merged_changes");
    assert!(
        declared.contains(
            "fn find_merged_changes(&self, head: &str, base: &str) -> Result<Vec<ChangeRequest>>;"
        ),
        "the amendment no longer declares the merged lookup: {declared}"
    );
    assert!(
        declared.contains("default: NotImplemented"),
        "the amendment says what the default answers: {declared}"
    );
    assert!(
        declared.contains(
            "fn find_open_changes_from(&self, head: &str) -> Result<Vec<ChangeRequest>>;           // default: NotImplemented"
        ),
        "the amendment no longer declares the head-only lookup: {declared}"
    );
    let (amendments, _) = regions();
    for promise in [
        "`find_changes` keeps its open-only answer",
        "read as \"not merged\"",
        "however many pages",
        "--match-head-commit",
        "under a lease (`--force-with-lease`)",
    ] {
        assert!(
            amendments.contains(promise),
            "the amendment no longer says {promise:?}"
        );
    }
    struct Earlier;
    impl RemoteHost for Earlier {
        fn authenticated_user(&self) -> onevcs::Result<String> {
            unreachable!("the earlier surface is not driven here")
        }
        fn open_change(&self, _: ChangeSpec) -> onevcs::Result<ChangeRequest> {
            unreachable!("the earlier surface is not driven here")
        }
        fn find_changes(&self, _: &str, _: &str) -> onevcs::Result<Vec<ChangeRequest>> {
            unreachable!("the earlier surface is not driven here")
        }
        fn change_checks(&self, _: &ChangeRequest) -> onevcs::Result<ChangeChecks> {
            unreachable!("the earlier surface is not driven here")
        }
        fn check_log(&self, _: &ChangeRequest, _: &Check) -> onevcs::Result<ArtifactId> {
            unreachable!("the earlier surface is not driven here")
        }
        fn merge(&self, _: &ChangeRequest, _: MergePolicy) -> onevcs::Result<MergeOutcome> {
            unreachable!("the earlier surface is not driven here")
        }
    }
    assert!(matches!(
        Earlier.find_open_changes_from("feature/open"),
        Err(Error::NotImplemented { operation }) if operation == "RemoteHost::find_open_changes_from"
    ));
    assert!(
        matches!(
            Earlier.find_merged_changes("feature/landed", "main"),
            Err(Error::NotImplemented { operation }) if operation.contains("find_merged_changes")
        ),
        "a host never taught the read must refuse rather than say nothing merged"
    );
}

#[test]
fn the_in_memory_hosts_listing_page_is_the_real_hosts() {
    // `onevcs-testing` charges a merged lookup by the pages the real host's closed listing
    // takes, and the real host's page size is private — so the provider restates it, and
    // this holds the two statements to one number rather than letting the charges drift.
    let declared = |relative: &str, prefix: &str| -> u32 {
        let source = repo_file(relative);
        let line = source
            .lines()
            .find(|line| line.trim_start().starts_with(prefix))
            .unwrap_or_else(|| panic!("{relative} no longer declares {prefix:?}"));
        line.trim_start()[prefix.len()..]
            .trim_end_matches(';')
            .trim()
            .parse()
            .unwrap_or_else(|e| panic!("{relative}'s {prefix:?} is not a number: {line:?}: {e}"))
    };
    assert_eq!(
        declared("crates/onevcs/src/host.rs", "const PAGE: u32 ="),
        declared(
            "crates/onevcs-testing/src/remote.rs",
            "const LISTING_PAGE: usize ="
        ),
        "the in-memory host pages its merged lookup by a different size than the real host"
    );
}

#[test]
fn the_gate_run_amendment_fences_the_payload_and_declares_what_its_records_need() {
    // The kind's payload, fenced: exactly these keys, of these types, and a fixture
    // whose own `seconds` is its two stamps' difference — the rule every record is
    // held to. `tests/e2e/gate_runs.rs` holds what this build actually writes to the
    // same fence, key for key.
    let fenced: Value = serde_json::from_str(&amendment_block_declaring(
        "json",
        "\"gate\": \"required-checks\"",
    ))
    .expect("the gate-run payload is JSON");
    let keys = |value: &Value| -> Vec<String> {
        value
            .as_object()
            .expect("an object")
            .keys()
            .cloned()
            .collect::<BTreeSet<String>>()
            .into_iter()
            .collect()
    };
    assert_eq!(
        keys(&fenced),
        [
            "attempt",
            "checks",
            "ended_at",
            "gate",
            "seconds",
            "started_at",
            "verdict"
        ]
    );
    assert_eq!(
        keys(&fenced["checks"][0]),
        [
            "completed_at",
            "conclusion",
            "name",
            "required",
            "started_at"
        ]
    );
    assert!(fenced["attempt"].is_u64() && fenced["seconds"].is_f64());
    assert_eq!(fenced["started_at"], "2026-10-05T12:00:00.000Z");
    assert_eq!(fenced["ended_at"], "2026-10-05T12:23:14.200Z");
    assert_eq!(
        fenced["seconds"], 1394.2,
        "23m14.2s is ended_at - started_at"
    );

    // The words it may carry, stated beside it, are the ones this crate already uses
    // for a settled watch — and the phase is the gate's, so the producer stamps it.
    let amendments = regions().0.split_whitespace().collect::<Vec<_>>().join(" ");
    for stated in [
        "`gate` — `pre-push` or `required-checks`.",
        "`verdict` — `passed`, `failed`, `no-verdict`, or `passed-with-skipped`.",
        "a local `pre-push` gate is `integrate` and a change request's required checks are `review`",
        "**Every event that records a landing gains `landed_at` and `landing`**",
        "**A late merge records the host's merge time, never the time it was reconciled**",
    ] {
        assert!(amendments.contains(stated), "the amendment no longer states {stated:?}");
    }
    assert_eq!(Phase::of(EventKind::GateRun), None);
    assert_eq!(kind_name(EventKind::GateRun), "gate-run");

    // A check's completion: declared, omitted when the host gave none, and read back
    // from a check an earlier build wrote without it.
    let declared = amendment_declaring("pub completed_at: Option<String>");
    assert!(
        declared.contains(
            "pub completed_at: Option<String>,    // when the host says this run completed"
        ),
        "{declared}"
    );
    let earlier: Check = serde_json::from_value(json!({
        "name": "gate", "status": "completed", "conclusion": "success", "required": true,
        "started_at": "2026-10-05T12:00:00Z",
    }))
    .expect("a check an earlier build wrote reads");
    assert_eq!(earlier.completed_at, None);
    let unwritten = serde_json::to_value(&earlier).expect("a check serializes");
    assert!(unwritten.get("completed_at").is_none(), "{unwritten}");
    let completed = Check {
        completed_at: Some("2026-10-05T12:23:02Z".to_owned()),
        ..earlier
    };
    let written = serde_json::to_value(&completed).expect("a check serializes");
    assert_eq!(written["completed_at"], "2026-10-05T12:23:02Z");
    assert_eq!(
        serde_json::from_value::<Check>(written).expect("it reads back"),
        completed
    );

    // The host's merge time: declared, and defaulted to the refusal a seam with no
    // body answers, so an implementation written before it still compiles.
    assert!(
        declared.contains("fn merge_time(&self, cr: &ChangeRequest) -> Result<Option<String>>"),
        "{declared}"
    );
    struct Earlier;
    impl RemoteHost for Earlier {
        fn authenticated_user(&self) -> onevcs::Result<String> {
            unreachable!("the earlier surface is not driven here")
        }
        fn open_change(&self, _: ChangeSpec) -> onevcs::Result<ChangeRequest> {
            unreachable!("the earlier surface is not driven here")
        }
        fn find_changes(&self, _: &str, _: &str) -> onevcs::Result<Vec<ChangeRequest>> {
            unreachable!("the earlier surface is not driven here")
        }
        fn change_checks(&self, _: &ChangeRequest) -> onevcs::Result<ChangeChecks> {
            unreachable!("the earlier surface is not driven here")
        }
        fn check_log(&self, _: &ChangeRequest, _: &Check) -> onevcs::Result<ArtifactId> {
            unreachable!("the earlier surface is not driven here")
        }
        fn merge(&self, _: &ChangeRequest, _: MergePolicy) -> onevcs::Result<MergeOutcome> {
            unreachable!("the earlier surface is not driven here")
        }
    }
    let change = ChangeRequest {
        id: ChangeId("42".to_owned()),
        url: Url::parse("https://github.com/nickderobertis/onevcs/pull/42").expect("a URL"),
        head_sha: Sha("0f1e2d3".to_owned()),
        base: "main".to_owned(),
    };
    assert!(
        matches!(
            Earlier.merge_time(&change),
            Err(Error::NotImplemented { operation }) if operation.contains("merge_time")
        ),
        "a host that was never taught to answer refuses rather than saying it has not merged"
    );
}

#[test]
fn the_amendment_declares_the_required_checks_read_and_defaults_it_to_a_refusal() {
    // The read is an approved amendment, so the shape a consumer reads there is the
    // shape the code has: the method, the answer, and the two sources an answer can
    // say it did not consult.
    let declared = amendment_declaring("pub struct RequiredChecks");
    for line in [
        "fn required_checks_on(&self, base: &str) -> Result<RequiredChecks>;",
        "pub struct RequiredChecks { pub checks: BTreeSet<String>,",
        "pub unconsulted: BTreeMap<ProtectionSource, String> }",
        "impl RequiredChecks { pub fn complete(&self) -> bool; }",
        "pub enum ProtectionSource { Rulesets, BranchProtection }",
    ] {
        assert!(
            declared.contains(line),
            "the amendment no longer declares: {line}"
        );
    }
    let complete = RequiredChecks {
        checks: BTreeSet::from(["gate".to_owned()]),
        unconsulted: BTreeMap::new(),
    };
    assert!(complete.complete());
    let partial = RequiredChecks {
        checks: BTreeSet::new(),
        unconsulted: BTreeMap::from([(ProtectionSource::BranchProtection, "HTTP 403".to_owned())]),
    };
    assert!(
        !partial.complete(),
        "an answer with a source unconsulted is not the whole list"
    );
    // The two sources spell themselves as the amendment says.
    assert_eq!(
        serde_json::to_value([
            ProtectionSource::Rulesets,
            ProtectionSource::BranchProtection
        ])
        .expect("sources serialize"),
        json!(["rulesets", "branch-protection"])
    );
    // …and an answer nothing was refused omits the map, so a consumer reading a
    // complete answer is not handed an empty field to wonder about.
    assert_eq!(
        serde_json::to_value(&complete).expect("an answer serializes"),
        json!({"checks": ["gate"]})
    );

    // Defaulted, so an implementation written against the earlier surface still
    // compiles — and to the refusal this repository reserves for a seam with no body,
    // never to an empty answer: "could not look" reported as "requires nothing" is how
    // a consumer stops waiting on a check that is still coming.
    struct Earlier;
    impl RemoteHost for Earlier {
        fn authenticated_user(&self) -> onevcs::Result<String> {
            unreachable!("the earlier surface is not driven here")
        }
        fn open_change(&self, _: ChangeSpec) -> onevcs::Result<ChangeRequest> {
            unreachable!("the earlier surface is not driven here")
        }
        fn find_changes(&self, _: &str, _: &str) -> onevcs::Result<Vec<ChangeRequest>> {
            unreachable!("the earlier surface is not driven here")
        }
        fn change_checks(&self, _: &ChangeRequest) -> onevcs::Result<ChangeChecks> {
            unreachable!("the earlier surface is not driven here")
        }
        fn check_log(&self, _: &ChangeRequest, _: &Check) -> onevcs::Result<ArtifactId> {
            unreachable!("the earlier surface is not driven here")
        }
        fn merge(&self, _: &ChangeRequest, _: MergePolicy) -> onevcs::Result<MergeOutcome> {
            unreachable!("the earlier surface is not driven here")
        }
    }
    assert!(matches!(
        Earlier.required_checks_on("main"),
        Err(Error::NotImplemented { operation }) if operation.contains("required_checks_on")
    ));
}

#[test]
fn the_amendment_declares_the_draft_surface_and_the_two_methods_it_asks_a_host_for() {
    // A draft is new capability rather than a widening of one, so the amendment is
    // where a consumer reads it first — and the shape it declares is the shape the
    // code has, or the two teach different things about the same seam.
    // The reason's shape moved once — from a struct to a two-kind enum — and the
    // amendment that moved it is where its declaration is read now; the earlier
    // amendment still declares the two host methods and the field on the two
    // requests, which did not move.
    let declared = amendment_declaring("pub struct DraftReason");
    for line in [
        "pub draft: Option<DraftReason>",
        "fn ready_for_review(&self, cr: &ChangeRequest) -> Result<()>;",
        "fn is_draft(&self, cr: &ChangeRequest) -> Result<bool>;",
    ] {
        assert!(
            declared.contains(line),
            "the amendment no longer declares: {line}"
        );
    }
    let widened = amendment_declaring("pub enum DraftReason");
    for line in [
        "#[serde(tag = \"kind\", rename_all = \"kebab-case\")]",
        "AwaitingRelease { awaiting: String, target: TargetName, reference: String, because: String },",
        "Held { because: String },",
        "impl DraftReason { pub fn checked(&self) -> Result<()>; }",
    ] {
        assert!(
            widened.contains(line),
            "the held-draft amendment no longer declares: {line}"
        );
    }
    // …and the tag is the wire: a reason serializes under `kind`, spelled as the
    // amendment spells the two kinds, so a consumer routing on it reads the document.
    let held = DraftReason::Held {
        because: "the session is holding it while its work is still being made".to_owned(),
    };
    let written = serde_json::to_value(&held).expect("a reason serializes");
    assert_eq!(written["kind"], "held");
    assert_eq!(
        written["because"],
        "the session is holding it while its work is still being made"
    );
    assert_eq!(
        serde_json::from_value::<DraftReason>(written).expect("a reason reads back"),
        held
    );

    // Both are defaulted, so the seam stays additive — and both default to the
    // refusal this repository reserves for a seam with no body rather than to an
    // answer. `false` from a host that was never taught to say would report a change
    // somebody held back as one nothing is holding.
    struct Earlier;
    impl RemoteHost for Earlier {
        fn authenticated_user(&self) -> onevcs::Result<String> {
            unreachable!("the earlier surface is not driven here")
        }
        fn open_change(&self, _: ChangeSpec) -> onevcs::Result<ChangeRequest> {
            unreachable!("the earlier surface is not driven here")
        }
        fn find_changes(&self, _: &str, _: &str) -> onevcs::Result<Vec<ChangeRequest>> {
            unreachable!("the earlier surface is not driven here")
        }
        fn change_checks(&self, _: &ChangeRequest) -> onevcs::Result<ChangeChecks> {
            unreachable!("the earlier surface is not driven here")
        }
        fn check_log(&self, _: &ChangeRequest, _: &Check) -> onevcs::Result<ArtifactId> {
            unreachable!("the earlier surface is not driven here")
        }
        fn merge(&self, _: &ChangeRequest, _: MergePolicy) -> onevcs::Result<MergeOutcome> {
            unreachable!("the earlier surface is not driven here")
        }
    }
    let change = ChangeRequest {
        id: ChangeId("42".to_owned()),
        url: Url::parse("https://github.com/nickderobertis/onevcs/pull/42").expect("a URL"),
        head_sha: Sha("0f1e2d3".to_owned()),
        base: "main".to_owned(),
    };
    assert!(matches!(
        Earlier.is_draft(&change),
        Err(Error::NotImplemented { operation }) if operation.contains("is_draft")
    ));
    assert!(matches!(
        Earlier.ready_for_review(&change),
        Err(Error::NotImplemented { operation }) if operation.contains("ready_for_review")
    ));

    // And the rule the amendment says is public really is the one a supplied
    // implementation can apply: a reason that would not render as the one line it is
    // printed on is refused by the crate's own check rather than by a restatement.
    let awaiting = |awaiting: &str, reference: &str, because: &str| DraftReason::AwaitingRelease {
        awaiting: awaiting.to_owned(),
        target: TargetName::try_from("crate".to_owned()).expect("a target name"),
        reference: reference.to_owned(),
        because: because.to_owned(),
    };
    let usable = awaiting(
        "github.com/acme-corp/upstream",
        "feature/the-pinned-branch",
        "the pin moves when the release lands",
    );
    usable.checked().expect("a usable reason");
    DraftReason::Held {
        because: "the session is holding it while its work is still being made".to_owned(),
    }
    .checked()
    .expect("a usable held reason");
    for unusable in [
        awaiting(
            "github.com/acme-corp/upstream",
            "feature/the-pinned-branch",
            "",
        ),
        awaiting(
            "github.com/acme-corp/\nupstream",
            "feature/the-pinned-branch",
            "the pin moves when the release lands",
        ),
        awaiting(
            "github.com/acme-corp/upstream",
            "",
            "the pin moves when the release lands",
        ),
        DraftReason::Held {
            because: String::new(),
        },
        DraftReason::Held {
            because: "held\nacross two lines".to_owned(),
        },
    ] {
        assert!(
            matches!(unusable.checked(), Err(Error::Invalid { .. })),
            "a reason that would not render as itself is not one: {unusable:?}"
        );
    }
}

#[test]
fn the_amendment_declares_the_session_change_surface_and_defaults_the_two_host_methods() {
    // The three calls over a session's own change request, the two types they
    // exchange with a caller, and the two host methods behind them are declared in
    // one amendment — and the shape it declares is the shape the code has, or a
    // consumer compiling against the document links against something else.
    let declared = amendment_declaring("pub enum DraftReason");
    for line in [
        "pub struct ChangeDescription { pub title: Option<Subject>, pub body: String }",
        "pub struct Description { pub title: String, pub body: String }",
        "pub struct SessionChange { pub url: Url, pub id: ChangeId, pub base: String,",
        "pub draft: bool, pub title: String, pub body: String }",
        "pub fn session_change(providers: &Providers<'_>, token: &SessionToken) -> Result<Option<SessionChange>>;",
        "pub fn describe_change(providers: &Providers<'_>, token: &SessionToken, description: &ChangeDescription) -> Result<SessionChange>;",
        "pub fn ready_change(providers: &Providers<'_>, token: &SessionToken) -> Result<SessionChange>;",
        "fn describe_change(&self, cr: &ChangeRequest, title: Option<&str>, body: &str) -> Result<()>;",
        "fn change_description(&self, cr: &ChangeRequest) -> Result<Description>;",
    ] {
        assert!(
            declared.contains(line),
            "the held-draft amendment no longer declares: {line}"
        );
    }
    // Which change request the three calls address is a rule rather than a
    // signature, and it is stated beside the declarations: the one `publish` would
    // open or adopt for the same session, resolved the same way — so a stacked
    // session cannot have `publish` and a `change` verb naming two different ones.
    // `tests/e2e/change.rs` drives that rule; this holds the document to it.
    let amendments = regions().0.split_whitespace().collect::<Vec<_>>().join(" ");
    for sentence in [
        "`session_change`, `describe_change` and `ready_change` address the change request \
         `publish` would open or adopt for that same session — the branch `publish` pushes, \
         into the base `publish` resolves for it, stacked or not — resolved through one \
         computation, so no session can have `publish` and a `change` verb naming two \
         different change requests",
        "on a stacked session `change show` therefore answers the change request the stack \
         publishes onto, and its `base` is that resolved base",
        // …and `status` is held to the same one, because the rule is the session's
        // rather than the four operations': a `status` that derived the base its own
        // way named, on a stacked session, a change request nobody opened.
        "`onevcs status`, asked of a session token or of a branch a session record holds, \
         names the same change request `change show` answers for that session — the one \
         `publish` would open or adopt, into the base `publish` resolves — and never one \
         derived a second way",
    ] {
        assert!(
            amendments.contains(sentence),
            "the held-draft amendment no longer says which change request the calls \
             address: {sentence}"
        );
    }

    // The types, built with exactly the declared fields, and the three functions
    // referenced at exactly the declared signatures — which is what fails to compile
    // if either moves.
    let description = ChangeDescription {
        title: Some(Subject::try_from("feat: add the seam".to_owned()).expect("a subject")),
        body: "## What\n\nThe seam.\n".to_owned(),
        // The field the public-boundary amendment added, declared there; at its default
        // it is not written, so the two keys below are still the whole description.
        term_scope: TermScope::Registry,
    };
    let written = serde_json::to_value(&description).expect("a description serializes");
    assert_eq!(
        written
            .as_object()
            .expect("an object")
            .keys()
            .cloned()
            .collect::<BTreeSet<String>>(),
        ["title", "body"].map(str::to_owned).into_iter().collect()
    );
    let answered = Description {
        title: "feat: add the seam".to_owned(),
        body: String::new(),
    };
    let change = SessionChange {
        url: Url::parse("https://github.com/nickderobertis/onevcs/pull/42").expect("a URL"),
        id: ChangeId("42".to_owned()),
        base: "main".to_owned(),
        draft: true,
        title: answered.title.clone(),
        body: answered.body.clone(),
    };
    assert_eq!(
        serde_json::to_value(&change)
            .expect("a change serializes")
            .as_object()
            .expect("an object")
            .keys()
            .cloned()
            .collect::<BTreeSet<String>>(),
        ["url", "id", "base", "draft", "title", "body"]
            .map(str::to_owned)
            .into_iter()
            .collect()
    );
    let _read: fn(&Providers<'_>, &SessionToken) -> onevcs::Result<Option<SessionChange>> =
        onevcs::session_change;
    let _write: fn(
        &Providers<'_>,
        &SessionToken,
        &ChangeDescription,
    ) -> onevcs::Result<SessionChange> = onevcs::describe_change;
    let _lift: fn(&Providers<'_>, &SessionToken) -> onevcs::Result<SessionChange> =
        onevcs::ready_change;

    // Both host methods are defaulted, so the seam stays additive — and to the
    // refusal this repository reserves for a seam with no body, never to an answer:
    // a host that was never taught to describe a change has not described one, and
    // one never taught to read a description has not read an empty one.
    struct Earlier;
    impl RemoteHost for Earlier {
        fn authenticated_user(&self) -> onevcs::Result<String> {
            unreachable!("the earlier surface is not driven here")
        }
        fn open_change(&self, _: ChangeSpec) -> onevcs::Result<ChangeRequest> {
            unreachable!("the earlier surface is not driven here")
        }
        fn find_changes(&self, _: &str, _: &str) -> onevcs::Result<Vec<ChangeRequest>> {
            unreachable!("the earlier surface is not driven here")
        }
        fn change_checks(&self, _: &ChangeRequest) -> onevcs::Result<ChangeChecks> {
            unreachable!("the earlier surface is not driven here")
        }
        fn check_log(&self, _: &ChangeRequest, _: &Check) -> onevcs::Result<ArtifactId> {
            unreachable!("the earlier surface is not driven here")
        }
        fn merge(&self, _: &ChangeRequest, _: MergePolicy) -> onevcs::Result<MergeOutcome> {
            unreachable!("the earlier surface is not driven here")
        }
    }
    let cr = ChangeRequest {
        id: ChangeId("42".to_owned()),
        url: change.url.clone(),
        head_sha: Sha("0f1e2d3".to_owned()),
        base: "main".to_owned(),
    };
    assert!(matches!(
        Earlier.describe_change(&cr, None, "a body"),
        Err(Error::NotImplemented { operation }) if operation.contains("describe_change")
    ));
    assert!(matches!(
        Earlier.change_description(&cr),
        Err(Error::NotImplemented { operation }) if operation.contains("change_description")
    ));
}

fn all_publish_outcomes() -> Vec<&'static str> {
    let url = Url::parse("https://github.com/nickderobertis/onevcs/pull/42").expect("a valid URL");
    let outcomes = [
        PublishOutcome::Merged(Sha("0f1e2d3".to_owned())),
        PublishOutcome::ChangeOpen(url.clone()),
        PublishOutcome::ChangeDraft(url.clone()),
        PublishOutcome::ChangeReviewDraft(url.clone()),
        PublishOutcome::ChangeReviewDraftUnchecked(url.clone()),
        PublishOutcome::Queued(url),
        PublishOutcome::NothingToPublish,
        PublishOutcome::Failed {
            kind: FailureKind::Gate,
            reason: "the repository's commit-msg hook turned the subject down".to_owned(),
            retained: Some(Retention::HandedBack(PathBuf::from("/home/agent/onevcs"))),
            armed: None,
        },
    ];
    outcomes
        .iter()
        .map(|outcome| match outcome {
            // Exhaustive on purpose: this is what makes the list complete.
            PublishOutcome::Merged(_) => "Merged",
            PublishOutcome::ChangeOpen(_) => "ChangeOpen",
            PublishOutcome::ChangeDraft(_) => "ChangeDraft",
            PublishOutcome::ChangeReviewDraft(_) => "ChangeReviewDraft",
            PublishOutcome::ChangeReviewDraftUnchecked(_) => "ChangeReviewDraftUnchecked",
            PublishOutcome::Queued(_) => "Queued",
            PublishOutcome::NothingToPublish => "NothingToPublish",
            PublishOutcome::Failed { .. } => "Failed",
        })
        .collect()
}

#[test]
fn the_readme_teaches_the_filter_grammar_the_contract_fixes() {
    // The README shows a consumer the grammar, which is the second copy of it in
    // this repository — and the one nothing would otherwise reconcile, since the
    // suite reads its fixtures out of docs/contract.md. It is held to the contract's
    // copy by what it *means* rather than by its bytes: the README leaves out the
    // comments that explain the two lists, which is the difference between teaching
    // and declaring, and is the only difference allowed to exist.
    let readme = repo_file("README.md");
    let shown: Vec<String> = fenced_blocks(&readme)
        .into_iter()
        .filter(|(language, body)| language == "yaml" && body.contains("exclude:"))
        .map(|(_, body)| body)
        .collect();
    assert_eq!(
        shown.len(),
        1,
        "the README must show the filter grammar exactly once; found {}",
        shown.len()
    );
    let taught = EventFilter::parse(&shown[0]).expect("the README's filter must be one");
    assert_eq!(
        taught,
        EventFilter::parse(&amendment_yaml_spelling("exclude:")).expect("the contract's fixture"),
        "README.md and docs/contract.md teach different filters"
    );

    // And the entry points it names are the ones a consumer has, so the example is
    // reachable from the surface rather than from a surface it once had.
    for named in [
        "EventStream::open_filtered(&token,",
        "onevcs events TOKEN --filter SPEC",
    ] {
        assert!(
            readme.contains(named),
            "the README no longer shows a consumer how to reach the filter: {named}"
        );
    }
}

#[test]
fn the_readme_shows_a_caller_every_ending_a_publication_has() {
    // The README teaches a consumer to branch on a publication's outcome, which is
    // the whole reason the type exists — a consumer that read prose instead is what
    // it exists *because* of. So an ending added to the enum and not to that example
    // teaches a match that no longer covers what it is handed, and nothing else
    // reconciles the two: the example cannot compile, because the caller it shows
    // has a journal this crate knows nothing about.
    let readme = repo_file("README.md");
    let mut shown = BTreeSet::new();
    let mut rest = readme.as_str();
    while let Some(at) = rest.find("PublishOutcome::") {
        rest = &rest[at + "PublishOutcome::".len()..];
        let end = rest
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .unwrap_or(rest.len());
        shown.insert(rest[..end].to_owned());
        rest = &rest[end..];
    }
    let implemented: BTreeSet<String> = all_publish_outcomes()
        .into_iter()
        .map(str::to_owned)
        .collect();
    assert_eq!(
        shown, implemented,
        "README.md and PublishOutcome disagree about how a publication can end"
    );
}

/// The repository root — the directory a workflow step runs in, and the one every
/// path below is resolved from.
fn repo_root() -> PathBuf {
    // `crates/onevcs` -> the workspace root.
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn repo_file(relative: &str) -> String {
    let path = repo_root().join(relative);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

#[test]
fn the_release_smoke_script_asserts_the_whole_command_surface() {
    // crates/onevcs/release/smoke-published.sh is the one definition of "the installed binary
    // works", and it walks a hand-written list. A command added to the parser and
    // not to that list would ship unasserted on every install surface.
    let script = repo_file("crates/onevcs/release/smoke-published.sh");
    let listed = script
        .lines()
        .find_map(|line| line.trim().strip_prefix("for command in "))
        .and_then(|rest| rest.strip_suffix("; do"))
        .expect("smoke-published.sh iterates a command list");
    let asserted: BTreeSet<String> = listed.split_whitespace().map(str::to_owned).collect();

    let parsed_commands: BTreeSet<String> = Cli::command()
        .get_subcommands()
        .map(|c| c.get_name().to_owned())
        .filter(|name| name != "help")
        .collect();
    assert_eq!(
        asserted, parsed_commands,
        "crates/onevcs/release/smoke-published.sh and the parser disagree about the command surface"
    );

    // The README spells the same list, as the text of the picture of `--help`.
    let readme = repo_file("README.md");
    let pictured: BTreeSet<String> = readme
        .split_once("the whole command list — ")
        .and_then(|(_, rest)| rest.split_once(" — each with"))
        .expect("the README describes the picture of --help")
        .0
        .replace(" and ", ", ")
        .split(", ")
        .map(str::to_owned)
        .collect();
    assert_eq!(
        pictured, parsed_commands,
        "README.md's description of `onevcs --help` and the parser disagree about the command surface"
    );
}

#[test]
fn every_copy_of_the_platform_target_table_agrees() {
    // The Rust-target-to-npm-platform mapping is spelled four times, in four
    // languages, because each consumer needs it in its own form: the assembler
    // builds the package, the launcher resolves it, the manifest pins it, and the
    // release matrix compiles for it. Nothing but this reconciles them, and a
    // target added to three of the four ships a package nobody can install.
    let assembler = repo_file("crates/onevcs/release/npm-build.mjs");
    let launcher = repo_file("npm/onevcs/bin/onevcs.js");
    let manifest = repo_file("npm/onevcs/package.json");
    let release = repo_file(".github/workflows/release.yml");

    // `"x86_64-unknown-linux-gnu": { platform: "linux", arch: "x64", exe: false },`
    let mut from_assembler = BTreeSet::new();
    let mut packages_from_assembler = BTreeSet::new();
    for line in assembler.lines() {
        let line = line.trim();
        let Some((target, rest)) = line.split_once("\": {") else {
            continue;
        };
        let Some(target) = target.strip_prefix('"') else {
            continue;
        };
        if !target.contains('-') || !rest.contains("platform:") {
            continue;
        }
        let field = |name: &str| {
            rest.split_once(&format!("{name}: \""))
                .and_then(|(_, tail)| tail.split_once('"'))
                .map(|(value, _)| value.to_owned())
                .unwrap_or_else(|| panic!("no {name} for {target} in npm-build.mjs"))
        };
        packages_from_assembler.insert(format!(
            "onevcs-cli-{}-{}",
            field("platform"),
            field("arch")
        ));
        from_assembler.insert(target.to_owned());
    }
    assert!(
        from_assembler.len() >= 4,
        "npm-build.mjs's target table did not parse: {from_assembler:?}"
    );

    // `  "linux-x64": "onevcs-cli-linux-x64",`
    let packages_from_launcher: BTreeSet<String> = launcher
        .lines()
        .filter_map(|line| {
            line.trim()
                .strip_prefix("\"")
                .and_then(|l| l.split_once(": "))
        })
        .filter_map(|(_, value)| value.trim().strip_prefix('"'))
        .filter_map(|value| value.split_once('"'))
        .map(|(name, _)| name.to_owned())
        .filter(|name| name.starts_with("onevcs-cli-"))
        .collect();

    let manifest: Value = serde_json::from_str(&manifest).expect("the launcher manifest is JSON");
    let packages_from_manifest: BTreeSet<String> = manifest["optionalDependencies"]
        .as_object()
        .expect("the launcher pins its platform packages")
        .keys()
        .cloned()
        .collect();

    let mut from_release: BTreeSet<String> = release
        .lines()
        .filter_map(|line| line.trim().strip_prefix("- target: "))
        .map(str::to_owned)
        .collect();

    // Darwin targets share one runner and are declared in that job's environment,
    // rather than one matrix row (and runner instance) per target.
    let release_doc = workflow(".github/workflows/release.yml");
    let jobs = workflow_jobs(&release_doc);
    let darwin = jobs["build-darwin"]
        .get("env")
        .and_then(|env| env.get("DARWIN_TARGETS"))
        .and_then(serde_json::Value::as_str)
        .expect("the Darwin builder declares its targets");
    from_release.extend(darwin.split_whitespace().map(str::to_owned));

    assert_eq!(
        packages_from_assembler, packages_from_launcher,
        "crates/onevcs/release/npm-build.mjs and the npm launcher name different platform packages"
    );
    assert_eq!(
        packages_from_assembler, packages_from_manifest,
        "crates/onevcs/release/npm-build.mjs and npm/onevcs/package.json name different platform packages"
    );
    assert_eq!(
        from_assembler, from_release,
        "crates/onevcs/release/npm-build.mjs and the release matrices build different targets"
    );
}

/// The action that builds the release archive. Its `include` input is a
/// comma-separated list of extra paths, each copied out of the directory the step
/// runs in — the checkout root, since no step sets a `working-directory`.
const ARCHIVE_ACTION: &str = "taiki-e/upload-rust-binary-action";

/// Every path this workflow's archive steps pass as `include`, parsed out of the
/// workflow itself.
///
/// Parsed rather than listed here on purpose: a file added to `include` tomorrow
/// has to arrive already checked, or this only ever covers the three that
/// happened to be there when it was written.
fn archive_include_paths(workflow: &str) -> Vec<String> {
    let doc: serde_json::Value = yaml(workflow).expect("a workflow file is YAML");
    let jobs = doc.get("jobs").and_then(serde_json::Value::as_object);
    let mut named = Vec::new();
    for job in jobs.into_iter().flat_map(serde_json::Map::values) {
        let steps = job.get("steps").and_then(serde_json::Value::as_array);
        for step in steps.into_iter().flatten() {
            let uses = step
                .get("uses")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if !uses.starts_with(ARCHIVE_ACTION) {
                continue;
            }
            let include = step
                .get("with")
                .and_then(|with| with.get("include"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            named.extend(
                include
                    .split(',')
                    .map(str::trim)
                    .filter(|path| !path.is_empty())
                    .map(str::to_owned),
            );
        }
    }
    named
}

/// The named paths that do not resolve to something inside `base` — either
/// because they are not there, or because they never pointed into it.
///
/// A packaging input is copied out of one directory, so `/etc/hostname` or
/// `../secrets` is as broken as a missing file — and joining either onto `base`
/// would answer for a path outside it, which is how an existence check quietly
/// passes on a value that would ship nothing.
fn unresolved_under<'a>(base: &Path, named: &'a [String]) -> Vec<&'a str> {
    named
        .iter()
        .filter(|path| {
            let candidate = Path::new(path.as_str());
            let inside = candidate
                .components()
                .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
            !inside || !base.join(candidate).exists()
        })
        .map(String::as_str)
        .collect()
}

/// Every workflow that builds a release archive, with the paths that archive
/// `include`s. Read from the directory rather than by filename, so a second
/// workflow that ships an archive one day is covered the moment it lands.
fn archive_include_paths_by_workflow() -> Vec<(String, Vec<String>)> {
    let dir = repo_root().join(".github/workflows");
    let mut found = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("the workflows directory must be readable") {
        let path = entry.expect("a workflow directory entry").path();
        if !matches!(
            path.extension().and_then(std::ffi::OsStr::to_str),
            Some("yml" | "yaml")
        ) {
            continue;
        }
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
        let named = archive_include_paths(&text);
        if !named.is_empty() {
            let name = path.file_name().expect("a workflow has a file name");
            found.push((name.to_string_lossy().into_owned(), named));
        }
    }
    found.sort();
    found
}

#[test]
fn every_file_a_release_archive_names_is_in_this_repository() {
    // The archive step `cp`s each `include` path out of the checkout root, so one
    // that is not there kills every upload leg *after* a successful compile — which
    // is how v0.1.0 and v0.1.1 shipped no binary for any platform and no npm
    // package at all, while crates.io and PyPI (a separate job) both looked
    // healthy. Nothing outside a release run exercises that step; this is what
    // stands in for it.
    let by_workflow = archive_include_paths_by_workflow();
    assert!(
        !by_workflow.is_empty(),
        "no workflow names an archive for {ARCHIVE_ACTION} — if the archive is built by \
         something else now, point ARCHIVE_ACTION at it, because this check is covering \
         nothing"
    );
    for (workflow, named) in by_workflow {
        let unresolved = unresolved_under(&repo_root(), &named);
        assert!(
            unresolved.is_empty(),
            "{workflow}'s release archive includes {unresolved:?}, which does not resolve in the \
             repository root the archive step copies from — add the file, or name the path it \
             actually lives at"
        );
    }
}

#[test]
fn an_archive_input_that_names_no_file_in_the_repository_is_caught() {
    // The check above is only worth its place if it fails on the shape that shipped
    // two empty releases. This is that shape, in the same YAML the workflow is
    // written in, through the same parse and the same resolution — plus the other
    // way an input names nothing the checkout has, an absolute path, which exists
    // on the runner and would still archive a file this repository never shipped.
    let workflow = "\
jobs:
  upload:
    steps:
      - uses: actions/checkout@v4
      - uses: taiki-e/upload-rust-binary-action@v1
        with:
          bin: onevcs
          archive: $bin-$tag-$target
          include: README.md, CHANGELOG-that-is-not-here.md, /etc/hostname
";
    let named = archive_include_paths(workflow);
    assert_eq!(
        named,
        [
            "README.md",
            "CHANGELOG-that-is-not-here.md",
            "/etc/hostname"
        ]
    );
    assert_eq!(
        unresolved_under(&repo_root(), &named),
        ["CHANGELOG-that-is-not-here.md", "/etc/hostname"]
    );
}

#[test]
fn every_file_the_npm_launcher_names_is_in_its_package() {
    // The same failure at the other packaging boundary: npm ships only what `files`
    // lists and links `bin` into the caller's path, both resolved from the package
    // directory — so a path either names that is not there publishes a launcher
    // with nothing to run. The *platform* packages need no equivalent: their
    // manifests are generated by crates/onevcs/release/npm-build.mjs around a binary it has just
    // copied in, and tests/e2e/packaging.rs installs and runs one.
    let manifest: Value =
        serde_json::from_str(&repo_file("npm/onevcs/package.json")).expect("the launcher is JSON");
    let string = |value: &Value| {
        value
            .as_str()
            .expect("a launcher path is a string")
            .to_owned()
    };
    let mut named: Vec<String> = manifest["files"]
        .as_array()
        .expect("the launcher lists the files it ships")
        .iter()
        .map(string)
        .collect();
    named.extend(
        manifest["bin"]
            .as_object()
            .expect("the launcher names the commands it installs")
            .values()
            .map(string),
    );
    assert!(!named.is_empty(), "the launcher manifest names no paths");

    let package = repo_root().join("npm/onevcs");
    let unresolved = unresolved_under(&package, &named);
    assert!(
        unresolved.is_empty(),
        "npm/onevcs/package.json names {unresolved:?}, which does not resolve inside npm/onevcs"
    );
}

#[test]
fn every_nextest_binary_filter_names_a_test_target_that_exists() {
    // The justfile decides which tiers run by *naming* Cargo test binaries in
    // nextest filters — `binary(smoke)` excluded from the offline tiers and run by
    // `just smoke-real`, `binary(e2e)` split between the two e2e tiers,
    // `binary(contract)` for the contract tier. A test target renamed or removed
    // leaves a filter matching nothing, and the failures are silent in the worst
    // way: `just test` would quietly start needing a GitHub credential, and `just
    // smoke-real` would quietly pass having run no journey at all. Nothing else
    // reconciles the two files.
    let justfile = repo_file("justfile");
    let manifest = repo_file("crates/onevcs/Cargo.toml");

    let mut declared = BTreeSet::new();
    let mut in_test_target = false;
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_test_target = line == "[[test]]";
            continue;
        }
        if !in_test_target {
            continue;
        }
        if let Some(name) = line
            .strip_prefix("name")
            .and_then(|rest| rest.trim_start().strip_prefix('='))
            .and_then(|rest| rest.trim().strip_prefix('"'))
            .and_then(|rest| rest.split_once('"'))
            .map(|(name, _)| name.to_owned())
        {
            declared.insert(name);
        }
    }
    assert!(
        declared.contains("e2e") && declared.contains("smoke"),
        "the crate's [[test]] targets did not parse: {declared:?}"
    );
    // And the targets cargo discovers without a `[[test]]` entry: one per
    // `tests/<name>.rs`, named for the file.
    let tests = repo_root().join("crates/onevcs/tests");
    for entry in std::fs::read_dir(&tests).expect("the crate's tests directory is readable") {
        let path = entry.expect("a directory entry").path();
        if path.extension().is_some_and(|extension| extension == "rs") {
            if let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) {
                declared.insert(stem.to_owned());
            }
        }
    }
    assert!(
        declared.contains("contract"),
        "tests/contract.rs was not discovered as a test target: {declared:?}"
    );

    let named: BTreeSet<String> = justfile
        .match_indices("binary(")
        .filter_map(|(at, _)| justfile[at + "binary(".len()..].split_once(')'))
        .map(|(name, _)| name.to_owned())
        .collect();
    assert!(
        !named.is_empty(),
        "no nextest binary filter parsed out of the justfile"
    );
    for name in &named {
        assert!(
            declared.contains(name),
            "the justfile selects the test binary {name:?}, which crates/onevcs has no test \
             target for: {declared:?}"
        );
    }
    assert!(
        named.contains("smoke"),
        "the tier that needs a GitHub credential is no longer named in any filter, so `just \
         test` would run it: {named:?}"
    );
}

/// One workflow file, parsed.
fn workflow(relative: &str) -> serde_json::Value {
    yaml(&repo_file(relative)).unwrap_or_else(|e| panic!("{relative} is not YAML: {e}"))
}

/// The events a parsed workflow runs on, whichever of the three shapes of `on:` it
/// uses.
fn workflow_events(doc: &serde_json::Value) -> BTreeSet<String> {
    let on = doc.get("on").cloned().unwrap_or_default();
    match on {
        serde_json::Value::String(event) => BTreeSet::from([event]),
        serde_json::Value::Array(events) => events
            .iter()
            .filter_map(serde_json::Value::as_str)
            .map(str::to_owned)
            .collect(),
        serde_json::Value::Object(events) => events.keys().cloned().collect(),
        _ => BTreeSet::new(),
    }
}

/// A workflow's jobs, by id.
fn workflow_jobs(doc: &serde_json::Value) -> BTreeMap<String, serde_json::Value> {
    doc.get("jobs")
        .and_then(serde_json::Value::as_object)
        .expect("a workflow has jobs")
        .iter()
        .map(|(id, job)| (id.clone(), job.clone()))
        .collect()
}

/// The job ids one job `needs`.
fn job_needs(job: &serde_json::Value) -> BTreeSet<String> {
    match job.get("needs") {
        Some(serde_json::Value::String(need)) => BTreeSet::from([need.clone()]),
        Some(serde_json::Value::Array(needs)) => needs
            .iter()
            .filter_map(serde_json::Value::as_str)
            .map(str::to_owned)
            .collect(),
        _ => BTreeSet::new(),
    }
}

/// The status-check contexts one job reports: its name, or for a matrix over
/// `os`, its name with each leg's value — the way GitHub names them.
fn job_contexts(id: &str, job: &serde_json::Value) -> Vec<String> {
    let name = job
        .get("name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or(id);
    let legs: Vec<String> = job
        .get("strategy")
        .and_then(|strategy| strategy.get("matrix"))
        .and_then(|matrix| matrix.get("os"))
        .and_then(serde_json::Value::as_array)
        .map(|legs| {
            legs.iter()
                .filter_map(|leg| leg.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    if legs.is_empty() {
        vec![name.to_owned()]
    } else {
        legs.iter().map(|leg| format!("{name} ({leg})")).collect()
    }
}

/// The status-check contexts branch protection requires of a pull request to
/// `main`, as this repository fixed them: renaming one is a change to protection
/// and to AGENTS.md together, never a side effect of a workflow edit.
const FIXED_CONTEXTS: [&str; 10] = [
    "gate",
    "deny",
    "pr-title",
    "llmlint",
    "msrv",
    "cross (macos-latest)",
    "cross (windows-latest)",
    "install (ubuntu-latest)",
    "install (macos-latest)",
    "install (windows-latest)",
];

#[test]
fn every_fixed_status_check_context_is_reported_on_a_pull_request() {
    // A required context no pull request reports blocks every merge, and one that
    // waits on an optional job is only as required as that job is. So each fixed
    // context is a job of ci.yml — which runs on every pull request with no path
    // filter. Direct proofs depend only on required jobs or changes. The Mac
    // carriers use always() and explicitly inspect their optional lane's outcome;
    // subprocess journeys in .github/tests hold that result propagation.
    let ci = workflow(".github/workflows/ci.yml");
    assert!(
        workflow_events(&ci).contains("pull_request"),
        "ci.yml no longer runs on pull_request"
    );
    let filtered = ci
        .get("on")
        .and_then(|on| on.get("pull_request"))
        .and_then(serde_json::Value::as_object)
        .is_some_and(|trigger| {
            trigger.contains_key("paths") || trigger.contains_key("paths-ignore")
        });
    assert!(
        !filtered,
        "ci.yml's pull_request trigger filters paths, so a change outside them reports no context"
    );
    let jobs = workflow_jobs(&ci);
    let mut reported = BTreeMap::new();
    for (id, job) in &jobs {
        for context in job_contexts(id, job) {
            reported.insert(context, id.clone());
        }
    }
    let mut gating: BTreeSet<String> = BTreeSet::from(["changes".to_owned()]);
    for context in FIXED_CONTEXTS {
        let id = reported
            .get(context)
            .unwrap_or_else(|| panic!("no job in ci.yml reports the required context {context:?}"));
        gating.insert(id.clone());
    }
    for context in FIXED_CONTEXTS {
        let id = &reported[context];
        let job = &jobs[id];
        let condition = job
            .get("if")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        assert!(
            !condition.contains("tier"),
            "{context} is conditioned on the gate tier ({condition}), so a pull request the \
             sweep runs on would not report it"
        );
        let carrier_lane = match id.as_str() {
            "cross-macos" => Some("cross"),
            "install-macos" => Some("install"),
            _ => None,
        };
        if let Some(lane) = carrier_lane {
            assert_eq!(condition, "${{ always() }}", "{context} must always report");
            let steps = job
                .get("steps")
                .and_then(serde_json::Value::as_array)
                .expect("a carrier has result-handling steps");
            assert!(
                steps.iter().any(|step| {
                    step.get("run").and_then(serde_json::Value::as_str)
                        == Some(
                            format!("node .github/required-result.mjs {lane} \"$NEEDS\"").as_str(),
                        )
                        && step
                            .get("env")
                            .and_then(|env| env.get("NEEDS"))
                            .and_then(serde_json::Value::as_str)
                            == Some("${{ toJSON(needs) }}")
                }),
                "{context} must inspect explicit needs results"
            );
        }
        for need in job_needs(job) {
            assert!(
                gating.contains(&need) || (carrier_lane.is_some() && need == "macos-pr"),
                "{context} needs {need:?}, which is no required context — it can leave {context} \
                 unreported"
            );
        }
    }

    // The screenshot comparison is the eleventh, reported by the reusable workflow
    // visual-docs.yml calls; what this tree decides is that it is called on every
    // pull request.
    let visual = workflow(".github/workflows/visual-docs.yml");
    assert!(workflow_events(&visual).contains("pull_request"));
    let visual_jobs = workflow_jobs(&visual);
    let docs = visual_jobs
        .get("visual-docs")
        .expect("visual-docs.yml no longer calls the comparison as `visual-docs`");
    assert!(
        docs.get("if").is_none() && job_needs(docs).is_empty(),
        "visual-docs.yml's comparison is conditioned, so `visual-docs / report (...)` can go \
         unreported"
    );

    // And none of the jobs that are deliberately not required reports a fixed
    // context's name: the release-PR sweep, the budget results, the live
    // tier, the suppressions comment.
    for (file, job) in [
        (".github/workflows/ci.yml", "sweep"),
        (".github/workflows/ci.yml", "budget-results"),
        (".github/workflows/smoke.yml", "smoke"),
        (".github/workflows/notignored.yml", "suppressions"),
    ] {
        let doc = workflow(file);
        let jobs = workflow_jobs(&doc);
        let found = jobs
            .get(job)
            .unwrap_or_else(|| panic!("{file} has no `{job}` job"));
        for context in job_contexts(job, found) {
            assert!(
                !FIXED_CONTEXTS.contains(&context.as_str()),
                "{file}'s {job} reports {context:?}, a required context's name"
            );
        }
    }
}

#[test]
fn the_suppressions_comment_runs_on_this_repositorys_pull_requests_and_skips_forks() {
    // The comment itself is the notignored action's, posted from GitHub's runner
    // through the pull request's API — nothing an offline gate can run. What this
    // repository decides is the wiring, so the wiring is what is held: every pull
    // request, the one write it needs and no other, and a fork's pull request (whose
    // read-only token cannot upsert a comment) skipped rather than failed.
    let file = ".github/workflows/notignored.yml";
    let doc = workflow(file);
    assert_eq!(
        workflow_events(&doc),
        BTreeSet::from(["pull_request".to_owned()]),
        "{file} runs on something other than pull_request alone"
    );
    let permissions: BTreeMap<String, String> = doc
        .get("permissions")
        .and_then(serde_json::Value::as_object)
        .expect("notignored.yml declares its permissions")
        .iter()
        .filter_map(|(scope, grant)| Some((scope.clone(), grant.as_str()?.to_owned())))
        .collect();
    assert_eq!(
        permissions,
        BTreeMap::from([
            ("contents".to_owned(), "read".to_owned()),
            ("pull-requests".to_owned(), "write".to_owned()),
        ]),
        "{file} grants more or less than reading the tree and writing its one comment"
    );
    let jobs = workflow_jobs(&doc);
    let job = jobs
        .get("suppressions")
        .unwrap_or_else(|| panic!("{file} has no `suppressions` job"));
    assert_eq!(
        job.get("if").and_then(serde_json::Value::as_str),
        Some("github.event.pull_request.head.repo.full_name == github.repository"),
        "{file} no longer skips a fork's pull request"
    );
    let steps = job
        .get("steps")
        .and_then(serde_json::Value::as_array)
        .expect("the suppressions job has steps");
    assert!(
        steps.iter().any(|step| {
            step.get("uses").and_then(serde_json::Value::as_str)
                == Some("nickderobertis/notignored@v0")
        }),
        "{file} no longer runs nickderobertis/notignored@v0"
    );
    // The action diffs against the base branch, which a shallow checkout omits.
    assert!(
        steps.iter().any(|step| {
            step.get("uses")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|action| action.starts_with("actions/checkout@"))
                && step
                    .get("with")
                    .and_then(|with| with.get("fetch-depth"))
                    .and_then(serde_json::Value::as_i64)
                    == Some(0)
        }),
        "{file} checks out shallow, so the scan has no base branch to diff against"
    );
}

#[test]
fn the_required_checks_agents_md_names_are_the_jobs_reporting_the_fixed_contexts() {
    // AGENTS.md groups required display names by their platform-neutral stem;
    // `FIXED_CONTEXTS` states the full context each job reports. The two
    // are one list in two spellings, so they are reconciled here rather than kept
    // together by convention. The screenshot comparison is reported by a reusable
    // workflow rather than by a job of ci.yml, and is held by the test above.
    let agents = repo_file("AGENTS.md");
    let opening = "**All gating checks are required**:";
    let at = agents
        .find(opening)
        .expect("AGENTS.md no longer states the required checks");
    let sentence = &agents[at + opening.len()..];
    let sentence = &sentence[..sentence.find('.').expect("the list ends a sentence")];
    let named: BTreeSet<String> = sentence
        .split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect();

    let ci = workflow(".github/workflows/ci.yml");
    let mut reporting = BTreeSet::new();
    for (id, job) in workflow_jobs(&ci) {
        for context in job_contexts(&id, &job) {
            if FIXED_CONTEXTS.contains(&context.as_str()) {
                reporting.insert(
                    context
                        .split(" (")
                        .next()
                        .expect("a display name")
                        .to_owned(),
                );
            }
        }
    }
    assert_eq!(
        named, reporting,
        "AGENTS.md's required checks and the ci.yml jobs reporting a fixed context differ; \
         change protection, AGENTS.md and FIXED_CONTEXTS together"
    );
}

#[test]
fn the_live_tier_runs_in_its_own_workflow_through_its_one_entry_point() {
    // The real-backend tier reaches GitHub with a credential, so it is not part of
    // the affected tier a pull request is gated on: it has a workflow of its own,
    // on pull_request, and ci.yml no longer runs it.
    let smoke_file = ".github/workflows/smoke.yml";
    let smoke = workflow(smoke_file);
    assert!(
        workflow_events(&smoke).contains("pull_request"),
        "{smoke_file} no longer runs on pull_request"
    );
    let ci = repo_file(".github/workflows/ci.yml");
    assert!(
        !ci.contains("smoke-real") && !ci.contains("binary(smoke)"),
        "ci.yml runs the live tier again; it belongs to {smoke_file} alone"
    );

    // The workflow calls the recipe rather than restating the filter, so the
    // journeys a person runs and the ones the pull request runs cannot diverge.
    let text = repo_file(smoke_file);
    assert!(
        !text.contains("binary(smoke)"),
        "{smoke_file} restates the nextest filter instead of calling `just smoke-real`"
    );
    let jobs = workflow_jobs(&smoke);
    let job = jobs.get("smoke").expect("smoke.yml has a `smoke` job");
    let runs: Vec<String> = job
        .get("steps")
        .and_then(serde_json::Value::as_array)
        .expect("the smoke job has steps")
        .iter()
        .map(|step| {
            step.get("run")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned()
        })
        .collect();
    let entry = runs
        .iter()
        .position(|run| run.trim() == "just smoke-real")
        .expect("the smoke job no longer runs `just smoke-real`");

    // And it fails fast naming the credential: a step before the journeys that
    // refuses an empty token and says which secret it needs. A tier that ran with
    // no credential would fail at its first journey at best, or pass having talked
    // to nothing at worst.
    let token = job
        .get("env")
        .and_then(|env| env.get("GH_TOKEN"))
        .and_then(serde_json::Value::as_str)
        .expect("the smoke job takes its credential as GH_TOKEN");
    assert!(
        token.contains("secrets.RELEASE_PLZ_TOKEN"),
        "the smoke job's GH_TOKEN is {token:?}, not the secret its refusal names"
    );
    let guard = runs
        .iter()
        .position(|run| {
            run.contains("-z \"${GH_TOKEN:-}\"")
                && run.contains("RELEASE_PLZ_TOKEN")
                && run.contains("exit 1")
        })
        .expect("the smoke job no longer refuses a missing credential by name");
    assert!(
        guard < entry,
        "the smoke job checks its credential only after running the journeys"
    );
}

/// The secret, and the variable it becomes, that names the live tier's scratch
/// repository — read out of the tier's own `SMOKE_REPO_ENV`, so the workflow is held
/// to the name the journeys read rather than to a second copy of it.
fn smoke_repo_key() -> String {
    let source = repo_file("crates/onevcs/tests/smoke/scratch.rs");
    let declared = "pub const SMOKE_REPO_ENV: &str = \"";
    let at = source
        .find(declared)
        .expect("tests/smoke/scratch.rs declares SMOKE_REPO_ENV as a string constant")
        + declared.len();
    let key = &source[at..];
    key[..key.find('"').expect("SMOKE_REPO_ENV's value is closed")].to_owned()
}

/// Every string a workflow step hands to its runner as a value: its `run`, and each
/// value under its `env` and its `with`. Not its `uses`, which names an action.
fn step_values(step: &serde_json::Value) -> Vec<String> {
    let mut values: Vec<String> = step
        .get("run")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .into_iter()
        .collect();
    for key in ["env", "with"] {
        let mapping = step.get(key).and_then(serde_json::Value::as_object);
        for value in mapping.into_iter().flat_map(serde_json::Map::values) {
            match value {
                serde_json::Value::String(text) => values.push(text.clone()),
                other => values.push(serde_saphyr::to_string(other).unwrap_or_default()),
            }
        }
    }
    values
}

/// The repository identities written out in one value: a `github.com/` URL, or a
/// bare `owner/name` word. `owner/name` itself is the shape being described, not
/// a repository, and a `${{ }}` expression is resolved by the runner, never written.
fn repository_identities(value: &str) -> Vec<String> {
    let segment = |part: &str| {
        !part.is_empty()
            && !part.starts_with('.')
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    value
        .split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '(' | ')'))
        .map(|word| word.trim_end_matches(['.', ',', ':', ';']))
        .filter(|word| {
            word.contains("github.com/")
                || (*word != "owner/name"
                    && word.split('/').count() == 2
                    && word.split('/').all(segment))
        })
        .map(str::to_owned)
        .collect()
}

#[test]
fn the_live_tier_reads_its_scratch_repository_from_a_secret_and_names_none() {
    // Which repository the live tier publishes to is configuration: the step that
    // runs it maps the secret into its own environment under the variable's name,
    // so the identity is masked in logs and written nowhere in the tree.
    let smoke_file = ".github/workflows/smoke.yml";
    let key = smoke_repo_key();
    let smoke = workflow(smoke_file);
    let jobs = workflow_jobs(&smoke);
    let job = jobs.get("smoke").expect("smoke.yml has a `smoke` job");
    let steps = job
        .get("steps")
        .and_then(serde_json::Value::as_array)
        .expect("the smoke job has steps");
    let entry = steps
        .iter()
        .find(|step| {
            step.get("run")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|run| run.trim() == "just smoke-real")
        })
        .expect("the smoke job no longer runs `just smoke-real`");
    let mapped = entry
        .get("env")
        .and_then(|env| env.get(key.as_str()))
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    assert_eq!(
        mapped.replace(' ', ""),
        format!("${{{{secrets.{key}}}}}"),
        "the step running `just smoke-real` must map secrets.{key} into its environment as \
         {key}; it maps {mapped:?}"
    );

    // And nothing the workflow hands a runner writes a repository out: not a step's
    // command, environment or inputs, and not a job's environment.
    for (id, job) in &jobs {
        let mut values: Vec<String> = Vec::new();
        if let Some(env) = job.get("env") {
            values.extend(step_values(&serde_json::Value::Object(
                [("env".to_owned(), env.clone())].into_iter().collect(),
            )));
        }
        for step in job
            .get("steps")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
        {
            values.extend(step_values(step));
        }
        let written: Vec<String> = values
            .iter()
            .flat_map(|value| repository_identities(value))
            .collect();
        assert!(
            written.is_empty(),
            "{smoke_file}'s `{id}` job hard-codes a repository identity {written:?}; name it \
             through secrets.{key} instead"
        );
    }
}

#[test]
fn every_secret_a_workflow_reads_is_one_the_provisioning_manifest_names() {
    // `gh-secrets.json` is what a fork or a fresh clone provisions from, and a
    // workflow that reads a secret the manifest does not name fails in CI with a
    // blank value — which the live tier, for one, reads as "unset" and refuses on.
    // So the two are held to one set, in both directions: a secret the manifest
    // names and no workflow reads is a credential provisioned for nothing.
    // `GITHUB_TOKEN` is the runner's own and is never provisioned.
    let dir = repo_root().join(".github/workflows");
    let mut read = BTreeSet::new();
    for entry in std::fs::read_dir(&dir).expect("the workflows directory must be readable") {
        let path = entry.expect("a workflow entry").path();
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
        for (at, _) in text.match_indices("secrets.") {
            // A context reference, not a word ending in it, such as this manifest's
            // own file name.
            let starts_a_word = text[..at]
                .chars()
                .next_back()
                .is_none_or(|c| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')));
            if !starts_a_word {
                continue;
            }
            let name: String = text[at + "secrets.".len()..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if !name.is_empty() && name != "GITHUB_TOKEN" {
                read.insert(name);
            }
        }
    }
    let manifest: serde_json::Value =
        serde_json::from_str(&repo_file("gh-secrets.json")).expect("gh-secrets.json is JSON");
    let named: BTreeSet<String> = manifest["secrets"]
        .as_array()
        .expect("gh-secrets.json lists its secrets")
        .iter()
        .map(|secret| {
            secret["name"]
                .as_str()
                .expect("each provisioned secret has a name")
                .to_owned()
        })
        .collect();
    let key = smoke_repo_key();
    assert!(
        read.contains(&key),
        "no workflow reads secrets.{key}, which names the live tier's scratch repository"
    );
    assert_eq!(
        read, named,
        "the secrets the workflows read and the ones gh-secrets.json provisions differ; \
         change them together"
    );
}

/// What this repository's release configuration publishes: the artifacts a
/// dependent can name, and the per-platform npm packages that exist only so a
/// launcher can resolve one.
struct Publishes {
    /// Registry-qualified identifiers — `crate:`, `pypi:`, or `npm:` — for every
    /// artifact something else could depend on.
    consumable: BTreeSet<String>,
    /// The npm launcher's own version, which its platform packages are pinned to.
    launcher_version: String,
    /// Each per-platform npm package, and the version the launcher pins it at.
    platform_pins: BTreeMap<String, String>,
}

/// Every `run:` script line in a workflow, so what a release job actually invokes
/// can be read rather than guessed at.
fn workflow_run_lines(workflow: &str) -> Vec<String> {
    let doc: serde_json::Value = yaml(workflow).expect("a workflow file is YAML");
    let jobs = doc.get("jobs").and_then(serde_json::Value::as_object);
    let mut lines = Vec::new();
    for job in jobs.into_iter().flat_map(serde_json::Map::values) {
        let steps = job.get("steps").and_then(serde_json::Value::as_array);
        for step in steps.into_iter().flatten() {
            let run = step
                .get("run")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            lines.extend(run.lines().map(|line| line.trim().to_owned()));
        }
    }
    lines
}

/// Whether any step of this workflow `uses` the named action.
fn workflow_uses(workflow: &str, action: &str) -> bool {
    let doc: serde_json::Value = yaml(workflow).expect("a workflow file is YAML");
    let jobs = doc.get("jobs").and_then(serde_json::Value::as_object);
    jobs.into_iter()
        .flat_map(serde_json::Map::values)
        .filter_map(|job| job.get("steps").and_then(serde_json::Value::as_array))
        .flatten()
        .filter_map(|step| step.get("uses").and_then(serde_json::Value::as_str))
        .any(|uses| uses.starts_with(action))
}

/// The value of one key in a TOML section, by the rule crates/onevcs/release/npm-build.mjs
/// already reads a version by: the first assignment after the section header and
/// before the next one, so a key of the same name in another table cannot answer
/// for it. A hand parse rather than a TOML dependency, because this is the only
/// TOML anything here reads that cargo does not read for it.
fn toml_string(document: &str, section: &str, key: &str) -> Option<String> {
    document
        .lines()
        .map(str::trim)
        .skip_while(|line| *line != section)
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .find_map(|line| {
            line.strip_prefix(key)?
                .trim_start()
                .strip_prefix('=')?
                .trim()
                .strip_prefix('"')?
                .split_once('"')
                .map(|(value, _)| value.to_owned())
        })
}

/// Everything the release configuration publishes, read out of the configuration
/// itself: the crates the publish step names, the PyPI project the wheels carry,
/// and the npm launcher with the platform packages beneath it.
///
/// Derived rather than listed, because a hand-written inventory is exactly the
/// thing that goes stale silently — a new artifact has to fail this rather than
/// pass unnoticed. Each derivation panics naming what it could not read, so a
/// release step that moves somewhere this cannot follow stops the gate instead of
/// quietly covering nothing.
fn publishes(workflow: &str, pyproject: &str, launcher: &str) -> Publishes {
    let mut consumable = BTreeSet::new();

    // The crates, in the order the publish step names them: its arguments are the
    // list, and it takes nothing else.
    let run_lines = workflow_run_lines(workflow);
    let crates: Vec<&str> = run_lines
        .iter()
        .find_map(|line| line.split_once("crates/onevcs/release/publish-crates.sh"))
        .map(|(_, arguments)| arguments.split_whitespace().collect())
        .expect("a release publishes crates through crates/onevcs/release/publish-crates.sh");
    assert!(
        !crates.is_empty() && crates.iter().all(|name| !name.starts_with('-')),
        "crates/onevcs/release/publish-crates.sh is invoked with {crates:?}, which names no crate to publish"
    );
    consumable.extend(crates.iter().map(|name| format!("crate:{name}")));

    // The PyPI project, named by the manifest maturin builds the wheels from —
    // there is no name in the workflow, because the upload takes whatever the
    // wheels declare.
    if workflow_uses(workflow, "pypa/gh-action-pypi-publish") {
        let project = toml_string(pyproject, "[project]", "name")
            .expect("pyproject.toml names the project the wheels publish to");
        consumable.insert(format!("pypi:{project}"));
    }

    // The npm packages: the launcher the workflow publishes last, and the
    // per-platform packages its own manifest pins.
    let manifest: Value = serde_json::from_str(launcher).expect("the launcher is JSON");
    let mut launcher_version = String::new();
    let mut platform_pins = BTreeMap::new();
    if run_lines
        .iter()
        .any(|line| line.contains("crates/onevcs/release/publish-npm.sh"))
    {
        let name = manifest["name"]
            .as_str()
            .expect("the launcher manifest names the package it publishes");
        consumable.insert(format!("npm:{name}"));
        launcher_version = manifest["version"]
            .as_str()
            .expect("the launcher manifest carries the version its pins are stamped from")
            .to_owned();
        for (package, pin) in manifest["optionalDependencies"]
            .as_object()
            .expect("the launcher pins the per-platform packages it resolves")
        {
            platform_pins.insert(
                package.clone(),
                pin.as_str()
                    .expect("a launcher pin is a version string")
                    .to_owned(),
            );
        }
    }

    Publishes {
        consumable,
        launcher_version,
        platform_pins,
    }
}

/// The release configuration this repository actually releases from.
fn publishes_here() -> Publishes {
    publishes(
        &repo_file(".github/workflows/release.yml"),
        &repo_file("pyproject.toml"),
        &repo_file("npm/onevcs/package.json"),
    )
}

/// Where the release tooling lives: inside the crate, so release-plz sees a commit
/// to it. It walks only commits under `crates/onevcs/` and counts one only where
/// it changed a file the crate packages.
const RELEASE_TOOLING: &str = "crates/onevcs/release/";

/// Every script path named on these lines, other than in a comment: a token
/// ending in a script extension and naming a directory, as `bash crates/…/x.sh`,
/// `"$(node crates/…/x.mjs` and `(ROOT / "crates/…/x.mjs")` all do.
fn script_paths_named(lines: impl IntoIterator<Item = String>) -> BTreeSet<String> {
    lines
        .into_iter()
        .filter(|line| !line.trim_start().starts_with('#') && !line.trim_start().starts_with("//"))
        .flat_map(|line| {
            line.split(|c: char| c.is_whitespace() || "\"'()`$".contains(c))
                .filter(|token| {
                    token.contains('/')
                        && [".sh", ".py", ".mjs"]
                            .iter()
                            .any(|ext| token.ends_with(ext))
                })
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn every_script_the_release_runs_is_packaged_so_a_fix_to_it_releases() {
    // What release.yml runs, directly and through the one recipe it calls
    // (`just release-packaging`, whose body is the Nx target below), then every
    // script those scripts run in turn.
    let workflow = repo_file(".github/workflows/release.yml");
    let run_lines = workflow_run_lines(&workflow);
    assert!(
        run_lines
            .iter()
            .any(|line| line == "just release-packaging"),
        "release.yml no longer runs `just release-packaging`; follow what it runs instead"
    );
    let target: Value =
        serde_json::from_str(&repo_file("crates/onevcs/tests/scripts-e2e/project.json"))
            .expect("the scripts-e2e project is JSON");
    let recipe = target["targets"]["release-packaging"]["command"]
        .as_str()
        .expect("the release-packaging target has a command")
        .to_owned();
    let mut reached = script_paths_named(run_lines.into_iter().chain([recipe]));
    let mut followed = BTreeSet::new();
    while let Some(script) = reached
        .iter()
        .find(|path| !followed.contains(*path))
        .cloned()
    {
        followed.insert(script.clone());
        assert!(
            script.starts_with(RELEASE_TOOLING),
            "the release runs {script}, outside {RELEASE_TOOLING}: release-plz cannot see a \
             commit to it, so a fix there would never ship; move it under {RELEASE_TOOLING}"
        );
        reached.extend(script_paths_named(
            repo_file(&script).lines().map(str::to_owned),
        ));
    }

    // Exactly those, and nothing that only CI or a journey runs: a change that
    // publishes nothing must release nothing.
    let directory = repo_root().join(RELEASE_TOOLING);
    let present: BTreeSet<String> = std::fs::read_dir(&directory)
        .unwrap_or_else(|e| panic!("cannot list {}: {e}", directory.display()))
        .map(|entry| {
            let name = entry.expect("a readable directory entry").file_name();
            format!("{RELEASE_TOOLING}{}", name.to_string_lossy())
        })
        .filter(|path| !path.ends_with("__pycache__"))
        .collect();
    assert_eq!(
        present, followed,
        "{RELEASE_TOOLING} holds exactly the scripts the release runs"
    );

    // And each one is in the crate's packaged files, which is what release-plz
    // compares a commit's changed files against.
    let listed = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args([
            "package",
            "--list",
            "--package",
            "onevcs",
            "--allow-dirty",
            "--offline",
        ])
        .current_dir(repo_root())
        .output()
        .expect("cargo runs");
    assert!(
        listed.status.success(),
        "cargo package --list failed: {}",
        String::from_utf8_lossy(&listed.stderr)
    );
    let packaged: BTreeSet<String> = String::from_utf8_lossy(&listed.stdout)
        .lines()
        // Cargo lists a packaged path with the host's separator.
        .map(|file| format!("crates/onevcs/{}", file.replace('\\', "/")))
        .collect();
    let unpackaged: Vec<&String> = followed.difference(&packaged).collect();
    assert!(
        unpackaged.is_empty(),
        "the crate does not package {unpackaged:?}; add them to [package] include in \
         crates/onevcs/Cargo.toml so release-plz counts a fix to them"
    );
}

#[test]
fn the_crates_lockfile_is_the_workspace_lock_so_a_test_alone_does_not_release() {
    // release-plz resolves the packaged `Cargo.lock` against the crate directory and
    // reads a failure as a package change, so without this every commit under
    // crates/onevcs/ — a test, a doc — would cut a release. A checkout without
    // symlink support holds git's record of the link: a file naming its target.
    let lock = repo_root().join("crates/onevcs/Cargo.lock");
    let metadata = std::fs::symlink_metadata(&lock).unwrap_or_else(|e| {
        panic!("crates/onevcs/Cargo.lock must exist (see release-plz.toml): {e}")
    });
    let target = if metadata.file_type().is_symlink() {
        std::fs::read_link(&lock).expect("a readable link")
    } else {
        PathBuf::from(std::fs::read_to_string(&lock).expect("a readable file"))
    };
    assert_eq!(
        target,
        Path::new("../../Cargo.lock"),
        "crates/onevcs/Cargo.lock must be a symlink to the workspace lock (see release-plz.toml)"
    );
}

/// What one release declaration declares, read through the crate's own reader —
/// the same boundary a consumer reads a producer's document at, so a document this
/// repository could not answer for is refused here rather than half-parsed by a
/// second reader living in the suite.
fn read_declaration(document: &str, origin: &str) -> Declaration {
    onevcs::validate_release_declaration(document, origin).unwrap_or_else(|failure| {
        panic!("{origin} is not a conforming release declaration: {failure}")
    })
}

/// This repository's own declaration, as the document at its root declares it.
fn declaration_here() -> Declaration {
    read_declaration(&repo_file(declaration::FILE), declaration::FILE)
}

/// The registry-qualified identifiers a declaration's `[[target]]` tables name.
///
/// A `covers` identifier is deliberately not one of them: it is shipped by a
/// target's release and is not a target of its own, which is the whole distinction
/// the key draws.
fn declared_release_targets(declared: &Declaration) -> BTreeSet<String> {
    declared
        .targets
        .iter()
        .map(|target| target.id.to_string())
        .collect()
}

#[test]
fn the_declared_release_targets_are_exactly_what_this_repository_publishes() {
    // A repository that declares no release target releases nothing as far as a
    // consumer sequencing work behind it is concerned, and a target that goes
    // undeclared degrades to launching now with nothing said — so the hold quietly
    // stops happening and nobody learns that it did. Both directions are held here:
    // a name this repository starts publishing has to arrive declared, and a target
    // declared for something it does not publish is a wait that would never end.
    let published = publishes_here();
    let declared = declared_release_targets(&declaration_here());
    assert_eq!(
        declared, published.consumable,
        "release-targets.toml and this repository's release configuration disagree about what it \
         publishes — declare the new artifact as a [[target]] with an id of <registry>:<name>, or \
         stop publishing what is declared"
    );
}

#[test]
fn the_usage_crate_stands_alone_and_is_published_first() {
    // Every tool that records its GitHub calls takes this crate so as not to take
    // `onevcs`, so a dependency on any crate of this repository would be the whole CLI
    // arriving in each of them, and one published before it could not name it.
    let run_lines = workflow_run_lines(&repo_file(".github/workflows/release.yml"));
    let published = run_lines
        .iter()
        .find_map(|line| line.split_once("crates/onevcs/release/publish-crates.sh"))
        .map(|(_, names)| names.split_whitespace().collect::<Vec<_>>())
        .expect("the release publishes crates");
    let position = |name: &str| published.iter().position(|published| *published == name);
    assert!(
        position("onevcs-usage").expect("published") < position("onevcs").expect("published"),
        "{published:?}"
    );

    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--format-version", "1", "--offline", "--locked"])
        .current_dir(repo_root())
        .output()
        .expect("cargo runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: Value = serde_json::from_slice(&output.stdout).expect("cargo metadata is JSON");
    let names: BTreeMap<&str, &str> = metadata["packages"]
        .as_array()
        .expect("packages")
        .iter()
        .filter_map(|package| Some((package["id"].as_str()?, package["name"].as_str()?)))
        .collect();
    // What a consumer compiles: normal and build dependencies, never the suite's own.
    let shipped: BTreeMap<&str, Vec<&str>> = metadata["resolve"]["nodes"]
        .as_array()
        .expect("a resolved graph")
        .iter()
        .map(|node| {
            let shipped = node["deps"]
                .as_array()
                .expect("a node's dependencies")
                .iter()
                .filter(|dep| {
                    let kinds = dep["dep_kinds"].as_array().expect("dependency kinds");
                    kinds.iter().any(|kind| kind["kind"] != "dev")
                })
                .filter_map(|dep| dep["pkg"].as_str())
                .collect();
            (node["id"].as_str().expect("a node's id"), shipped)
        })
        .collect();
    let usage = *names
        .iter()
        .find(|(_, name)| **name == "onevcs-usage")
        .expect("onevcs-usage is a workspace member")
        .0;
    let direct: BTreeSet<&str> = shipped[usage].iter().map(|id| names[id]).collect();
    assert_eq!(
        direct,
        BTreeSet::from(["flate2", "serde", "serde_json", "time"])
    );
    let mut tree = BTreeSet::new();
    let mut pending = shipped[usage].clone();
    while let Some(id) = pending.pop() {
        if tree.insert(names[id]) {
            pending.extend(&shipped[id]);
        }
    }
    let ours: Vec<&&str> = tree
        .iter()
        .filter(|name| name.starts_with("onevcs"))
        .collect();
    assert!(ours.is_empty(), "onevcs-usage depends on {ours:?}");
}

#[test]
fn only_the_cli_crate_tags_a_bare_version_and_cuts_a_release() {
    // A second crate tagging `vX.Y.Z` collides with the CLI's tag, and a GitHub Release
    // for one would start release.yml building the CLI under that crate's version.
    let settings: toml::Value =
        toml::from_str(&repo_file("release-plz.toml")).expect("release-plz.toml is TOML");
    let workspace = &settings["workspace"];
    let packages = settings["package"].as_array().expect("packages");
    for name in [
        "onevcs",
        "onevcs-testing",
        "onevcs-usage",
        "onevcs-usage-report",
    ] {
        let package = packages
            .iter()
            .find(|package| package["name"].as_str() == Some(name))
            .unwrap_or_else(|| panic!("release-plz.toml configures {name}"));
        let tag = package
            .get("git_tag_name")
            .unwrap_or(&workspace["git_tag_name"])
            .as_str();
        let releases = package
            .get("git_release_enable")
            .is_none_or(|enabled| enabled.as_bool() == Some(true));
        let prefix = match name {
            "onevcs" => String::new(),
            _ => format!("{name}-"),
        };
        assert_eq!(tag, Some(&*format!("{prefix}v{{{{ version }}}}")), "{name}");
        assert_eq!(releases, name == "onevcs", "{name}");
    }
}

#[test]
fn the_usage_report_amendment_s_surface_is_the_one_a_consumer_builds_a_question_with() {
    use onevcs::usage::{
        report, CiRequest, CiScope, Dimension, LabelKey, Listings, Report, ReportRequest,
        ResourceName, WindowChoice, WindowRange,
    };
    // Each public type built field by field and each word read back, so a rename or a
    // field the amendment does not name stops this compiling or fails it.
    let _: fn(&ReportRequest) -> onevcs::Result<Report> = report;
    let range = WindowRange::new(1, 2).expect("a range that ends after it begins");
    assert_eq!(WindowRange::new(2, 2), None);
    for (text, choice) in [
        ("current", WindowChoice::Current),
        ("last-exhausted", WindowChoice::LastExhausted),
        ("1797003613", WindowChoice::Reset(1_797_003_613)),
        ("1..2", WindowChoice::Range(range)),
    ] {
        assert_eq!(text.parse(), Ok(choice.clone()));
        assert_eq!(choice.to_string(), text);
    }
    assert_eq!(
        "1970-01-01T00:00:01Z..1970-01-01T00:00:02Z".parse(),
        Ok(WindowChoice::Range(range))
    );
    let key: LabelKey = "onevcs.branch".parse().expect("a label key");
    assert_eq!(key.as_str(), "onevcs.branch");
    let declared = amendment_declaring("pub struct ReportRequest {");
    let doc = contract();
    let by = [
        Dimension::Machine,
        Dimension::ManagerSession,
        Dimension::Ci,
        Dimension::Tool,
        Dimension::Caller,
        Dimension::Kind,
        Dimension::Route,
        Dimension::Repository,
        Dimension::Outcome,
        Dimension::Label(key),
    ];
    for dimension in &by {
        let text = dimension.to_string();
        assert_eq!(text.parse().as_ref(), Ok(dimension));
        let word = text.split(':').next().unwrap_or(&text).to_owned();
        assert!(doc.contains(&format!("`{word}")), "{word}");
    }
    let defaults: Vec<String> = Dimension::DEFAULTS
        .iter()
        .map(ToString::to_string)
        .collect();
    assert!(doc.contains(&format!("`{}` where none is named", defaults.join(","))));
    let resource: ResourceName = "core".parse().expect("a resource");
    assert_eq!(resource.as_str(), "core");
    let asked = ReportRequest {
        window: WindowChoice::Current,
        resource: Some(resource),
        by: by.to_vec(),
        ci: Some(CiRequest {
            scope: "acme/alpha,acme/beta".parse().expect("two repositories"),
            listings: Listings::Refreshed,
        }),
    };
    assert_ne!(Listings::Kept, Listings::Refreshed);
    assert!(matches!(
        asked.ci.map(|ci| ci.scope),
        Some(CiScope::Repositories(named)) if named.len() == 2
    ));
    assert_eq!("registered".parse(), Ok(CiScope::Registered));

    let usage = usage_in(&regions().0)
        .into_iter()
        .find(|body| body.starts_with("onevcs usage report "))
        .expect("the amendment spells the verb's usage");
    assert_eq!(spelled_flags(&usage), parser_flags(&["usage", "report"]));

    // The same text of both surfaces: `onevcs::usage`'s, and the crate's it re-exports.
    let items = |text: &str| -> BTreeSet<String> {
        let exports = text.replace('\n', " ");
        let reexported = exports.split("pub use ").skip(1).flat_map(|rest| {
            let statement = rest.split(';').next().unwrap_or_default();
            let names = statement.rsplit("::").next().unwrap_or_default();
            names
                .split(|c: char| !c.is_alphanumeric())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        });
        let declared = text.lines().filter_map(|line| {
            let item = [
                "pub struct ",
                "pub enum ",
                "pub type ",
                "pub trait ",
                "pub fn ",
            ]
            .iter()
            .find_map(|keyword| line.strip_prefix(keyword))?;
            let name = item.split(|c: char| !c.is_alphanumeric()).next()?;
            Some(name.to_owned())
        });
        reexported
            .chain(declared)
            .filter(|name| !name.is_empty())
            .collect()
    };
    let facade = items(&repo_file("crates/onevcs/src/usage.rs"));
    let of_the_others = ["pub fn pass_through(", "pub fn compact("].map(amendment_declaring);
    let mut spelled = items(&declared);
    spelled.extend(of_the_others.iter().flat_map(|text| items(text)));
    assert_eq!(spelled, facade);

    let of_the_crate = amendment_declaring("pub trait Host {");
    let library = repo_file("crates/onevcs-usage-report/src/lib.rs");
    let host = repo_file("crates/onevcs-usage-report/src/host.rs");
    let reexported = items(&declared);
    let spelled: BTreeSet<String> = items(&of_the_crate).union(&reexported).cloned().collect();
    assert_eq!(spelled, items(&library));
    let spaceless = |text: &str| -> String {
        text.lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .map(|line| line.split(" //").next().unwrap_or(line))
            .collect::<String>()
            .replace(char::is_whitespace, "")
            .replace(",}", "}")
            .replace(",)", ")")
    };
    let (library, host) = (spaceless(&library), spaceless(&host));
    let mut declarations = of_the_crate
        .lines()
        .filter(|line| line.contains("pub ") && !line.ends_with('{'));
    assert!(declarations.all(|line| {
        let declaration = spaceless(line);
        library.contains(&declaration) || host.contains(&declaration)
    }));
    let (_, body) = of_the_crate
        .split_once("pub trait Host {")
        .expect("the amendment declares the trait");
    let (body, _) = body.split_once("\n}").expect("the trait is closed");
    assert!(host.contains(&format!("pubtraitHost{{{}}}", spaceless(body))));
}

#[test]
fn the_recording_amendment_s_surface_and_verbs_are_the_crate_s() {
    // Each function as the amendments spell it, parameters and answer, and no other.
    let functions = |text: &str| -> BTreeSet<String> {
        text.split("\npub fn ")
            .skip(1)
            .map(|rest| {
                let signature = rest.split(['{', '\n']).next().unwrap_or_default();
                let signature = signature.split("//").next().unwrap_or_default();
                signature.trim().to_owned()
            })
            .collect()
    };
    let declared = [
        "pub struct ReportRequest {",
        "pub fn pass_through(",
        "pub fn compact(",
    ]
    .map(|marker| functions(&format!("\n{}", amendment_declaring(marker))));
    let declared: BTreeSet<String> = declared.into_iter().flatten().collect();
    assert_eq!(declared.len(), 5, "{declared:?}");
    assert_eq!(
        declared,
        functions(&repo_file("crates/onevcs/src/usage.rs"))
    );

    // What a compaction answers with, variant for variant and field for field.
    let spaceless = |text: &str| -> String {
        text.lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .map(|line| line.split(" //").next().unwrap_or(line))
            .collect::<String>()
            .replace(char::is_whitespace, "")
            .replace(",}", "}")
    };
    let compact = spaceless(&repo_file("crates/onevcs/src/usage/compact.rs"));
    let amendment = amendment_declaring("pub fn compact(");
    let types: Vec<&str> = amendment
        .lines()
        .filter(|line| line.starts_with("pub enum ") || line.starts_with("pub struct "))
        .collect();
    assert_eq!(types.len(), 2, "{types:?}");
    for declared in types {
        assert!(compact.contains(&spaceless(declared)), "{declared}");
    }

    let capture = repo_file("crates/onevcs/src/usage/capture.rs");
    let (_, drain) = capture
        .split_once("const DRAIN: Duration = Duration::from_millis(")
        .expect("capture.rs says how long a pipe is waited for");
    let (drain, _) = drain.split_once(')').expect("a number of milliseconds");
    let amended = regions().0.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        amended.contains(&format!("pipe is waited for {drain} ms at most.")),
        "{drain}"
    );

    let usage = usage_in(&regions().0)
        .into_iter()
        .find(|body| body.starts_with("onevcs gh "))
        .expect("the amendment spells the verbs' usage");
    for verb in ["install", "remove"] {
        let line = usage
            .lines()
            .find(|line| line.starts_with(&format!("onevcs usage shim {verb} ")))
            .unwrap_or_else(|| panic!("the amendment spells `usage shim {verb}`"));
        assert_eq!(spelled_flags(line), parser_flags(&["usage", "shim", verb]));
    }

    // What a request is labelled with is the command as it is typed, for every command.
    let named = repo_file("crates/onevcs/src/cli.rs");
    let (_, named) = named
        .split_once("fn verb(&self) -> &'static str {")
        .expect("cli.rs names each command's verb");
    let (named, _) = named.split_once("\n}\n").expect("the function ends");
    let verbs: BTreeSet<String> = named
        .lines()
        .filter_map(|line| line.trim().strip_suffix("\",")?.rsplit_once("=> \""))
        .map(|(_, verb)| verb.to_owned())
        .collect();
    assert_eq!(verbs, command_leaves());
}

#[test]
fn each_library_operation_labels_its_requests_as_the_command_that_renders_it() {
    let mut sources = Vec::new();
    let mut unread = vec![repo_root().join("crates/onevcs/src")];
    while let Some(directory) = unread.pop() {
        for entry in std::fs::read_dir(&directory).expect("the crate's sources") {
            let path = entry.expect("an entry").path();
            match path.is_dir() {
                true => unread.push(path),
                false => sources.push(std::fs::read_to_string(&path).expect("a source")),
            }
        }
    }
    // Each label a function says, by the function it is said in.
    let mut said: BTreeSet<(String, String)> = BTreeSet::new();
    for source in &sources {
        let mut within = String::new();
        for line in source.lines().map(str::trim) {
            let declared = ["pub fn ", "pub(crate) fn ", "fn "]
                .iter()
                .find_map(|opening| line.strip_prefix(opening));
            if let Some(rest) = declared {
                let name = rest.split(['(', '<']).next().unwrap_or(rest);
                within = name.to_owned();
            }
            let label = line
                .split_once("running(\"")
                .and_then(|(_, rest)| rest.split_once('"'));
            if let Some((label, _)) = label {
                said.insert((within.clone(), label.to_owned()));
            }
        }
    }
    let operations: Vec<(&str, &str)> = operation_of()
        .into_iter()
        .map(|(command, path)| (command, path.rsplit("::").next().expect("a name")))
        .collect();
    // A label is the command its function is the library form of, under its own name or one
    // that says which form it is, and otherwise, as no command renders it, that function's.
    let misnamed: Vec<_> = said
        .iter()
        .filter(|(function, label)| {
            function != label
                // What `onevcs change standings --reviews` renders beside the standings.
                && function != "review_standings"
                // `boundary inspect`'s answer about several repositories at once.
                && function != "inspect_repositories"
                && !operations
                    .iter()
                    .any(|(command, name)| command == label && function.starts_with(name))
        })
        .collect();
    assert!(misnamed.is_empty(), "{misnamed:?}");
    // And what says nothing asks GitHub nothing: it reads or writes this host's own records,
    // a file or a package registry. `reclaim` is `retire` in another mode, and says that;
    // what `gh` asks behind the shim is its own caller's.
    const SILENT: [&str; 24] = [
        "session adopt",
        "session holders",
        "recoverable",
        "events",
        "artifact cat",
        "release targets",
        "release discover",
        "release latest",
        "release declaration",
        "release check-adoption",
        "pool declaration",
        "pool status",
        "pool prune",
        "pool maintain",
        "reclaim",
        "supersede",
        "boundary schema",
        "rules apply",
        "host schema",
        "link",
        "gh",
        "usage compact",
        "usage shim install",
        "usage shim remove",
    ];
    let silent: Vec<&str> = operations
        .iter()
        .filter(|(command, name)| {
            !said
                .iter()
                .any(|(function, label)| label == command && function.starts_with(name))
        })
        .map(|(command, _)| *command)
        .collect();
    assert_eq!(silent, SILENT);
    for function in ["classify_retirement", "landing_status", "landing_statuses"] {
        assert!(
            said.contains(&(function.to_owned(), function.to_owned())),
            "{function} says what it is"
        );
    }
}

#[test]
fn the_usage_report_s_help_and_readme_say_what_the_amendment_does() {
    let fold = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut cli = Cli::command();
    let report = cli
        .find_subcommand_mut("usage")
        .and_then(|usage| usage.find_subcommand_mut("report"))
        .expect("the parser takes `usage report`");
    let help = fold(&report.render_long_help().to_string());
    let amendment = fold(&regions().0);

    let dimensions = "`machine`, `manager-session`, `ci`, `tool`, `caller`, `kind`, `route`, \
                      `repository`, `outcome` or `label:<key>`";
    assert!(help.contains(dimensions), "{help}");
    assert!(amendment.contains(dimensions));
    let defaults: Vec<String> = onevcs::usage::Dimension::DEFAULTS
        .iter()
        .map(ToString::to_string)
        .collect();
    let (last, others) = defaults.split_last().expect("a default");
    let defaults = format!("{} and {last} by default", others.join(", "));
    assert!(
        help.to_lowercase().contains(&defaults),
        "{defaults:?}: {help}"
    );
    // The limits, which the journeys in tests/e2e/usage_store.rs hold the report to.
    assert!(
        help.contains("at most three times ever per token"),
        "{help}"
    );
    assert!(amendment.contains("at most three ever per token"));
    for stated in [&help, &amendment] {
        assert!(stated.contains("60 requests at most"), "{stated}");
    }

    // The README points at that help, and each invocation it shows is one the parser takes.
    let readme = repo_file("README.md");
    assert!(fold(&readme).contains("`onevcs usage report --help`"));
    let shown: Vec<String> = usage_in(&readme)
        .into_iter()
        .filter(|block| block.starts_with("onevcs usage report"))
        .flat_map(|block| block.lines().map(str::to_owned).collect::<Vec<_>>())
        .collect();
    assert!(
        !shown.is_empty(),
        "the README shows the report being asked for"
    );
    for line in shown {
        let invocation = line.split('#').next().unwrap_or_default();
        if let Err(refused) = <Cli as clap::Parser>::try_parse_from(invocation.split_whitespace()) {
            panic!("README.md shows `{invocation}`, which the parser refuses: {refused}");
        }
    }
}

#[test]
fn the_usage_record_amendment_declares_the_surface_and_the_bounds_the_crate_has() {
    let spaceless = |text: &str| {
        text.split_whitespace()
            .collect::<String>()
            .replace(",)", ")")
    };
    let source: String = std::fs::read_dir(repo_root().join("crates/onevcs-usage/src"))
        .expect("the usage crate's sources")
        .map(|entry| {
            let path = entry.expect("a readable entry").path();
            std::fs::read_to_string(path).expect("a readable source")
        })
        .collect();
    let source = spaceless(&source);
    let declared = amendment_declaring("ONEVCS_USAGE_LABELS");
    for declaration in declared.lines() {
        assert!(
            source.contains(&spaceless(declaration)),
            "the amendment declares `{declaration}`, which crates/onevcs-usage does not"
        );
    }
    let functions = |text: &str| -> BTreeSet<String> {
        text.lines()
            .filter_map(|line| line.strip_prefix("pub fn ")?.split(['(', '<']).next())
            .map(str::to_owned)
            .collect()
    };
    let root = repo_file("crates/onevcs-usage/src/lib.rs");
    let mut exported = functions(&root);
    exported.extend(
        root.split("pub use ")
            .skip(1)
            .filter_map(|reexport| reexport.split_once(';'))
            .flat_map(|(names, _)| {
                names.split(|c: char| !c.is_alphanumeric() && c != '_' && c != ':')
            })
            .filter(|name| !name.contains(':') && name.starts_with(|c: char| c.is_lowercase()))
            .map(str::to_owned),
    );
    assert_eq!(functions(&declared), exported);

    let schema: Value =
        serde_json::from_str(&repo_file("crates/onevcs-usage/schema/record.v1.json"))
            .expect("the record schema is JSON");
    let bounds = |object: &Value, prefix: &str| -> Vec<(String, u64)> {
        object["properties"]
            .as_object()
            .expect("properties")
            .iter()
            .filter_map(|(key, value)| {
                Some((format!("{prefix}{key}"), value["maxLength"].as_u64()?))
            })
            .collect()
    };
    let mut in_schema: BTreeMap<String, u64> = bounds(&schema, "").into_iter().collect();
    for (key, definition) in [
        ("credential", "Credential"),
        ("rate_limit", "RateLimit"),
        ("ci", "Ci"),
    ] {
        in_schema.extend(bounds(&schema["$defs"][definition], &format!("{key}.")));
    }
    let doc = contract();
    let documented: BTreeMap<String, u64> = doc
        .split_once("| Bounded field | Bytes |")
        .expect("the amendment tabulates the bounds")
        .1
        .lines()
        .skip(2)
        .map_while(|line| {
            let (field, bytes) = line.strip_prefix("| `")?.split_once("` | ")?;
            Some((field.to_owned(), bytes.strip_suffix(" |")?.parse().ok()?))
        })
        .collect();
    assert_eq!(documented, in_schema);
}

#[test]
fn every_per_platform_npm_package_is_covered_by_the_launcher_target() {
    // The one artifact class that is published and is deliberately *not* a target:
    // a per-platform package exists only so the launcher can resolve it, at the
    // launcher's own exact version, and nothing else names it. Both halves of that
    // are checked, because it is what makes `npm:onevcs-cli` the whole wait — a pin
    // that was a range would resolve to a version the launcher's release never
    // published, and the hold would be answered about the wrong thing.
    let published = publishes_here();
    let declared = declaration_here();
    let targets = declared_release_targets(&declared);
    assert!(
        !published.platform_pins.is_empty(),
        "the launcher pins no per-platform package, so this check is covering nothing"
    );
    let launcher = declared
        .targets
        .iter()
        .find(|target| target.id.to_string() == "npm:onevcs-cli")
        .expect("release-targets.toml declares the npm launcher this repository publishes");
    let covered: BTreeSet<String> = launcher
        .covers
        .iter()
        .map(onevcs::declaration::RegistryId::to_string)
        .collect();
    for (package, pin) in &published.platform_pins {
        assert_eq!(
            pin, &published.launcher_version,
            "the launcher resolves {package} at {pin} rather than at its own version, so \
             npm:onevcs-cli does not cover it"
        );
        assert!(
            !targets.contains(&format!("npm:{package}")),
            "{package} is a per-platform package the launcher covers, not a release target of \
             its own — remove the npm:{package} [[target]] from release-targets.toml"
        );
    }
    assert_eq!(
        covered,
        published
            .platform_pins
            .keys()
            .map(|package| format!("npm:{package}"))
            .collect::<BTreeSet<_>>(),
        "npm:onevcs-cli's `covers` list and the packages its launcher actually pins disagree — a \
         package it ships and does not cover is one nothing in this repository accounts for"
    );
}

#[test]
fn an_artifact_a_release_starts_publishing_is_caught_rather_than_going_undeclared() {
    // The two checks above are worth their place only if they fail on the drift
    // they exist for, so this is that drift: a release configuration publishing a
    // fourth crate and a differently-named PyPI project, through the same parse the
    // real files go through.
    let workflow = "\
jobs:
  publish-crate:
    steps:
      - uses: actions/checkout@v4
      - run: bash crates/onevcs/release/publish-crates.sh onevcs onevcs-testing onevcs-macros
  publish-pypi:
    steps:
      - uses: pypa/gh-action-pypi-publish@release/v1
  publish-npm:
    steps:
      - run: |
          for tgz in \"$GITHUB_WORKSPACE\"/npm-artifacts/*.tgz; do
            bash crates/onevcs/release/publish-npm.sh \"$tgz\"
          done
";
    let drifted = publishes(
        workflow,
        "[project]\nname = \"onevcs-tools\"\n",
        &repo_file("npm/onevcs/package.json"),
    );
    assert!(
        drifted.consumable.contains("crate:onevcs-macros")
            && drifted.consumable.contains("pypi:onevcs-tools"),
        "the derivation missed what the configuration publishes: {:?}",
        drifted.consumable
    );
    assert_ne!(
        declared_release_targets(&declaration_here()),
        drifted.consumable,
        "a release publishing two artifacts nothing declares must not read as declared"
    );

    // And the other direction, which is the same failure seen from the declaration:
    // a target named for something this repository does not publish. A whole
    // document rather than a list of identifiers, read by the same reader the real
    // one goes through, because that is what the drift would actually arrive as.
    let stale = declared_release_targets(&read_declaration(
        r#"# A declaration that has stopped matching what is published.
schema_version = 1

[[target]]
id = "crate:onevcs"
name = "crate"
what = "The library and the `onevcs` binary."
published_by = ".github/workflows/release.yml — the publish-crate job."

[[target]]
id = "npm:gone"
name = "npm"
what = "Something this repository stopped publishing without saying so."
published_by = ".github/workflows/release.yml — a job that no longer publishes it."
"#,
        "a stale declaration",
    ));
    assert_eq!(
        stale,
        BTreeSet::from(["crate:onevcs".to_owned(), "npm:gone".to_owned()])
    );
    assert_ne!(stale, publishes_here().consumable);
}

#[test]
fn a_release_step_this_check_cannot_follow_stops_it_rather_than_covering_nothing() {
    // The derivation reads the configuration, so a step that moves somewhere it
    // cannot follow has to be loud: a check that silently derived an empty set
    // would agree with any declaration at all, which is the failure it exists to
    // prevent, one level up.
    let without_a_publish_step = "\
jobs:
  test:
    steps:
      - uses: actions/checkout@v4
      - run: just check
";
    let caught = std::panic::catch_unwind(|| {
        publishes(
            without_a_publish_step,
            &repo_file("pyproject.toml"),
            &repo_file("npm/onevcs/package.json"),
        )
    });
    assert!(
        caught.is_err(),
        "a release configuration with no crate publish step must stop this check"
    );

    // The same for a name it cannot read out of the manifest the wheels carry.
    assert_eq!(
        toml_string("[project]\nname = \"onevcs-cli\"\n", "[project]", "name").as_deref(),
        Some("onevcs-cli")
    );
    assert_eq!(
        toml_string(
            "[tool.maturin]\nname = \"not-the-project\"\n\n[project]\ndynamic = [\"version\"]\n",
            "[project]",
            "name"
        ),
        None,
        "a name in another table must not answer for the project's"
    );
}

/// The `on:` block of a workflow, which a YAML 1.1 resolver would happily read as
/// the boolean `true`, held as the key `"true"` — so both spellings are asked for, and
/// a workflow whose triggers cannot be read stops this rather than passing with none.
fn workflow_triggers(workflow: &str) -> serde_json::Map<String, serde_json::Value> {
    let doc: serde_json::Value = yaml(workflow).expect("a workflow file is YAML");
    doc.get("on")
        .or_else(|| doc.get("true"))
        .and_then(serde_json::Value::as_object)
        .cloned()
        .expect("a workflow declares what triggers it")
}

#[test]
fn the_published_smoke_asks_when_the_answer_can_have_changed_and_reports_when_it_is_wrong() {
    // Two properties, and each is what makes this sweep worth having.
    //
    // It fires on `release.yml` completing, because that is the moment what the
    // registries serve can have just become wrong. A timer asks at a moment
    // unrelated to the answer, and this repository spent months on one, detecting a
    // live publication defect it told nobody about.
    //
    // And a failure has somewhere to be seen. Neither trigger reports into a pull
    // request — which is also why this can never be a required check; see AGENTS.md
    // — so unless a job of its own files the failure, nothing does. Both halves are
    // pinned here because both rot silently: a sweep that stopped running and a
    // sweep whose failures nobody reads look identical from outside.
    let workflow = repo_file(".github/workflows/published-smoke.yml");
    let triggers = workflow_triggers(&workflow);

    // The release workflow is named rather than spelled, so renaming it fails here
    // instead of leaving a `workflow_run` that matches nothing and never fires.
    let release: serde_json::Value =
        yaml(&repo_file(".github/workflows/release.yml")).expect("a workflow file is YAML");
    let release_name = release
        .get("name")
        .and_then(serde_json::Value::as_str)
        .expect("the release workflow names itself");
    let watched: Vec<&str> = triggers
        .get("workflow_run")
        .and_then(|on| on.get("workflows"))
        .and_then(serde_json::Value::as_array)
        .map(|names| names.iter().filter_map(serde_json::Value::as_str).collect())
        .expect("the published smoke runs when a workflow completes");
    assert!(
        watched.contains(&release_name),
        "the published smoke watches {watched:?}, which does not include the release \
         workflow {release_name:?} — so it would never run after a release"
    );

    // The manual entry point, which is what an operator reaches for after a
    // registry incident, and nothing that asks on a timer.
    assert!(
        triggers.contains_key("workflow_dispatch"),
        "the manual entry point is gone, so a registry incident has no way to \
         re-ask: {:?}",
        triggers.keys().collect::<Vec<_>>()
    );
    for absent in ["schedule", "pull_request"] {
        assert!(
            !triggers.contains_key(absent),
            "the published smoke declares a `{absent}` trigger; AGENTS.md and this \
             workflow's own header both say it has neither"
        );
    }

    // The reporting job: it exists, it checks this repository out so the script it
    // runs is in its workspace, it may write issues, and it waits on every other
    // job — a smoke leg added without being reported is a leg that fails unheard.
    let doc: serde_json::Value = yaml(&workflow).expect("a workflow file is YAML");
    let jobs = doc
        .get("jobs")
        .and_then(serde_json::Value::as_object)
        .expect("a workflow has jobs");
    const REPORTER: &str = "scripts/report-workflow-failure.sh";
    let (name, job) = jobs
        .iter()
        .find(|(_, job)| {
            job.get("steps")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|step| step.get("run").and_then(serde_json::Value::as_str))
                .any(|run| run.contains(REPORTER))
        })
        .expect(
            "no job of the published smoke runs the reporter, so a failure would \
             announce itself nowhere",
        );
    let name = name.clone();

    assert!(
        repo_root().join(REPORTER).is_file(),
        "the reporting job runs {REPORTER}, which is not in the checkout it runs from"
    );
    assert!(
        job.get("steps")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|step| step.get("uses").and_then(serde_json::Value::as_str))
            .any(|uses| uses.starts_with("actions/checkout")),
        "the `{name}` job runs a committed script without checking the repository \
         out, so its workspace holds no such file"
    );
    assert_eq!(
        job.get("permissions")
            .and_then(|permissions| permissions.get("issues"))
            .and_then(serde_json::Value::as_str),
        Some("write"),
        "the `{name}` job cannot open an issue without being granted one — the \
         workflow's default is `permissions: {{}}`"
    );
    let needs: Vec<&str> = job
        .get("needs")
        .and_then(serde_json::Value::as_array)
        .map(|needs| needs.iter().filter_map(serde_json::Value::as_str).collect())
        .unwrap_or_default();
    let unreported: Vec<&str> = jobs
        .keys()
        .map(String::as_str)
        .filter(|job| *job != name && !needs.contains(job))
        .collect();
    assert!(
        unreported.is_empty(),
        "the `{name}` job does not wait on {unreported:?}, so a failure of those \
         jobs is reported nowhere"
    );
}

/// The `workspaces.yml` example the pool amendment spells, as its own document.
fn documented_workspaces() -> String {
    amendment_yaml_spelling("overflow: unlimited")
}

#[test]
fn the_workspaces_fixture_round_trips_and_its_absent_keys_are_the_shipped_defaults() {
    let fixture = documented_workspaces();
    let file: WorkspacesFile = yaml(&fixture).expect("the contract's workspaces file parses");
    assert_eq!(file.version, onevcs::workspaces::VERSION);
    assert_eq!(
        file.default,
        WorkspaceDefault {
            pool: 0,
            overflow: Bound::Unlimited,
            delete: Vec::new(),
            maintain: None,
        },
        "the example's default: is the shipped default, spelled out"
    );
    assert_eq!(file.default, WorkspaceDefault::default());
    assert_eq!(file.rules.len(), 1);
    let rule = &file.rules[0];
    assert_eq!(
        rule.r#match,
        RuleMatch {
            host: Some("github.com".to_owned()),
            owner: Some("nickderobertis".to_owned()),
            name: Some("onevcs".to_owned()),
            path: None,
        },
        "a rule matches on the rules file's own RuleMatch"
    );
    assert_eq!(rule.pool, Some(2));
    assert_eq!(rule.overflow, Some(Bound::Bounded(4)));
    assert_eq!(rule.delete, Some(vec![PathBuf::from(".logs/")]));
    let maintain = rule
        .maintain
        .as_ref()
        .expect("the example names maintenance");
    assert_eq!(
        maintain.command,
        MaintenanceCommand {
            program: "scripts/maintain-slot.sh".to_owned(),
            args: vec!["--flag".to_owned()],
        },
        "the sequence is read as the program and its arguments, spawned with no shell"
    );
    assert_eq!(
        maintain.command.argv(),
        ["scripts/maintain-slot.sh", "--flag"]
    );
    // The two public fields, read directly: the first element of the sequence is the
    // program and *only* the rest are its arguments — the split a spawn depends on,
    // and the one a consumer reads by name.
    assert_eq!(maintain.command.program, "scripts/maintain-slot.sh");
    assert_eq!(maintain.command.args, ["--flag"]);
    let direct: MaintenanceCommand = yaml("[\"scripts/maintain-slot.sh\", \"--flag\"]")
        .expect("a command deserializes from the sequence a document spells");
    assert_eq!(
        direct.program, "scripts/maintain-slot.sh",
        "the first element is the program"
    );
    assert_eq!(
        direct.args,
        ["--flag"],
        "and the remaining elements are its arguments, none of them dropped"
    );
    assert_eq!(
        serde_json::to_value(&direct).expect("it serializes"),
        serde_json::Value::Array(
            ["scripts/maintain-slot.sh", "--flag"]
                .into_iter()
                .map(serde_json::Value::from)
                .collect()
        ),
        "and serializing reconstructs [program, ...args]"
    );
    let single: MaintenanceCommand =
        yaml("[\"make\"]").expect("a program with no arguments is a command");
    assert_eq!(single.program, "make");
    assert!(single.args.is_empty(), "no arguments is no arguments");
    // A sequence that is not empty and still names nothing to spawn is the same
    // absence spelled a second way, and is refused at the same boundary.
    let nameless = yaml::<MaintenanceCommand>("[\"\", \"--all\"]")
        .expect_err("an empty program is nothing to spawn");
    assert!(
        nameless.to_string().contains(
            "maintain.command names an empty program: its first element is the program to run"
        ),
        "the refusal names the key: {nameless}"
    );
    let empty_argument: MaintenanceCommand =
        yaml("[\"make\", \"\"]").expect("a program is entitled to an empty argument");
    assert_eq!(
        empty_argument.args,
        [""],
        "only the program is held non-empty"
    );
    assert_eq!(maintain.timeout, "30m".parse::<Span>().expect("a span"));
    assert_eq!(
        maintain.timeout.as_duration(),
        std::time::Duration::from_secs(30 * 60)
    );

    // Round trip: what this build writes is what it read, with the absent keys
    // written as the values the amendment says they default to.
    let written = serde_saphyr::to_string(&file).expect("it serializes");
    let reread: WorkspacesFile = yaml(&written).expect("it reads back");
    assert_eq!(reread, file);
    let as_value: serde_json::Value = yaml(&written).expect("YAML");
    assert_eq!(
        as_value["default"]["overflow"],
        serde_json::Value::from("unlimited")
    );
    assert_eq!(as_value["rules"][0]["overflow"], serde_json::Value::from(4));
    assert_eq!(
        as_value["rules"][0]["maintain"]["timeout"],
        serde_json::Value::from("30m")
    );
    assert_eq!(
        as_value["rules"][0]["maintain"]["command"],
        serde_json::Value::Array(
            ["scripts/maintain-slot.sh", "--flag"]
                .into_iter()
                .map(serde_json::Value::from)
                .collect()
        ),
        "a command is written back as the sequence the host wrote"
    );

    // An argv with nothing to spawn is refused where the document is read, naming the
    // key the operator edits, rather than reaching a policy that resolves to it.
    let empty = yaml::<WorkspacesFile>("version: 1\ndefault: {maintain: {command: []}}\n")
        .expect_err("an empty command is not a command");
    assert!(
        empty.to_string().contains(
            "maintain.command is an empty list: name the program to run and its arguments"
        ),
        "the refusal names the key: {empty}"
    );
    assert!(
        yaml::<WorkspacesFile>("version: 1\ndefault: {maintain: {command: [\"\"]}}\n",)
            .expect_err("nor is a document naming an empty program")
            .to_string()
            .contains("maintain.command names an empty program"),
        "a document naming an empty program is refused where it is read"
    );

    // A document with only a version is the shipped default whole: every rule
    // field is optional and so is `default:` itself.
    let bare: WorkspacesFile = yaml("version: 1\n").expect("a bare file");
    assert_eq!(bare.default, WorkspaceDefault::default());
    assert!(bare.rules.is_empty());
    let unset: WorkspacesFile =
        yaml("version: 1\nrules:\n  - match: {name: x}\n    maintain: {command: [make, clean]}\n")
            .expect("a maintenance with no timeout");
    assert_eq!(
        unset.rules[0]
            .maintain
            .as_ref()
            .expect("maintenance")
            .timeout,
        onevcs::workspaces::DEFAULT_MAINTAIN_TIMEOUT
            .parse::<Span>()
            .expect("the shipped bound is a span"),
        "a maintenance naming no timeout gets the documented default"
    );
}

#[test]
fn a_span_is_digits_then_one_unit_letter_and_everything_else_is_refused_by_name() {
    for (text, seconds) in [
        ("7d", 7 * 86_400),
        ("36h", 36 * 3_600),
        ("90m", 90 * 60),
        ("600s", 600),
        ("1s", 1),
    ] {
        let span: Span = text
            .parse()
            .unwrap_or_else(|e| panic!("{text} is a span: {e}"));
        assert_eq!(span.as_duration(), std::time::Duration::from_secs(seconds));
        assert_eq!(span.to_string(), text, "a span displays as it was written");
        assert_eq!(
            serde_json::to_value(span).expect("serializes"),
            json!(text),
            "a span serializes as that string"
        );
        let back: Span = serde_json::from_value(json!(text)).expect("deserializes");
        assert_eq!(back, span);
    }
    for (refused, why) in [
        ("0s", "zero"),
        ("00m", "zero"),
        ("7 d", "space"),
        ("7", "no unit"),
        ("7w", "unit letter"),
        ("1h30m", "more than one unit"),
        ("1.5h", "whole number"),
        ("-7d", "signed"),
        ("+7d", "signed"),
        ("", "empty"),
        ("d", "no number"),
        ("99999999999999999999s", "too large"),
    ] {
        let error = refused
            .parse::<Span>()
            .expect_err(&format!("{refused:?} is not a span"));
        assert!(
            error.contains(&format!("{refused:?}")) || refused.is_empty(),
            "the refusal of {refused:?} names what it refused: {error}"
        );
        assert!(
            error.contains(why),
            "the refusal of {refused:?} says why ({why}): {error}"
        );
        assert!(
            error.contains("s, m, h or d"),
            "the refusal of {refused:?} states the grammar: {error}"
        );
        assert!(
            serde_json::from_value::<Span>(json!(refused)).is_err(),
            "{refused:?} does not deserialize either"
        );
    }
}

#[test]
fn a_bound_is_unlimited_or_an_integer_in_every_spelling() {
    assert_eq!("unlimited".parse::<Bound>(), Ok(Bound::Unlimited));
    assert_eq!("4".parse::<Bound>(), Ok(Bound::Bounded(4)));
    assert_eq!("0".parse::<Bound>(), Ok(Bound::Bounded(0)));
    for refused in ["", "-1", "four", "1.5", "Unlimited"] {
        let error = refused.parse::<Bound>().expect_err("not a bound");
        assert!(error.contains("unlimited"), "{error}");
    }
    assert_eq!(Bound::Unlimited.to_string(), "unlimited");
    assert_eq!(Bound::Bounded(4).to_string(), "4");
    assert_eq!(
        serde_json::to_value(Bound::Unlimited).expect("serializes"),
        json!("unlimited")
    );
    assert_eq!(
        serde_json::to_value(Bound::Bounded(4)).expect("serializes"),
        json!(4)
    );
    assert_eq!(
        serde_json::from_value::<Bound>(json!("unlimited")).expect("reads"),
        Bound::Unlimited
    );
    assert_eq!(
        serde_json::from_value::<Bound>(json!(4)).expect("reads"),
        Bound::Bounded(4)
    );
    assert!(serde_json::from_value::<Bound>(json!(-1)).is_err());
    assert!(serde_json::from_value::<Bound>(json!(u64::MAX)).is_err());
    assert!(Bound::Unlimited.admits(u32::MAX));
    assert!(Bound::Bounded(2).admits(1));
    assert!(!Bound::Bounded(2).admits(2));
    assert_eq!(Bound::Bounded(4).headroom(1), Bound::Bounded(3));
    assert_eq!(Bound::Bounded(1).headroom(5), Bound::Bounded(0));
    assert_eq!(Bound::Unlimited.headroom(5), Bound::Unlimited);
}

#[test]
fn the_amendment_declares_the_pool_surface_it_added() {
    // Built from outside the crate with every field named, which is the half a
    // compiler checks; the amendment is then held to declaring each of them.
    let capacity = WorkspaceCapacity {
        waiting_on: None,
        identity: "github.com/nickderobertis/onevcs".to_owned(),
        pool: 2,
        slots: 2,
        idle: 1,
        in_use: 1,
        maintaining: 0,
        overflow: Bound::Bounded(4),
        overflow_in_use: 0,
        admits: Bound::Bounded(5),
        admitted: true,
        ineligible: Vec::new(),
    };
    let status = PoolStatus {
        maintenance: onevcs::repository_config::MaintenanceSource::Undeclared {
            looked_in: PathBuf::from("/checkout"),
        },
        capacity: capacity.clone(),
        slots: vec![
            SlotStatus {
                number: 1,
                path: PathBuf::from("/state/workspaces/identity/pool/1"),
                execution_checkout: PathBuf::from("/checkouts/onevcs"),
                state: SlotState::InUse {
                    session: SessionToken("s-1".to_owned()),
                },
                last_maintained: Some("2026-09-19T10:00:00.000Z".to_owned()),
                last_outcome: Some(MaintenanceOutcome::Succeeded),
            },
            SlotStatus {
                number: 2,
                path: PathBuf::from("/state/workspaces/identity/pool/2"),
                execution_checkout: PathBuf::from("/checkouts/onevcs"),
                state: SlotState::Idle,
                last_maintained: None,
                last_outcome: None,
            },
        ],
    };
    let report = PruneReport {
        removed: vec![2],
        kept: vec![(1, "session s-1 is working in it".to_owned())],
    };
    let request = SessionRequest {
        placement: onevcs::Placement::Shared,
        resume_bundle: None,
        worktree_of: None,
        repo: "onevcs".to_owned(),
        branch: None,
        branch_name: None,
        branch_prefix: None,
        base: None,
        execution_checkout: None,
        pool: Some(0),
        overflow: Some(Bound::Unlimited),
        labels: Default::default(),
        refuse_conflicts: false,
        caller_merges_base: false,
    };
    assert_eq!(
        serde_json::to_value(&request).expect("serializes")["overflow"],
        json!("unlimited")
    );
    let json = serde_json::to_value(&status).expect("a status serializes");
    assert_eq!(json["capacity"]["overflow"], json!(4));
    assert_eq!(json["capacity"]["admits"], json!(5));
    assert_eq!(
        json["slots"][0]["state"],
        json!({"state": "in-use", "session": "s-1"}),
        "a slot's state is tagged `state`, so a consumer reads one key"
    );
    assert_eq!(json["slots"][1]["state"], json!({"state": "idle"}));
    assert_eq!(json["slots"][0]["last_outcome"], json!("succeeded"));
    assert_eq!(
        serde_json::to_value(SlotState::Maintaining {
            pid: 7,
            since: "2026-09-19T10:00:00.000Z".to_owned(),
        })
        .expect("serializes"),
        json!({"state": "maintaining", "pid": 7, "since": "2026-09-19T10:00:00.000Z"})
    );
    assert_eq!(
        serde_json::to_value(SlotState::Broken {
            reason: "its clone is missing".to_owned(),
        })
        .expect("serializes"),
        json!({"state": "broken", "reason": "its clone is missing"})
    );
    assert!(
        json["capacity"].get("ineligible").is_none(),
        "an empty `ineligible` is omitted, so a consumer that predates it reads the same object"
    );
    let reread: PoolStatus = serde_json::from_value(json).expect("a status reads back");
    assert_eq!(reread, status);
    // Each reason, spelled as the amendment spells it, and read back.
    let listed = WorkspaceCapacity {
        ineligible: vec![
            IneligibleSlot {
                number: 1,
                reason: Ineligibility::OtherLender {
                    execution_checkout: PathBuf::from("/abs"),
                },
            },
            IneligibleSlot {
                number: 2,
                reason: Ineligibility::HeldByProcess { pids: vec![7] },
            },
            IneligibleSlot {
                number: 3,
                reason: Ineligibility::Broken {
                    detail: "its clone is missing".to_owned(),
                },
            },
            IneligibleSlot {
                number: 4,
                reason: Ineligibility::NoLender {
                    detail: "its record is malformed".to_owned(),
                },
            },
        ],
        ..capacity.clone()
    };
    let spelled = serde_json::to_value(&listed).expect("a capacity serializes");
    for (index, reason) in [
        "{\"kind\": \"other-lender\", \"execution_checkout\": \"/abs\"}",
        "{\"kind\": \"held-by-process\", \"pids\": [N]}",
        "{\"kind\": \"broken\", \"detail\": \"…\"}",
        "{\"kind\": \"no-lender\", \"detail\": \"…\"}",
    ]
    .iter()
    .enumerate()
    {
        assert!(
            regions().0.contains(&format!("`{reason}`")),
            "the amendment spells the reason {reason}"
        );
        let kind = spelled["ineligible"][index]["reason"]["kind"]
            .as_str()
            .expect("a reason is tagged `kind`");
        assert!(
            reason.contains(&format!("\"{kind}\"")),
            "{kind} is spelled {reason}"
        );
    }
    assert_eq!(
        spelled["ineligible"][1],
        json!({"number": 2, "reason": {"kind": "held-by-process", "pids": [7]}})
    );
    assert_eq!(
        serde_json::from_value::<WorkspaceCapacity>(spelled).expect("reads back"),
        listed
    );
    assert_eq!(
        serde_json::to_value(&report).expect("a report serializes"),
        json!({"removed": [2], "kept": [[1, "session s-1 is working in it"]]})
    );

    // The three spellings of a maintenance outcome, exactly as the stored shape
    // declares them.
    for (outcome, spelled) in [
        (MaintenanceOutcome::Succeeded, json!("succeeded")),
        (
            MaintenanceOutcome::Failed { exit: Some(2) },
            json!({"failed": {"exit": 2}}),
        ),
        (
            MaintenanceOutcome::Failed { exit: None },
            json!({"failed": {"exit": null}}),
        ),
        (MaintenanceOutcome::TimedOut, json!("timed-out")),
    ] {
        assert_eq!(serde_json::to_value(outcome).expect("serializes"), spelled);
        assert_eq!(
            serde_json::from_value::<MaintenanceOutcome>(spelled).expect("reads"),
            outcome
        );
    }
    let error = Error::PoolExhausted {
        reason: "no session of x can be placed now".to_owned(),
    };
    assert!(error
        .to_string()
        .starts_with("pool exhausted: no session of x can be placed now"));
    assert_eq!(
        FailureKind::of(&error),
        FailureKind::Invalid,
        "a pool refusal is not a publication failure, so the fixed vocabulary has no kind for it"
    );

    // The stored slot record, held to the shape the amendment declares for the next
    // verb to fill.
    let slot: Value = serde_json::from_str(&amendment_block_declaring("json", "\"maintaining\""))
        .expect("the slot record fixture is JSON");
    assert_eq!(slot["version"], json!(1));
    assert_eq!(slot["number"], json!(1));
    assert_eq!(slot["maintaining"], Value::Null);
    assert_eq!(slot["last_maintained"], Value::Null);
    assert_eq!(slot["last_outcome"], Value::Null);
    for key in ["identity", "execution_checkout", "created"] {
        assert!(slot[key].is_string(), "slot.json carries {key}");
    }

    let declarations = amendment_declaring("pub struct WorkspacesFile");
    for declared in [
        "pub struct Span { .. }",
        "impl Span { pub fn as_duration(&self) -> Duration; }",
        "pub enum Bound { Unlimited, Bounded(u32) }",
        "pub struct WorkspacesFile { pub version: u32, pub default: WorkspaceDefault,",
        "pub rules: Vec<WorkspaceRule> }",
        "pub struct WorkspaceDefault { pub pool: u32, pub overflow: Bound, pub delete: Vec<PathBuf>,",
        "pub maintain: Option<Maintenance> }",
        "pub struct WorkspaceRule { pub r#match: rules::RuleMatch, pub pool: Option<u32>,",
        "pub overflow: Option<Bound>, pub delete: Option<Vec<PathBuf>>,",
        "pub struct Maintenance { pub command: MaintenanceCommand, pub timeout: Span }",
        "pub struct MaintenanceCommand { pub program: String, pub args: Vec<String> }",
        "pub pool: Option<u32>, pub overflow: Option<Bound> }",
        "Error::PoolExhausted { reason: String }",
        "pub fn workspace_capacity(request: &SessionRequest) -> Result<WorkspaceCapacity>;",
        "pub struct WorkspaceCapacity { pub identity: String, pub pool: u32, pub slots: u32,",
        "pub idle: u32, pub in_use: u32, pub maintaining: u32, pub overflow: Bound,",
        "pub overflow_in_use: u32, pub admits: Bound,",
        "pub admitted: bool,",
        "pub ineligible: Vec<IneligibleSlot> }",
        "pub struct IneligibleSlot { pub number: u32, pub reason: Ineligibility }",
        "pub enum Ineligibility { OtherLender { execution_checkout: PathBuf },",
        "HeldByProcess { pids: Vec<u32> }, Broken { detail: String }, NoLender { detail: String } }",
        "pub fn pool_status(repo: &str) -> Result<PoolStatus>;",
        "pub struct PoolStatus { pub capacity: WorkspaceCapacity, pub slots: Vec<SlotStatus>, pub maintenance: MaintenanceSource }",
        "pub struct SlotStatus { pub number: u32, pub path: PathBuf, pub execution_checkout: PathBuf,",
        "pub state: SlotState, pub last_maintained: Option<String>,",
        "pub last_outcome: Option<MaintenanceOutcome> }",
        "pub enum SlotState { Idle, InUse { session: SessionToken },",
        "Maintaining { pid: u32, since: String }, Broken { reason: String } }",
        "pub enum MaintenanceOutcome { Succeeded, Failed { exit: Option<i32> }, TimedOut }",
        "pub fn pool_prune(repo: &str) -> Result<PruneReport>;",
        "pub struct PruneReport { pub removed: Vec<u32>, pub kept: Vec<(u32, String)> }",
        "pub fn first_matching(criteria: &[RuleMatch], repo: &str) -> Result<Option<usize>>;",
    ] {
        assert!(
            declarations.contains(declared),
            "the amendment no longer declares: {declared}"
        );
    }
    // The exit code the amendment fixes for the refusal, stated where a reader looks
    // for exit codes.
    assert!(
        regions().0.contains("`session open` exits 4 on it"),
        "the amendment states the exit code session open answers a pool refusal with"
    );
    // And the additive event fields, on the lines a reader of the stream reads.
    for spelled in [
        "`{\"kind\": \"slot\", \"slot\": N, \"created\": bool}`",
        "`{\"kind\": \"run-root\"}`",
        "`returned: {\"slot\": N}`",
    ] {
        assert!(
            regions().0.contains(spelled),
            "the amendment spells the event field {spelled}"
        );
    }
}

#[test]
fn the_amendment_declares_the_maintain_surface_it_added() {
    // Built from outside the crate with every field and variant named, which is the
    // half a compiler checks; the amendment is then held to declaring each of them,
    // and the wire spellings to what it says they are.
    let report = MaintainReport {
        identities: vec![
            IdentityMaintenance {
                identity: "github.com/nickderobertis/onevcs".to_owned(),
                outcome: IdentityOutcome::Slots(vec![
                    SlotMaintenance {
                        number: 1,
                        outcome: SlotOutcome::NotDue {
                            last_maintained: "2026-09-19T10:00:00.000Z".to_owned(),
                        },
                    },
                    SlotMaintenance {
                        number: 2,
                        outcome: SlotOutcome::InUse {
                            session: SessionToken("s-1".to_owned()),
                        },
                    },
                    SlotMaintenance {
                        number: 3,
                        outcome: SlotOutcome::Unavailable {
                            holder: "a process is still working inside it: pid 9".to_owned(),
                        },
                    },
                    SlotMaintenance {
                        number: 4,
                        outcome: SlotOutcome::Broken {
                            reason: "its clone is missing".to_owned(),
                        },
                    },
                    SlotMaintenance {
                        number: 5,
                        outcome: SlotOutcome::Ran {
                            outcome: MaintenanceOutcome::Failed { exit: Some(3) },
                            duration_ms: 1_200,
                            log: Some(ArtifactId("a-1".to_owned())),
                            disk: None,
                        },
                    },
                ]),
            },
            IdentityMaintenance {
                identity: "github.com/nickderobertis/onepipeline".to_owned(),
                outcome: IdentityOutcome::NoMaintainCommand,
            },
            IdentityMaintenance {
                identity: "github.com/nickderobertis/onejudge".to_owned(),
                outcome: IdentityOutcome::NoSlots,
            },
            IdentityMaintenance {
                identity: "github.com/nickderobertis/onemessagebus".to_owned(),
                outcome: IdentityOutcome::Claimed { by_pid: 7 },
            },
        ],
    };
    let json = serde_json::to_value(&report).expect("a report serializes");
    assert_eq!(
        json["identities"][0]["outcome"]["slots"],
        json!([
            {"number": 1, "outcome": {"not-due": {"last_maintained": "2026-09-19T10:00:00.000Z"}}},
            {"number": 2, "outcome": {"in-use": {"session": "s-1"}}},
            {"number": 3, "outcome": {"unavailable": {
                "holder": "a process is still working inside it: pid 9"}}},
            {"number": 4, "outcome": {"broken": {"reason": "its clone is missing"}}},
            {"number": 5, "outcome": {"ran": {
                "outcome": {"failed": {"exit": 3}}, "duration_ms": 1200, "log": "a-1", "disk": null}}},
        ]),
        "a slot's outcome is externally tagged in kebab case, as the amendment spells it"
    );
    assert_eq!(
        json["identities"][1]["outcome"],
        json!("no-maintain-command")
    );
    assert_eq!(json["identities"][2]["outcome"], json!("no-slots"));
    assert_eq!(
        json["identities"][3]["outcome"],
        json!({"claimed": {"by_pid": 7}})
    );
    let reread: MaintainReport = serde_json::from_value(json).expect("a report reads back");
    assert_eq!(reread, report);

    let declarations = amendment_declaring("pub fn pool_maintain");
    for declared in [
        "pub fn pool_maintain(scope: Scope, older_than: Option<Span>) -> Result<MaintainReport>;",
        "pub struct MaintainReport { pub identities: Vec<IdentityMaintenance> }",
        "pub struct IdentityMaintenance { pub identity: String, pub outcome: IdentityOutcome }",
        "pub enum IdentityOutcome {",
        "NoMaintainCommand,",
        "NoSlots,",
        "Claimed { by_pid: u32 },",
        "Slots(Vec<SlotMaintenance>) }",
        "pub struct SlotMaintenance { pub number: u32, pub outcome: SlotOutcome }",
        "pub enum SlotOutcome {",
        "NotDue { last_maintained: String },",
        "InUse { session: SessionToken },",
        "Unavailable { holder: String },",
        "Broken { reason: String },",
        "Ran { outcome: MaintenanceOutcome, duration_ms: u64, log: Option<ArtifactId>, disk: Option<SlotDisk> } }",
    ] {
        assert!(
            declarations.contains(declared),
            "the amendment no longer declares: {declared}"
        );
    }
    // The verb, its exit codes and the one-slot rule, stated where a reader looks.
    let usage = usage_in(&regions().0)
        .into_iter()
        .find(|block| block.contains("pool maintain"))
        .expect("the amendment spells the maintain verb");
    assert_eq!(
        usage.trim(),
        "onevcs pool maintain [REPO] [--older-than SPAN] [--json]"
    );
    let amendments = regions().0;
    for stated in [
        "**`0`** when nothing ran or every command succeeded",
        "**`1`** when any ran command failed or timed out",
        "**`2`** for",
        "**At most one slot per identity at a time**",
        "**`onevcs` holds no schedule**",
        "**`last_maintained` records the attempt**",
    ] {
        assert!(
            amendments.contains(stated),
            "the amendment no longer states: {stated}"
        );
    }
}

#[test]
fn the_readme_spells_the_pool_verbs_and_the_refusal_as_the_amendment_does() {
    // The README's tour of the pool restates two things the amendment fixes — the
    // spelling of the two verbs and the exit code the refusal answers — so this holds
    // the copy to its source: a verb respelled in one document and not the other is
    // a user typing a command that does not exist.
    // The README wraps its prose, so it is compared with its line breaks folded.
    let readme = repo_file("README.md")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let usage = usage_in(&regions().0)
        .into_iter()
        .find(|block| block.contains("pool status"))
        .expect("the amendment spells the pool verbs");
    let verbs: Vec<String> = usage
        .lines()
        .find(|line| line.starts_with("onevcs pool "))
        .expect("the pool verbs share one usage line")
        .split(" | ")
        .map(|verb| {
            verb.trim()
                .strip_prefix("onevcs ")
                .unwrap_or(verb.trim())
                .to_owned()
        })
        .collect();
    assert_eq!(verbs.len(), 2, "two pool verbs: {verbs:?}");
    for verb in verbs {
        assert!(
            readme.contains(&format!("onevcs {verb}")),
            "the README no longer spells `onevcs {verb}` as the amendment does"
        );
    }
    // The third pool verb has a usage block of its own, in the amendment that added it.
    let maintain = usage_in(&regions().0)
        .into_iter()
        .find(|block| block.contains("pool maintain"))
        .expect("the amendment spells the maintain verb");
    assert!(
        readme.contains(maintain.trim()),
        "the README no longer spells `{}` as the amendment does",
        maintain.trim()
    );
    assert!(
        regions().0.contains("`session open` exits 4 on it") && readme.contains("exit code `4`"),
        "the amendment and the README disagree about the code the refusal answers"
    );
    // The library paragraph names five reads and four spans; each name is one of the
    // two pool amendments declares as a `pub fn`, and each span is one `Span` reads.
    let declarations = format!(
        "{}\n{}",
        amendment_declaring("pub struct WorkspacesFile"),
        amendment_declaring("pub fn pool_maintain")
    );
    let paragraph = readme
        .split("The library forms of the pool are ")
        .nth(1)
        .expect("the README tours the pool's library forms")
        .split("host files use.")
        .next()
        .expect("the tour ends where it says what first_matching matches by");
    let mut names = 0;
    for spelled in paragraph.split('`').skip(1).step_by(2) {
        let name = spelled.split('(').next().unwrap_or(spelled);
        if name.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
            names += 1;
            assert!(
                declarations.contains(&format!("pub fn {name}(")),
                "the README names `{name}`, which the amendment does not declare"
            );
        } else if name.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            assert!(
                name.parse::<Span>().is_ok(),
                "the README spells `{name}` as a span, and it is not one"
            );
        }
    }
    assert_eq!(names, 5, "the README names the five library reads");
}

#[test]
fn the_amendment_states_how_a_refusal_that_captured_nothing_diagnoses_itself() {
    // The amendment is what an operator reads to know what a refusal owes them, and
    // the words it quotes are the words the code writes — so the two are reconciled
    // here rather than left to agree by memory. `tests/e2e/lifecycle.rs` drives the
    // behaviour through the compiled binary, over a push a signal terminates; this
    // holds the document to the statements that behaviour rests on.
    let amendments = regions().0.split_whitespace().collect::<Vec<_>>().join(" ");
    for sentence in [
        "Such a refusal now says that the merge path wrote nothing, and says how the push \
         itself ended",
        "Where a read of the push's own pipes stopped short, that failure is reported beside \
         it, so an answer this process could not read whole is never reported as one the \
         command never wrote",
        "A refusal that **did** capture output is reported exactly as before",
    ] {
        assert!(
            amendments.contains(sentence),
            "the empty-output refusal amendment no longer says: {sentence}"
        );
    }
    // …and the phrases it quotes are the ones the code composes. Read out of the
    // sources because both are private — the renderings are this build's answer and
    // not part of the surface, and widening the surface to reconcile them would be
    // the wrong repair.
    for (relative, quoted) in [
        (
            "crates/onevcs/src/publish.rs",
            "the merge path wrote nothing",
        ),
        ("crates/onevcs/src/git.rs", "exited with status {code}"),
        (
            "crates/onevcs/src/git.rs",
            "was terminated by signal {signal} ({name})",
        ),
        (
            "crates/onevcs/src/git.rs",
            "was terminated by signal {signal}",
        ),
    ] {
        assert!(
            repo_file(relative).contains(quoted),
            "{relative} no longer composes {quoted:?}, which the amendment quotes"
        );
    }
    // The kind and the code the amendment says are unchanged, asked of the type that
    // fixes them.
    assert_eq!(
        FailureKind::of(&Error::PushRejected {
            reason: String::new()
        }),
        FailureKind::PushRejected
    );
    assert_eq!(FailureKind::PushRejected.exit_code(), 1);
}

#[test]
fn the_amendment_states_the_once_per_read_reconciliation_of_a_late_merge() {
    // `tests/e2e/library.rs` drives all three reads over the in-memory host — a
    // publication that closes `checks-unsettled`, a merge the host performs
    // afterwards, and the `status`, `release status` and `publish` that meet it.
    // This holds the document to the rule those journeys prove.
    let amendments = regions().0.split_whitespace().collect::<Vec<_>>().join(" ");
    for sentence in [
        "**A `status`, a `release status` or a `publish` that meets a recorded change request \
         after such a close asks the host once.**",
        "this host recorded a change request for the branch, it asked the host to land it, and \
         no landing is recorded for it",
        "the publication checkout is fast-forwarded onto it, each automated release target's \
         baseline is captured at it, and the merge is written to the stream that opened the \
         change",
        "A change request the host reports open or closed-unmerged, and one the host cannot be \
         asked about at all, each leave the record exactly as it stands.",
        "`landing_status` asks nobody.",
    ] {
        assert!(
            amendments.contains(sentence),
            "the late-merge amendment no longer says: {sentence}"
        );
    }
    // The landing is recorded as a kind the contract already names, and the two
    // reads named above keep the signatures the contract fixes — which is what says
    // the host reaches `release status` without widening the surface.
    assert_eq!(
        serde_json::to_value(EventKind::ChangeMerged).expect("a kind serializes"),
        "change-merged"
    );
    let declared = amendment_declaring("pub fn release_status");
    for line in [
        "pub fn release_status(reference: &str, target: Option<&TargetName>) \
         -> Result<ReleaseStatus>;",
        "pub fn landing_status(reference: &str, repo: Option<&str>) -> Result<Landed>;",
    ] {
        assert!(
            declared.contains(line),
            "the release amendment no longer declares: {line}"
        );
    }
}

#[test]
fn the_amendment_gives_an_unresolvable_reference_its_own_kind_and_moves_no_output() {
    // A consumer falling back from one spelling of a reference to another routes on
    // the kind; an operator reads exactly what they read before. Both halves are the
    // amendment's, so both are held to it here — and `tests/e2e/library.rs` and
    // `tests/e2e/accounting.rs` drive the library read and the binary over a
    // reference nothing answers to.
    let declared = amendment_declaring("Error::UnresolvableReference");
    assert!(
        declared.contains("Error::UnresolvableReference { reference: String, reason: String }"),
        "the amendment no longer declares the variant: {declared}"
    );
    let amendments = regions().0.split_whitespace().collect::<Vec<_>>().join(" ");
    for sentence in [
        "`release_status` answers a reference naming no work this host knows with \
         `Error::UnresolvableReference` rather than `Error::Invalid`",
        "**A consumer that falls back from one spelling of a reference to another has to \
         fire on exactly this case, and never on an I/O failure or a host that refused.**",
        "**Nothing an operator sees moves.**",
        "So every command's output and exit status for this case is what it was, exit code \
         `2` included",
        "**It is answered at four refusals and nowhere else**, which are the four ways a \
         reference can name no work here",
        "**A record this host holds and cannot read is not a reference this host cannot \
         resolve**",
        "a change-request URL whose recorded stream names no branch, or names a branch git \
         would not accept, keeps `Error::Invalid`. So does a reference resolving to work in \
         *another* repository than the one asked about — it named work this host knows.",
    ] {
        assert!(
            amendments.contains(sentence),
            "the unresolvable-reference amendment no longer says: {sentence}"
        );
    }

    // What the amendment fixes about the rendering and the code, asked of the types
    // rather than of the prose: the same prefix `Invalid` renders under, and the kind
    // that fixes the exit code at 2.
    let unresolvable = Error::UnresolvableReference {
        reference: "feature/nobody-holds-this".to_owned(),
        reason: "\"feature/nobody-holds-this\" names no work this host knows".to_owned(),
    };
    assert_eq!(
        unresolvable.to_string(),
        Error::Invalid {
            reason: "\"feature/nobody-holds-this\" names no work this host knows".to_owned(),
        }
        .to_string(),
        "the refusal an operator reads is the one they read before"
    );
    assert_eq!(
        FailureKind::of(&unresolvable),
        FailureKind::Invalid,
        "an unresolvable reference is not a publication failure, so the fixed vocabulary has no \
         kind of its own for it"
    );
    assert_eq!(
        FailureKind::of(&unresolvable).exit_code(),
        2,
        "the exit status for this case is the one `Invalid` has today"
    );
}

#[test]
fn the_amendment_states_that_one_torn_run_clone_is_a_finding_of_its_own() {
    // `tests/e2e/edges.rs` tears one run clone beside a healthy session and drives
    // `status`, `release status` and `session close` through the compiled binary.
    // This holds the document to the rule those journeys prove.
    let amendments = regions().0.split_whitespace().collect::<Vec<_>>().join(" ");
    for sentence in [
        "**An identity-wide `status`, `release status` or session-close read isolates a clone \
         git will not read, and goes on across the rest.**",
        "is reported as a per-session finding naming the clone, the session whose run clone \
         it is where a record says so, and what git said about it",
        "`release status` answers *not answered*, naming the torn clone, rather than \
         `not-landed`",
        "**A landed session whose disposable clone git will not read closes from its landing \
         record.**",
        "A session with no landing record still refuses, with git's own words",
        "`session-closed` gains, on a close taken from the landing record, `landed` (the \
         landing commit), `unreadable_clone` (what git said) and the existing `retained` \
         naming the clone left in place.",
    ] {
        assert!(
            amendments.contains(sentence),
            "the torn-clone amendment no longer says: {sentence}"
        );
    }
    // …and the words it quotes are the ones the code writes. Read out of the sources
    // because every one of them is private: the finding, the warning it is carried
    // by, and the two payload keys.
    for (relative, quoted) in [
        ("crates/onevcs/src/status.rs", "could not be read by git"),
        (
            "crates/onevcs/src/release.rs",
            "eprintln!(\"onevcs: warning: {said}\")",
        ),
        ("crates/onevcs/src/workspace.rs", "closed[\"landed\"]"),
        (
            "crates/onevcs/src/workspace.rs",
            "closed[\"unreadable_clone\"]",
        ),
    ] {
        assert!(
            repo_file(relative).contains(quoted),
            "{relative} no longer writes {quoted:?}, which the amendment states"
        );
    }
}

#[test]
fn the_amendment_states_that_unreadable_session_state_is_refused_rather_than_read_as_absence() {
    // `tests/e2e/holders.rs`, `tests/e2e/sweep.rs`, `tests/e2e/pool.rs` and
    // `tests/e2e/maintain.rs` drive the behaviour through the compiled binary, over a
    // session directory this host will not list and over a record it will not read.
    // This holds the document to the rule those journeys prove.
    let amendments = regions().0.split_whitespace().collect::<Vec<_>>().join(" ");
    for sentence in [
        "**A session directory that is there and will not list, and a record that is there and \
         will not load, are each refused, naming what could not be read**",
        "**A session directory that is not there is still an empty list**",
        "`session_holders`, `recoverable`, `pool_maintain`, `workspace_capacity`, `preserve` \
         and `session` each return `Err` rather than answering from, or acting on, part of a \
         listing",
        "`onevcs sweep` decides about the session records before it reclaims a single \
         workspace, `pool prune` and the shed refuse before a slot is removed, and the \
         reclamation of abandoned run roots refuses rather than reading no records as no open \
         sessions",
        "No signature moves, no type changes, and no new variant",
    ] {
        assert!(
            amendments.contains(sentence),
            "the unreadable-records amendment no longer says: {sentence}"
        );
    }
    // …and the naming it promises is naming the code does. Read out of the source
    // because both refusals are composed privately, through `error::at`, which is
    // what puts `cannot` in front of each action.
    for (relative, quoted) in [
        (
            "crates/onevcs/src/workspace.rs",
            "error::at(\"list the session records in\", &directory)",
        ),
        (
            "crates/onevcs/src/workspace.rs",
            "error::at(\"read the session record at\", &path)",
        ),
    ] {
        assert!(
            repo_file(relative).contains(quoted),
            "{relative} no longer composes {quoted:?}, which the amendment promises"
        );
    }
    // The signatures the amendment says do not move are the ones the contract fixes,
    // and the refusal is the code the contract already gives `Error::Invalid`.
    let declared = contract();
    for line in [
        "pub fn session_holders(repo: &str) -> Result<Vec<SessionHolder>>;",
        "pub fn workspace_capacity(request: &SessionRequest) -> Result<WorkspaceCapacity>;",
        "pub fn pool_maintain(scope: Scope, older_than: Option<Span>) -> Result<MaintainReport>;",
        "pub fn recoverable(scope: &Scope) -> Result<Vec<Recoverable>>;",
    ] {
        assert!(
            declared.contains(line),
            "the contract no longer declares {line}, which the amendment says is unmoved"
        );
    }
    assert_eq!(
        FailureKind::of(&Error::Invalid {
            reason: String::new()
        })
        .exit_code(),
        2,
        "the amendment names the code a refused listing exits with"
    );
}

/// The `branches.yml` example the branch-prefix amendment spells, as its own
/// document.
fn documented_branches() -> String {
    amendment_yaml_spelling("prefix: nick/")
}

#[test]
fn the_branch_prefix_fixture_parses_and_an_absent_key_is_the_shipped_default() {
    let file: onevcs::branches::BranchesFile =
        yaml(&documented_branches()).expect("the contract's branches file");
    assert_eq!(file.version, onevcs::branches::VERSION);
    assert_eq!(
        file.prefix, "nick/",
        "the example is the prefix the amendment's own words name"
    );
    // A document naming only its version is a host that adds nothing, which is the
    // whole of the shipped default — and what every host that never writes the file
    // resolves to.
    let bare: onevcs::branches::BranchesFile =
        yaml("version: 1\n").expect("a document naming only its version");
    assert_eq!(bare, onevcs::branches::BranchesFile::default());
    assert!(bare.prefix.is_empty());
    // And it round-trips as the operator wrote it, which is what keeps a build that
    // rewrote the file from putting a prefix into one that had none.
    assert_eq!(
        serde_saphyr::to_string(&bare).expect("the shipped default serializes"),
        "version: 1\n"
    );
}

#[test]
fn the_branch_prefix_amendment_names_the_environment_layer_and_the_file_it_reads() {
    let amendments = regions().0;
    assert!(
        amendments.contains(onevcs::branches::PREFIX_ENV),
        "the amendment must name the environment variable this build reads, which is {}",
        onevcs::branches::PREFIX_ENV
    );
    let path = onevcs::branches::default_path().expect("this host resolves a state root");
    let spelled = path
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .expect("the branches file has a name");
    assert!(
        amendments.contains(&format!("$ONEVCS_HOME/{spelled}")),
        "the amendment must name where this build reads the file, which is \
         $ONEVCS_HOME/{spelled}"
    );
    // The file is read by its own loader, beside the other host files rather than
    // inside one of them — which is the placement the amendment states the reason
    // for, and the reason an older build sharing the host is unaffected.
    for sibling in ["rules.yml", "releases.yml", "workspaces.yml"] {
        assert!(
            amendments.contains(sibling),
            "the amendment must say which siblings the branches file sits beside; \
             {sibling} is missing"
        );
    }
}

#[test]
fn the_branch_prefix_amendment_declares_the_surface_it_added() {
    let declarations = amendment_declaring("SessionRequest  pub branch_name");
    for declared in [
        "SessionRequest  pub branch_name: Option<String>",
        "SessionRequest  pub branch_prefix: Option<String>",
        "pub const VERSION: u32 = 1;",
        "pub const PREFIX_ENV: &str = \"ONEVCS_BRANCH_PREFIX\";",
        "pub struct BranchesFile { pub version: u32, pub prefix: String }",
        "pub fn default_path() -> Result<PathBuf>;",
    ] {
        assert!(
            declarations.contains(declared),
            "the amendment no longer declares: {declared}"
        );
    }
}

#[test]
fn the_branch_prefix_amendment_spells_exactly_the_flags_session_open_takes() {
    // `every_flag_the_contract_spells_exists_on_the_command_that_takes_it` asks
    // whether a documented flag exists on *some* command, and `--branch` exists on
    // several — so this block is held to `session open`'s own parser in both
    // directions, the way the labels amendment's is.
    // The block that spells `session open` and nothing else: the labels amendment's
    // block also opens with that verb, and carries `session holders` beside it.
    let usage = usage_in(&regions().0)
        .into_iter()
        .find(|body| {
            body.contains("--branch-name")
                && body
                    .lines()
                    .all(|line| line.starts_with("onevcs session open "))
        })
        .expect("the branch-prefix amendment spells the `session open` usage on its own");
    assert_eq!(
        spelled_flags(&usage),
        parser_flags(&["session", "open"]),
        "the amendment's `session open` usage and the parser disagree about its flags"
    );
}

#[test]
fn the_two_new_request_fields_are_omitted_when_a_caller_names_neither() {
    // What makes this additive for a consumer already reading a serialized request:
    // a request that names neither is byte for byte the object it always was.
    assert_eq!(
        serde_json::to_value(SessionRequest {
            placement: onevcs::Placement::Shared,
            resume_bundle: None,
            worktree_of: None,
            repo: "onevcs".to_owned(),
            branch: None,
            branch_name: None,
            branch_prefix: None,
            base: None,
            execution_checkout: None,
            pool: None,
            overflow: None,
            labels: Default::default(),
            refuse_conflicts: false,
            caller_merges_base: false,
        })
        .expect("a session request serializes"),
        json!({"repo": "onevcs", "branch": null, "base": null, "execution_checkout": null})
    );
    // And both are carried when they are named, under the keys the amendment spells.
    let named = serde_json::to_value(SessionRequest {
        placement: onevcs::Placement::Shared,
        resume_bundle: None,
        worktree_of: None,
        repo: "onevcs".to_owned(),
        branch: None,
        branch_name: Some("ENG-123/aio-adopt-op".to_owned()),
        branch_prefix: Some("nick/".to_owned()),
        base: None,
        execution_checkout: None,
        pool: None,
        overflow: None,
        labels: Default::default(),
        refuse_conflicts: false,
        caller_merges_base: false,
    })
    .expect("a session request serializes");
    assert_eq!(named["branch_name"], json!("ENG-123/aio-adopt-op"));
    assert_eq!(named["branch_prefix"], json!("nick/"));
    // A document an older build wrote, and one a caller wrote naming neither, both
    // read back as a request asking for neither.
    let read: SessionRequest =
        serde_json::from_value(json!({"repo": "onevcs"})).expect("an older request reads");
    assert_eq!(read.branch_name, None);
    assert_eq!(read.branch_prefix, None);
}

/// The conflicted-open amendment's `Session` fixture, as the document it spells.
fn documented_conflicted_session() -> Value {
    serde_json::from_str(&amendment_block_declaring("json", "\"branch_tip\""))
        .expect("the conflicted-open amendment's fixture is JSON")
}

#[test]
fn the_conflicted_open_amendment_declares_the_surface_it_added() {
    // Built from outside with every field named, which is the half the compiler
    // checks: a field added, removed or renamed stops this compiling.
    let conflict = OpenConflict {
        paths: vec!["a.txt".to_owned()],
        base_commit: "4b825dc642cb6eb9a060e54bf8d69288fbee4904".to_owned(),
        branch_tip: "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391".to_owned(),
    };
    let declarations = amendment_declaring("SessionRequest  pub refuse_conflicts");
    for declared in [
        "SessionRequest  pub refuse_conflicts: bool",
        "Session         pub conflict: Option<OpenConflict>",
        "pub struct OpenConflict {",
        "pub paths: Vec<String>,",
        "pub base_commit: String,",
        "pub branch_tip: String,",
    ] {
        assert!(
            declarations.contains(declared),
            "the amendment no longer declares: {declared}"
        );
    }
    // The three fields are the three keys, under the names the amendment spells.
    assert_eq!(
        serde_json::to_value(&conflict).expect("a conflict serializes"),
        json!({
            "paths": ["a.txt"],
            "base_commit": "4b825dc642cb6eb9a060e54bf8d69288fbee4904",
            "branch_tip": "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391",
        })
    );
    let amendments = regions().0;
    assert!(
        amendments.contains("`session-opened` gains `conflict`"),
        "the amendment must name the key the opening event gains"
    );
}

#[test]
fn the_conflicted_open_fixture_reads_as_a_session_and_round_trips() {
    let fixture = documented_conflicted_session();
    let session: Session =
        serde_json::from_value(fixture.clone()).expect("the fixture reads as a session");
    let conflict = session
        .conflict
        .clone()
        .expect("the fixture carries a conflict");
    assert_eq!(conflict.paths, ["a.txt", "b.txt"]);
    assert_eq!(conflict.base_commit.len(), 40, "a full sha");
    assert_eq!(conflict.branch_tip.len(), 40, "a full sha");
    assert_eq!(
        serde_json::to_value(&session).expect("a session serializes"),
        fixture,
        "the fixture is exactly what this build prints"
    );

    // A session without one is the object it always was, and an older one reads as
    // carrying none.
    let clean = Session {
        conflict: None,
        ..session
    };
    let written = serde_json::to_value(&clean).expect("a session serializes");
    assert!(written.get("conflict").is_none(), "{written}");
    let read: Session = serde_json::from_value(written).expect("an older session reads");
    assert_eq!(read.conflict, None);
}

#[test]
fn refusing_conflicts_is_omitted_from_a_request_that_does_not_ask_for_it() {
    let request = |refuse_conflicts| SessionRequest {
        placement: onevcs::Placement::Shared,
        resume_bundle: None,
        worktree_of: None,
        repo: "onevcs".to_owned(),
        branch: None,
        branch_name: None,
        branch_prefix: None,
        base: None,
        execution_checkout: None,
        pool: None,
        overflow: None,
        labels: Default::default(),
        refuse_conflicts,
        caller_merges_base: false,
    };
    assert_eq!(
        serde_json::to_value(request(false)).expect("a session request serializes"),
        json!({"repo": "onevcs", "branch": null, "base": null, "execution_checkout": null})
    );
    assert_eq!(
        serde_json::to_value(request(true)).expect("a session request serializes")
            ["refuse_conflicts"],
        json!(true)
    );
    let read: SessionRequest =
        serde_json::from_value(json!({"repo": "onevcs"})).expect("an older request reads");
    assert!(
        !read.refuse_conflicts,
        "the default leaves the conflict in place"
    );
}

#[test]
fn the_conflicted_open_amendment_spells_exactly_the_flags_session_open_takes() {
    // The newest amendment's `session open` usage, held to the parser in both
    // directions the way the branch-prefix one is.
    let usage = usage_in(&regions().0)
        .into_iter()
        .rfind(|body| {
            body.contains("--refuse-conflicts")
                && body
                    .lines()
                    .all(|line| line.starts_with("onevcs session open "))
        })
        .expect("the conflicted-open amendment spells the `session open` usage on its own");
    assert_eq!(
        spelled_flags(&usage),
        parser_flags(&["session", "open"]),
        "the amendment's `session open` usage and the parser disagree about its flags"
    );
}

#[test]
fn the_caller_merges_base_amendment_declares_its_field_and_omits_it_when_unasked() {
    let declarations = amendment_declaring("SessionRequest  pub caller_merges_base");
    assert!(
        declarations.contains("SessionRequest  pub caller_merges_base: bool"),
        "the amendment no longer declares the field: {declarations}"
    );
    let request = |caller_merges_base| SessionRequest {
        placement: onevcs::Placement::Shared,
        resume_bundle: None,
        worktree_of: None,
        repo: "onevcs".to_owned(),
        branch: None,
        branch_name: None,
        branch_prefix: None,
        base: None,
        execution_checkout: None,
        pool: None,
        overflow: None,
        labels: Default::default(),
        refuse_conflicts: false,
        caller_merges_base,
    };
    // A request that does not ask is byte for byte the object it always was.
    assert_eq!(
        serde_json::to_value(request(false)).expect("a session request serializes"),
        json!({"repo": "onevcs", "branch": null, "base": null, "execution_checkout": null})
    );
    let asked = serde_json::to_value(request(true)).expect("a session request serializes");
    assert_eq!(asked["caller_merges_base"], json!(true));
    let round: SessionRequest = serde_json::from_value(asked).expect("it reads back");
    assert!(round.caller_merges_base);
    let read: SessionRequest =
        serde_json::from_value(json!({"repo": "onevcs"})).expect("an older request reads");
    assert!(
        !read.caller_merges_base,
        "the default asks the host as before"
    );

    let usage = usage_in(&regions().0)
        .into_iter()
        .rfind(|body| {
            body.contains("--caller-merges-base")
                && body
                    .lines()
                    .all(|line| line.starts_with("onevcs session open "))
        })
        .expect("the amendment spells the `session open` usage on its own");
    assert_eq!(
        spelled_flags(&usage),
        parser_flags(&["session", "open"]),
        "the amendment's `session open` usage and the parser disagree about its flags"
    );
}

/// The retirement amendment's `Retirement` fixture, as the document it spells.
fn documented_retirement() -> Value {
    serde_json::from_str(&amendment_block_declaring(
        "json",
        "\"superseded_by\": {\"branch\"",
    ))
    .expect("the retirement amendment's fixture is JSON")
}

#[test]
fn the_retirement_amendment_declares_the_surface_it_added() {
    // Built from outside with every field named, which is the half the compiler checks:
    // a field added, removed or renamed stops this compiling. The functions are named
    // as values of the declared types, so a signature that moved does too.
    let classify: fn(
        &Providers<'_>,
        &onevcs::RetirementQuery,
    ) -> onevcs::Result<onevcs::Retirement> = onevcs::classify_retirement;
    let retire: fn(&Providers<'_>, &onevcs::RetireRequest) -> onevcs::Result<onevcs::Retired> =
        onevcs::retire;
    let pass: fn(
        &Providers<'_>,
        &onevcs::RetirePass,
    ) -> onevcs::Result<onevcs::RetirementPassReport> = onevcs::retire_finished;
    let supersede: fn(&onevcs::Supersession) -> onevcs::Result<()> = onevcs::record_supersession;
    let _ = (classify, retire, pass, supersede);
    let _ = onevcs::RetirePass {
        scope: Scope::All,
        exclude: vec![onevcs::BranchRef {
            identity: "github.com/acme/project".to_owned(),
            branch: "feature/x".to_owned(),
        }],
        dry_run: true,
    };
    let _ = onevcs::RetireRequest {
        repo: None,
        branch: "feature/x".to_owned(),
        mode: onevcs::RetireMode::Reclaim,
        dry_run: false,
    };
    // Matched exhaustively, so a mode added or removed stops this compiling too.
    let _ = |mode: onevcs::RetireMode| match mode {
        onevcs::RetireMode::Lossless
        | onevcs::RetireMode::Reclaim
        | onevcs::RetireMode::Discard => (),
    };
    let _ = onevcs::RetirementQuery {
        repo: Some("project".to_owned()),
        branch: "feature/x".to_owned(),
    };
    let _ = onevcs::Supersession {
        repo: "project".to_owned(),
        branch: "feature/x".to_owned(),
        superseded_by: "feature/y".to_owned(),
        landing: "https://github.com/acme/project/pull/12".to_owned(),
        labels: BTreeMap::new(),
    };

    // …and the text is held to declaring each of them, which is what keeps it from
    // being a description of a surface that has since moved.
    let declarations = amendment_declaring("pub fn classify_retirement");
    for declared in [
        "pub struct BranchRef { pub identity: String, pub branch: String }",
        "pub struct RetirementQuery { pub repo: Option<String>, pub branch: String }",
        "pub enum RetireMode { Lossless, Reclaim, Discard }",
        "pub struct RetirePass { pub scope: Scope, pub exclude: Vec<BranchRef>, pub dry_run: bool }",
        "pub fn classify_retirement(providers: &Providers<'_>, query: &RetirementQuery) -> Result<Retirement>;",
        "pub fn retire(providers: &Providers<'_>, request: &RetireRequest) -> Result<Retired>;",
        "pub fn retire_finished(providers: &Providers<'_>, pass: &RetirePass) -> Result<RetirementPassReport>;",
        "pub fn record_supersession(supersession: &Supersession) -> Result<()>;",
        "pub enum RetirementClass { Retirable, SupersededWithChanges, Keep }",
        "pub enum BranchHolderKind { Checkout, Slot, RunClone, Origin }",
        "pub enum RetireOutcome { Retired, WouldRetire, AlreadyRetired, Kept, Incomplete }",
        "pub struct FailedHolder { pub kind: BranchHolderKind, pub location: String, pub error: String }",
        "pub struct RetirementPassReport { pub dry_run: bool, pub examined: Vec<Retired> }",
        "Recoverable      pub retirement: Option<Retirement>",
        "LandingEvidence  Retired { commit: Sha, proof: RetirementProof }",
    ] {
        assert!(
            declarations.contains(declared),
            "the retirement amendment no longer declares: {declared}"
        );
    }
    // Every word a reason or a class travels as is the one the amendment spells.
    for (reason, word) in [
        (
            onevcs::KeepReason::HeldByLiveSession,
            "held-by-live-session",
        ),
        (onevcs::KeepReason::Excluded, "excluded"),
        (onevcs::KeepReason::OpenChangeRequest, "open-change-request"),
        (
            onevcs::KeepReason::ClosedChangeRequest,
            "closed-change-request",
        ),
        (onevcs::KeepReason::CheckedOut, "checked-out"),
        (onevcs::KeepReason::DirtyWorktree, "dirty-worktree"),
        (
            onevcs::KeepReason::UnmergedUniqueCommits,
            "unmerged-unique-commits",
        ),
        (onevcs::KeepReason::Unknown, "unknown"),
        (onevcs::KeepReason::IsBase, "is-base"),
    ] {
        assert_eq!(reason.as_str(), word);
        assert_eq!(serde_json::to_value(reason).expect("a reason"), json!(word));
        assert!(
            regions().0.contains(&format!("`{word}`")),
            "the amendment does not spell the reason {word}"
        );
    }
}

#[test]
fn the_derivation_a_pass_reports_is_the_field_and_the_two_words_the_amendment_spells() {
    // ai-orchestrator's adoption reads `derivation` off every examined entry by that name
    // and those two words, so the entry the amendment spells is read into the type and
    // written back byte for byte, and each word is held to the text.
    let documented: Value = serde_json::from_str(&amendment_block_declaring(
        "json",
        "\"derivation\": \"reused\"",
    ))
    .expect("the verdict amendment's entry is JSON");
    let read: onevcs::Retired =
        serde_json::from_value(documented.clone()).expect("the amendment's entry reads");
    assert_eq!(read.derivation, onevcs::Derivation::Reused);
    assert_eq!(
        serde_json::to_value(&read).expect("an entry serializes"),
        documented
    );
    for (derivation, word) in [
        (onevcs::Derivation::Derived, "derived"),
        (onevcs::Derivation::Reused, "reused"),
    ] {
        assert_eq!(derivation.as_str(), word);
        assert_eq!(
            serde_json::to_value(derivation).expect("a derivation"),
            json!(word)
        );
        assert!(
            regions().0.contains(&format!("`{word}`")),
            "the amendment does not spell the derivation {word}"
        );
    }
    // A document written before the field existed reads as derived.
    let mut older = documented.clone();
    older
        .as_object_mut()
        .expect("an object")
        .remove("derivation");
    let read: onevcs::Retired = serde_json::from_value(older).expect("an older entry reads");
    assert_eq!(read.derivation, onevcs::Derivation::Derived);
    // …and the text declares the type and the member.
    let declarations = amendment_declaring("pub enum Derivation");
    for declared in [
        "pub enum Derivation { Derived, Reused }",
        "impl Derivation { pub fn as_str(self) -> &'static str; }",
        "Retired   pub derivation: Derivation",
    ] {
        assert!(
            declarations.contains(declared),
            "the verdict amendment no longer declares: {declared}"
        );
    }
    let text = regions().0;
    for spelled in [
        "`$ONEVCS_HOME/verdicts/`",
        "`registry.json` stays at version 6 and session records at version 3",
        "`git ls-remote --heads origin`",
    ] {
        assert!(
            text.contains(spelled),
            "the verdict amendment says {spelled}"
        );
    }
}

#[test]
fn the_retirement_json_the_amendment_spells_is_what_a_retirement_is_read_and_written_as() {
    // Two repositories read this object field by field, so the one the amendment spells
    // is read into the type and written back byte for byte — a field renamed on either
    // side, or one the type added without the text, fails here.
    let documented = documented_retirement();
    let read: onevcs::Retirement =
        serde_json::from_value(documented.clone()).expect("the amendment's retirement reads");
    assert_eq!(read.class, onevcs::RetirementClass::SupersededWithChanges);
    assert_eq!(
        serde_json::to_value(&read).expect("a retirement serializes"),
        documented
    );
    // Every key is written whatever it holds, `null` and `[]` included.
    let kept = onevcs::Retirement {
        class: onevcs::RetirementClass::Keep,
        reason: Some(onevcs::KeepReason::Unknown),
        proof: None,
        superseded_by: None,
        differing_paths: Vec::new(),
        content_free_commits: Vec::new(),
        holders: Vec::new(),
        ..read.clone()
    };
    let written = serde_json::to_value(&kept).expect("a retirement serializes");
    let keys = |value: &Value| -> BTreeSet<String> {
        value
            .as_object()
            .expect("an object")
            .keys()
            .cloned()
            .collect()
    };
    assert_eq!(keys(&written), keys(&documented));
    assert_eq!(written["reason"], "unknown");
    assert_eq!(written["proof"], Value::Null);
    assert_eq!(written["superseded_by"], Value::Null);
    // The three proofs, in the shapes the amendment lists.
    for (proof, spelled) in [
        (
            onevcs::RetirementProof::MergedChangeRequest {
                change_url: Url::parse("https://github.com/acme/project/pull/12").expect("a URL"),
                head: Sha("0f1e2d3c".to_owned()),
            },
            json!({"kind": "merged-change-request",
                   "change_url": "https://github.com/acme/project/pull/12", "head": "0f1e2d3c"}),
        ),
        (
            onevcs::RetirementProof::RecordedLanding {
                commit: Sha("0f1e2d3c".to_owned()),
            },
            json!({"kind": "recorded-landing", "commit": "0f1e2d3c"}),
        ),
        (
            onevcs::RetirementProof::ContentIdentical {
                base_commit: Sha("0f1e2d3c".to_owned()),
            },
            json!({"kind": "content-identical", "base_commit": "0f1e2d3c"}),
        ),
    ] {
        assert_eq!(serde_json::to_value(&proof).expect("a proof"), spelled);
        assert!(
            regions()
                .0
                .contains(&format!("\"kind\": \"{}\"", proof.kind())),
            "the amendment does not spell the proof {}",
            proof.kind()
        );
    }
    // A document whose fields contradict each other is refused where it is read.
    for contradiction in [
        json!({"class": "keep", "reason": null}),
        json!({"class": "retirable", "reason": null, "proof": null}),
        json!({"class": "superseded-with-changes", "reason": null, "superseded_by": null}),
    ] {
        let mut document = documented.clone();
        for (key, value) in contradiction.as_object().expect("an object") {
            document[key] = value.clone();
        }
        assert!(
            serde_json::from_value::<onevcs::Retirement>(document.clone()).is_err(),
            "a contradictory retirement read: {document}"
        );
    }
    // …and a row of `recoverable` carries it under the name the amendment gives it.
    let row: Value = json!({
        "identity": "github.com/acme/project",
        "branch": {"branch": "feature/first-try", "base": "main", "provenance": "complete"},
        "checkout": "/home/me/src/project",
        "stopped_because": "session s-1 closed without publishing",
        "recover_command": [],
        "retirement": documented,
    });
    let row: Recoverable = serde_json::from_value(row).expect("a row carrying a retirement reads");
    assert_eq!(row.retirement, Some(read));
}

#[test]
fn the_unknown_cause_amendment_declares_its_surface_and_the_json_and_line_it_spells() {
    // Built from outside with every field named, so a field added, removed or renamed
    // stops this compiling, and the accessor is named as a value of its declared type.
    let cause = onevcs::UnknownCause {
        operation: "copy".to_owned(),
        subject: "/home/me/src/project".to_owned(),
        error: "it could not be listed".to_owned(),
    };
    let accessor: fn(&onevcs::Retirement) -> Option<&onevcs::UnknownCause> =
        onevcs::Retirement::cause;
    let declarations = amendment_declaring("pub struct UnknownCause");
    for declared in [
        "pub struct UnknownCause { pub operation: String, pub subject: String, pub error: String }",
        "Retirement   pub cause: Option<UnknownCause>",
        "impl Retirement { pub fn cause(&self) -> Option<&UnknownCause>; }",
    ] {
        assert!(
            declarations.contains(declared),
            "the unknown-cause amendment no longer declares: {declared}"
        );
    }

    // The kept branch the amendment spells is read into the type and written back byte
    // for byte, with its cause where the accessor answers it.
    let documented: Value = serde_json::from_str(&amendment_block_declaring(
        "json",
        "\"cause\": {\"operation\"",
    ))
    .expect("the unknown-cause amendment's fixture is JSON");
    let read: onevcs::Retirement =
        serde_json::from_value(documented.clone()).expect("the amendment's retirement reads");
    assert_eq!(read.reason, Some(onevcs::KeepReason::Unknown));
    let said = accessor(&read).expect("a branch kept as unknown names its cause");
    assert_eq!(said.operation, "copy");
    assert_eq!(
        serde_json::to_value(&read).expect("a retirement serializes"),
        documented
    );

    // The line every rendering says it in is the one the amendment spells.
    let line = format!(
        "keep / unknown: copy failed for {}: {}",
        said.subject, said.error
    );
    assert_eq!(read.verdict(), line);
    assert!(
        regions()
            .0
            .contains(&format!("is {line}, which `onevcs retire`")),
        "the amendment does not spell the refusal line: {line}"
    );

    // A cause beside any other reason is refused where it is read…
    for (class, reason) in [
        ("keep", json!("unmerged-unique-commits")),
        ("keep", json!("held-by-live-session")),
    ] {
        let mut document = documented.clone();
        document["class"] = json!(class);
        document["reason"] = reason;
        assert!(
            serde_json::from_value::<onevcs::Retirement>(document.clone()).is_err(),
            "a cause beside another reason read: {document}"
        );
    }
    // …and so is a cause that names nothing.
    for key in ["operation", "subject", "error"] {
        let mut document = documented.clone();
        document["cause"][key] = json!("  ");
        assert!(
            serde_json::from_value::<onevcs::Retirement>(document.clone()).is_err(),
            "a cause with a blank {key} read: {document}"
        );
    }
    // Every other reason writes `null`…
    let kept = onevcs::Retirement {
        reason: Some(onevcs::KeepReason::UnmergedUniqueCommits),
        cause: None,
        ..read.clone()
    };
    let written = serde_json::to_value(&kept).expect("a retirement serializes");
    assert_eq!(written["cause"], Value::Null);
    assert!(written
        .as_object()
        .expect("an object")
        .contains_key("cause"));
    // …and a document written before the field existed reads as one naming none.
    let mut older = documented.clone();
    older.as_object_mut().expect("an object").remove("cause");
    let older: onevcs::Retirement =
        serde_json::from_value(older).expect("a document without a cause reads");
    assert_eq!(older.cause(), None);
    assert_eq!(older.verdict(), "keep / unknown");
    let _ = onevcs::Retirement {
        cause: Some(cause),
        ..older
    };
}

#[test]
fn the_retirement_amendment_spells_exactly_the_flags_its_verbs_take() {
    // The gate above asks whether a documented flag exists on *some* command, and
    // `--repo` exists on many. Each of the four verbs is held to its own line here, in
    // both directions.
    let usage = usage_in(&regions().0)
        .into_iter()
        .find(|body| body.starts_with("onevcs retire "))
        .expect("the retirement amendment spells its verbs' usage");
    let mut held = BTreeSet::new();
    for line in usage.lines() {
        let verb = line
            .strip_prefix("onevcs ")
            .and_then(|rest| rest.split_whitespace().next())
            .expect("a verb");
        assert_eq!(
            spelled_flags(line),
            parser_flags(&[verb]),
            "the amendment's `{verb}` usage and the parser disagree about its flags"
        );
        held.insert(verb.to_owned());
    }
    assert_eq!(
        held,
        ["reclaim", "retire", "retire-finished", "supersede"]
            .into_iter()
            .map(str::to_owned)
            .collect()
    );
}

#[test]
fn the_discard_amendment_spells_its_mode_its_flag_and_their_words() {
    // The discard amendment's own usage line is held to the parser in both directions,
    // the mode's wire word to what the library writes, and its table row and event
    // word to the text — a consumer routes on each of them.
    let usage = usage_in(&regions().0)
        .into_iter()
        .find(|body| body.starts_with("onevcs reclaim ") && body.contains(" --discard "))
        .expect("the discard amendment spells its usage on its own");
    assert_eq!(
        usage.trim(),
        "onevcs reclaim BRANCH [--repo REPO] --discard [--dry-run] [--json]"
    );
    assert_eq!(spelled_flags(&usage), parser_flags(&["reclaim"]));
    assert!(
        !parser_flags(&["retire"]).contains("discard"),
        "only `reclaim` discards"
    );
    let contract = repo_file("docs/contract.md");
    for spelled in [
        "pub enum RetireMode { Lossless, Reclaim, Discard }",
        "| `onevcs reclaim --discard` | `RetireMode::Discard` | the same as `retire` |",
        "`mode` is `retire`, `reclaim`, `discard` or `automatic`",
    ] {
        assert!(
            contract.contains(spelled),
            "the contract no longer spells: {spelled}"
        );
    }
    for (mode, word) in [
        (onevcs::RetireMode::Lossless, "lossless"),
        (onevcs::RetireMode::Reclaim, "reclaim"),
        (onevcs::RetireMode::Discard, "discard"),
    ] {
        assert_eq!(
            serde_json::to_value(mode).expect("a mode serializes"),
            serde_json::Value::from(word)
        );
    }
}

#[test]
fn the_release_job_and_ci_are_wired_to_the_scripts_that_carry_and_check_the_compat_lock() {
    // `compat/` links crates/onevcs by path from outside the workspace, so its
    // Cargo.lock records that crate's version, and `release-plz release-pr` — which
    // refreshes only the workspace's lock — leaves it naming the old one. Release PR
    // #242 went red on exactly that. What the scripts do is driven end to end in
    // `tests/e2e/scripts.rs` and by CI's `release-pr` job; this holds only the
    // wiring, which rots silently: the release job's carry step has to run after
    // release-plz has cut the branch, the carry and CI's `just release-pr-check`
    // have to run the same lockfile script, and CI has to run the check at all.
    let workflow = repo_file(".github/workflows/release-plz.yml");
    let doc: serde_json::Value = yaml(&workflow).expect("a workflow file is YAML");
    let runs: Vec<String> = doc
        .get("jobs")
        .and_then(|jobs| jobs.get("release-plz"))
        .and_then(|job| job.get("steps"))
        .and_then(serde_json::Value::as_array)
        .expect("release-plz.yml has a release-plz job with steps")
        .iter()
        .map(|step| {
            step.get("run")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned()
        })
        .collect();
    let cut = runs
        .iter()
        .position(|run| run.contains("release-plz release-pr") && run.contains("-o json"))
        .expect("the release-plz job no longer runs `release-plz release-pr -o json`");
    let carried = runs
        .iter()
        .position(|run| run.contains("bash scripts/release-pr-carry.sh"))
        .expect(
            "the release-plz job no longer runs scripts/release-pr-carry.sh, so a release \
             PR leaves compat/Cargo.lock at the old version",
        );
    assert!(
        carried > cut,
        "scripts/release-pr-carry.sh runs before `release-plz release-pr`, so there is no \
         release PR for it to carry anything onto"
    );
    for script in ["scripts/release-pr-carry.sh", "scripts/release-pr-check.sh"] {
        assert!(
            repo_file(script).contains("bash scripts/release-pr-lockfiles.sh"),
            "{script} no longer runs the lockfile step the other one runs"
        );
    }
    assert!(
        workflow_run_lines(&repo_file(".github/workflows/ci.yml"))
            .iter()
            .any(|line| line == "just release-pr-check"),
        "ci.yml no longer cuts a release PR's tree and bootstraps it"
    );
}

/// The fields of the amendment's table whose first row is `version`, under the JSON block
/// tagged `tag`.
fn tabled_fields(amendment: &str, tag: &str) -> Vec<String> {
    let (_, after) = amendment
        .split_once(&format!("```json {tag}\n"))
        .unwrap_or_else(|| panic!("the amendment spells a {tag} block"));
    after
        .lines()
        .skip_while(|line| !line.starts_with("| `version`"))
        .take_while(|line| line.starts_with('|'))
        .map(|line| {
            let (name, _) = line[3..].split_once('`').expect("a field in backticks");
            name.to_owned()
        })
        .collect()
}

/// The fields a private struct of the crate declares, each with whether it may be absent.
fn declared_fields(source: &str, name: &str) -> Vec<(String, bool)> {
    let (_, body) = source
        .split_once(&format!("struct {name} {{\n"))
        .unwrap_or_else(|| panic!("the crate declares {name}"));
    let (body, _) = body.split_once("\n}").expect("the struct ends");
    body.lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("//") && !line.starts_with('#'))
        .map(|line| {
            let line = line.strip_prefix("pub(super) ").unwrap_or(line);
            let (field, of) = line.split_once(": ").expect("a field and its type");
            (field.to_owned(), of.starts_with("Option<"))
        })
        .collect()
}

#[test]
fn the_recovery_cache_amendment_states_the_records_and_the_limits_the_code_has() {
    let doc = contract();
    let (_, amendment) = doc
        .split_once("### What the recovery cache keeps, and what removes the rest\n")
        .expect("the amendment is in the contract");
    let (amendment, _) = amendment.split_once("\n### ").expect("a section follows");
    let uses = repo_file("crates/onevcs/src/recovery_cache/uses.rs");
    let cleanup = repo_file("crates/onevcs/src/recovery_cache/cleanup.rs");

    // Each document, field for field: the table, the example and the struct that writes it.
    for (tag, source, name) in [
        ("recovery-uses-record", &uses, "Record"),
        ("recovery-cleanup", &cleanup, "Cleanup"),
    ] {
        let declared = declared_fields(source, name);
        let names: Vec<&String> = declared.iter().map(|(field, _)| field).collect();
        let documented = tabled_fields(amendment, tag);
        assert_eq!(documented.iter().collect::<Vec<_>>(), names, "{tag}");
        let (_, example) = amendment
            .split_once(&format!("```json {tag}\n"))
            .expect("the example");
        let (example, _) = example.split_once("```").expect("the block ends");
        let example: serde_json::Map<String, Value> =
            serde_json::from_str(example).expect("the example is JSON");
        assert_eq!(
            example.keys().collect::<BTreeSet<_>>(),
            names.iter().copied().collect(),
            "{tag}: the example carries every field"
        );
        for line in amendment
            .lines()
            .filter(|line| line.contains("| integer, `"))
        {
            assert!(line.starts_with("| `version` | integer, `1` |"), "{line}");
        }
        assert_eq!(example["version"], 1, "{tag}");
        assert!(
            source.contains("const VERSION: u32 = 1;"),
            "{tag}: the code writes the version the amendment states"
        );
        let absent: Vec<&String> = declared
            .iter()
            .filter(|(_, optional)| *optional)
            .map(|(field, _)| field)
            .collect();
        let stated: Vec<String> = amendment
            .lines()
            .filter(|line| tag == "recovery-cleanup" && line.contains("| Present only while"))
            .map(|line| line[3..].split_once('`').expect("a field").0.to_owned())
            .collect();
        assert_eq!(stated.iter().collect::<Vec<_>>(), absent, "{tag}");
    }

    // The word each public read's records carry.
    let (_, words) = uses
        .split_once("fn word(self) -> &'static str {")
        .expect("uses.rs spells each reader's word");
    let (words, _) = words.split_once("\n    }\n").expect("the function ends");
    let reader = amendment
        .lines()
        .find(|line| line.starts_with("| `reader`"))
        .expect("the reader's row");
    let words: Vec<String> = words
        .split('"')
        .skip(1)
        .step_by(2)
        .map(|word| format!("`{word}`"))
        .collect();
    let (last, rest) = words.split_last().expect("at least one reader");
    assert!(
        reader.contains(&format!("{} or {last}", rest.join(", "))),
        "{words:?}: {reader}"
    );

    // The five limits, each as its constant has it and as the amendment says it.
    let prose = amendment.split_whitespace().collect::<Vec<_>>().join(" ");
    for (constant, stated) in [
        (
            "const INTERVAL: Duration = Duration::from_secs(60 * 60);",
            "when one is due: 1 hour after the last",
        ),
        (
            "const SETTLING: Duration = Duration::from_secs(24 * 60 * 60);",
            "once it was last written over 1 day ago",
        ),
        (
            "const SETTLING: Duration = Duration::from_secs(24 * 60 * 60);",
            "more than 1 day after it sets it to now",
        ),
        (
            "const UNUSED: Duration = Duration::from_secs(14 * 24 * 60 * 60);",
            "each file last used over 14 days ago",
        ),
        (
            "const FILES: usize = 20_000;",
            "opens or deletes at most 20,000 files of the cache",
        ),
        (
            "const WORK: Duration = Duration::from_secs(1);",
            "ends after 1 second of its own work",
        ),
    ] {
        assert!(cleanup.contains(constant), "{constant}");
        assert!(prose.contains(stated), "{stated}");
    }
}

#[test]
fn recovery_detail_and_tip_match_the_declared_wire_surface() {
    use onevcs::Detail;
    let contract = repo_file("docs/contract.md");
    for declaration in [
        "pub enum Detail { Full, Decision }",
        "pub detail: Detail",
        "pub tip: Option<String>",
    ] {
        assert!(contract.contains(declaration), "missing {declaration}");
    }
    assert_eq!(Selection::default().detail, Detail::Full);
    assert_eq!(Selection::default().branch, None);
    assert!(
        contract.contains("pub branch: Option<String>"),
        "the contract declares Selection.branch"
    );
    let filtered = serde_json::to_value(Selection {
        branch: Some("work/a".to_owned()),
        ..Selection::default()
    })
    .unwrap();
    assert_eq!(filtered["branch"], "work/a");
    assert!(
        serde_json::to_value(Selection::default())
            .unwrap()
            .get("branch")
            .is_none(),
        "an unset branch filter is omitted"
    );
    assert!(
        !Selection {
            branch: Some("work/a".to_owned()),
            ..Selection::default()
        }
        .is_empty(),
        "is_empty counts it"
    );
    assert_eq!(
        serde_json::from_value::<Selection>(json!({}))
            .unwrap()
            .detail,
        Detail::Full
    );
    for (detail, wire) in [(Detail::Full, "full"), (Detail::Decision, "decision")] {
        assert_eq!(serde_json::to_value(detail).unwrap(), wire);
        assert_eq!(
            serde_json::from_value::<Detail>(json!(wire)).unwrap(),
            detail
        );
    }
    assert!(serde_json::from_value::<Detail>(json!("unknown")).is_err());
    let old = json!({
        "identity": "github.com/acme/project",
        "branch": {"branch":"feature/work", "base":"main", "provenance":"complete", "change_url":null, "change_base":null},
        "checkout":"/project", "stopped_because":"closed", "recover_command":[]
    });
    for tip in [
        "main",
        "",
        "abc",
        " 1111111111111111111111111111111111111111",
    ] {
        let mut bad = old.clone();
        bad["tip"] = json!(tip);
        let error = serde_json::from_value::<Recoverable>(bad).expect_err("malformed tips refuse");
        assert!(error.to_string().contains("full commit object name"));
    }
    for tip in ["a".repeat(40), "F".repeat(64)] {
        let mut valid = old.clone();
        valid["tip"] = json!(tip);
        let row: Recoverable = serde_json::from_value(valid).expect("full object names read");
        assert_eq!(row.tip.as_deref(), Some(tip.as_str()));
    }
    let row: Recoverable = serde_json::from_value(old).expect("old rows still read");
    assert_eq!(row.tip, None);
    assert_eq!(
        serde_json::to_value(row).unwrap().get("tip"),
        Some(&Value::Null)
    );
}

/// The public-boundary amendment's declarations, which is what a consumer compiling
/// against the document reads.
fn boundary_declarations() -> String {
    amendment_declaring("pub enum TermMode")
}

#[test]
fn the_boundary_amendment_declares_the_surface_it_added_and_the_code_has_exactly_it() {
    use onevcs::boundary::{
        BoundaryInput, BoundaryVerdict, Evidence, ExceptionAction, InspectAnswer, InspectRequest,
        Observation, PrivateTerms, PublicNames, PublicPhrases, RepositoryBoundary, Surface,
        TermException, TermMatcher, TermMode, TermRule, TermScope, TermSource, Unavailability,
        Visibility,
    };
    use onevcs::rules::DeclaredVisibility;
    use onevcs::{
        ExportRequest, Exported, InspectManyRequest, RepositoryInspection, RulesApplied,
        RulesApplyRequest,
    };

    let declared = boundary_declarations();
    for line in [
        "pub enum Visibility { Public, Private, Unknown }",
        "pub enum Observation { Host, Override, Unknown }",
        "pub enum DeclaredVisibility { Public, Private }",
        "pub enum TermMode { Substring, WholeWord, OwnerNameOnly }",
        "pub struct TermRule { pub term: String, pub mode: TermMode, pub case_sensitive: bool }",
        "pub enum TermScope { Registry, Identities(Vec<String>) }",
        "pub struct BoundaryInput { pub destination: Visibility, pub text: Vec<String>, pub paths: Vec<String>, pub metadata: Vec<String>, pub scope: TermScope }",
        "pub enum Surface { Text, Path, Metadata, Content, Removal, CommitMessage, Branch, Title, Body }",
        "pub enum Unavailability { Registry, Rules, Unregistered, Declarations, Matcher, History, HostVisibility, PublicPhrases, TermLevels, Replacements }",
        "pub enum BoundaryVerdict { Pass, Refuse { surface: Surface }, Unavailable { reason: Unavailability } }",
        "pub struct RepositoryBoundary { pub visibility: Visibility, pub terms: Vec<TermRule> }",
        "pub type PrivateTerms = privateterms::Declaration;",
        "pub use privateterms::Exception as TermException;",
        "pub enum ExceptionAction { Drop, WholeWord, CaseSensitive, OwnerNameOnly }",
        "pub use privateterms::{Replacement, Locator, LocatorKind};",
        "pub struct FixedEntries { pub text: Vec<String>, pub paths: Vec<String>, pub metadata: Vec<String> }",
        "pub struct LocatorInput { pub kind: LocatorKind, pub value: String }",
        "pub struct SanitizeInput { pub destination: Visibility, pub text: Vec<String>, pub paths: Vec<String>, pub metadata: Vec<String>, pub fixed: FixedEntries, pub scope: TermScope, pub replacements: Vec<Replacement>, pub locators: Vec<LocatorInput> }",
        "pub enum SanitizeSurface { Text, Path, Metadata, Locators }",
        "pub enum EntrySurface { Text, Path, Metadata }",
        "pub enum Unfixed { Rewritable { surface: EntrySurface, index: usize }, Fixed { surface: EntrySurface, index: usize }, Locator { index: usize } }",
        "impl Unfixed { pub fn surface(&self) -> SanitizeSurface; }",
        "pub enum SanitizeAnswer { Pass { text: Vec<String>, paths: Vec<String>, metadata: Vec<String>, replaced: u32, unfixed: Vec<Unfixed>, locators: Vec<Locator> }, Refuse { surface: SanitizeSurface, text: Vec<String>, paths: Vec<String>, metadata: Vec<String>, replaced: u32, unfixed: Vec<Unfixed>, locators: Vec<Locator> }, Unavailable { reason: Unavailability } }",
        "pub fn sanitize_public_output(input: SanitizeInput) -> Result<SanitizeAnswer>;",
        "pub fn sanitize_public_output_with_evidence(input: SanitizeInput, evidence: &mut Vec<Evidence>) -> Result<SanitizeAnswer>;",
        "pub struct TermsRequest { pub scope: TermScope, pub replacements: Vec<Replacement> }",
        "pub enum TermAction { Replace { with: String }, Reject }",
        "pub struct DeclaredTerm { pub term: String, pub mode: TermMode, pub case_sensitive: bool, pub action: TermAction }",
        "pub enum TermsAnswer { Terms { terms: Vec<DeclaredTerm> }, Unavailable(TermsUnavailable) }",
        "pub enum TermsUnavailable { Unavailable { reason: Unavailability } }",
        "pub fn declared_terms(request: TermsRequest) -> Result<TermsAnswer>;",
        "pub fn repository_boundary(repository: &str) -> Result<RepositoryBoundary>;",
        "pub fn check_public_output(input: BoundaryInput) -> Result<BoundaryVerdict>;",
        "pub fn check_public_output_with_evidence(input: BoundaryInput, evidence: &mut Vec<Evidence>) -> Result<BoundaryVerdict>;",
        "pub fn inspect_repository(request: &InspectRequest) -> Result<InspectAnswer>;",
        "pub struct InspectManyRequest { pub repositories: Vec<String>, pub required_checks: bool, pub refresh: bool }",
        "pub struct RepositoryInspection { pub repository: String, pub visibility: Visibility, pub kept: bool, pub required_checks: Option<RequiredChecksAnswer> }",
        "pub fn inspect_repositories(providers: &Providers<'_>, request: &InspectManyRequest) -> Result<Vec<RepositoryInspection>>;",
        "fn ask_together(&self, visibility_of: &[RepositorySlug], required_checks_of: &[RepositorySlug]) -> Result<(Vec<Result<Visibility>>, Vec<RequiredChecksAnswer>)>",
        "pub fn derive_terms(sources: &[TermSource], public: &PublicNames) -> Result<Vec<TermRule>>;",
        "pub fn export(providers: &Providers<'_>, request: &ExportRequest) -> Result<Exported>;",
        "pub fn validate_accepted_opaque(patterns: &[String]) -> Result<(), Error>;",
        "pub fn rules_apply(request: &RulesApplyRequest) -> Result<RulesApplied>;",
        "pub struct Exported { pub branch: String, pub head: String }",
        "pub const EXPORT_SUBJECT: &str = \"Add generic example fixtures\";",
        "fn visibility(&self) -> Result<Visibility>",
        "impl TermMatcher { pub fn with_phrases(rules: Vec<TermRule>, phrases: &PublicPhrases) -> Result<TermMatcher>; pub fn exempted(&self, text: &str) -> usize; }",
        "pub struct PublicPhrases { pub phrases: Vec<String> }",
        "pub const PUBLIC_PHRASES_FILE: &str = \"public-phrases.yml\";",
        "pub const PUBLIC_PHRASES_VERSION: u32 = 1;",
        "pub fn public_phrases() -> Result<PublicPhrases>;",
    ] {
        assert!(declared.contains(line), "the boundary amendment no longer declares: {line}");
    }

    // Built with exactly the declared fields, and every operation referenced at the
    // declared signature, so either moving fails to compile here.
    let rule = TermRule {
        term: "hiddenco/quietharbor".to_owned(),
        mode: TermMode::Substring,
        case_sensitive: false,
    };
    let input = BoundaryInput {
        destination: Visibility::Public,
        text: vec!["a generic example".to_owned()],
        paths: Vec::new(),
        metadata: Vec::new(),
        scope: TermScope::Identities(vec!["github.com/hiddenco/quietharbor".to_owned()]),
    };
    let _ = RepositoryBoundary {
        visibility: Visibility::Private,
        terms: vec![rule.clone()],
    };
    let _ = PrivateTerms {
        schema_version: 1,
        terms: Vec::new(),
        exceptions: vec![TermException {
            term: "x".to_owned(),
            action: ExceptionAction::Drop,
        }],
        replacements: Vec::new(),
        phrases: Vec::new(),
    };
    let _ = TermSource {
        identity: "github.com/hiddenco/quietharbor".to_owned(),
        owner: Some("hiddenco".to_owned()),
        name: "quietharbor".to_owned(),
        packages: BTreeSet::new(),
        declaration: None,
    };
    let _ = PublicNames::default();
    let _ = InspectAnswer {
        visibility: Visibility::Unknown,
    };
    let _ = Evidence::Term {
        surface: Surface::Text,
        at: "0".to_owned(),
        rule: rule.clone(),
        identity: "github.com/hiddenco/quietharbor".to_owned(),
    };
    let export_request = ExportRequest {
        from: "github.com/hiddenco/quietharbor".to_owned(),
        branch: "examples".to_owned(),
        directory: "examples".to_owned(),
        to: "github.com/sample-owner/openwidget".to_owned(),
        target_directory: "fixtures".to_owned(),
        branch_name: "generic-fixtures".to_owned(),
        term_scope: TermScope::Registry,
        accepted_opaque: Vec::new(),
    };
    let serialized = serde_json::to_value(&export_request).expect("request serializes");
    assert!(serialized.get("accepted_opaque").is_none());
    let defaulted: ExportRequest =
        serde_json::from_value(serialized).expect("old request defaults acceptance");
    assert!(defaulted.accepted_opaque.is_empty());
    let mut accepted = export_request;
    accepted.accepted_opaque = vec!["*.jpg".to_owned()];
    let serialized = serde_json::to_value(&accepted).expect("accepted request serializes");
    assert_eq!(serialized["accepted_opaque"], json!(["*.jpg"]));
    let round_trip: ExportRequest =
        serde_json::from_value(serialized).expect("accepted request round trips");
    assert_eq!(round_trip.accepted_opaque, accepted.accepted_opaque);
    let _ = Exported {
        branch: "generic-fixtures".to_owned(),
        head: "0".repeat(40),
    };
    let _ = RulesApplyRequest {
        base: PathBuf::from("rules.yml"),
        overlays: Vec::new(),
        dry_run: true,
    };
    let _: fn(&str) -> onevcs::Result<RepositoryBoundary> = onevcs::repository_boundary;
    let _: fn(BoundaryInput) -> onevcs::Result<BoundaryVerdict> = onevcs::check_public_output;
    let _: fn(&InspectRequest) -> onevcs::Result<InspectAnswer> = onevcs::inspect_repository;
    let _: fn(&Providers<'_>, &InspectManyRequest) -> onevcs::Result<Vec<RepositoryInspection>> =
        onevcs::inspect_repositories;
    let _ = InspectManyRequest {
        repositories: Vec::new(),
        required_checks: false,
        refresh: false,
    };
    let _ = RepositoryInspection {
        repository: "github.com/sample-owner/openwidget".to_owned(),
        visibility: Visibility::Unknown,
        kept: false,
        required_checks: None,
    };
    let _: fn(&[TermSource], &PublicNames) -> onevcs::Result<Vec<TermRule>> =
        onevcs::boundary::derive_terms;
    let _: fn(&Providers<'_>, &ExportRequest) -> onevcs::Result<Exported> = onevcs::export;
    let _: fn(&[String]) -> onevcs::Result<()> = onevcs::validate_accepted_opaque;
    let _: fn(&RulesApplyRequest) -> onevcs::Result<RulesApplied> = onevcs::rules_apply;
    let _ = DeclaredVisibility::Private;
    let _ = Observation::Override;
    assert_eq!(onevcs::EXPORT_SUBJECT, "Add generic example fixtures");
    assert_eq!(onevcs::EXPORT_AUTHOR_NAME, "Example Export");
    assert_eq!(onevcs::EXPORT_AUTHOR_EMAIL, "export@example.invalid");
    assert!(declared.contains(&format!(
        "pub const EXPORT_AUTHOR_EMAIL: &str = \"{}\";",
        onevcs::EXPORT_AUTHOR_EMAIL
    )));

    // The one matcher, through its public face.
    let matcher = TermMatcher::new(vec![rule]).expect("one rule compiles");
    assert_eq!(matcher.find("see HiddenCo/QuietHarbor"), vec![0]);
    assert!(matcher.find("a generic example").is_empty());

    // The wire: the default scope is absent, a named one an array; a verdict is tagged.
    let written = serde_json::to_value(&input).expect("an input serializes");
    assert_eq!(written["scope"], json!(["github.com/hiddenco/quietharbor"]));
    assert_eq!(
        serde_json::to_value(TermScope::Registry).expect("serializes"),
        Value::Null
    );
    let nulled: BoundaryInput =
        serde_json::from_value(json!({"destination": "public", "scope": null}))
            .expect("a null scope reads");
    assert_eq!(nulled.scope, TermScope::Registry);
    let unscoped: BoundaryInput =
        serde_json::from_value(json!({"destination": "public"})).expect("a bare input reads");
    assert_eq!(unscoped.scope, TermScope::Registry);
    assert!(serde_json::to_value(&unscoped)
        .expect("serializes")
        .get("scope")
        .is_none());
    assert_eq!(
        serde_json::to_value(BoundaryVerdict::Refuse {
            surface: Surface::CommitMessage
        })
        .expect("serializes"),
        json!({"verdict": "refuse", "surface": "commit-message"})
    );
    assert_eq!(
        serde_json::to_value(BoundaryVerdict::Unavailable {
            reason: Unavailability::Declarations
        })
        .expect("serializes"),
        json!({"verdict": "unavailable", "reason": "declarations"})
    );
    assert_eq!(
        serde_json::to_value(BoundaryVerdict::Unavailable {
            reason: Unavailability::HostVisibility
        })
        .expect("serializes"),
        json!({"verdict": "unavailable", "reason": "host-visibility"})
    );
    assert_eq!(
        serde_json::to_value(BoundaryVerdict::Unavailable {
            reason: Unavailability::PublicPhrases
        })
        .expect("serializes"),
        json!({"verdict": "unavailable", "reason": "public-phrases"})
    );
    assert_eq!(
        BoundaryVerdict::Unavailable {
            reason: Unavailability::PublicPhrases
        }
        .reason()
        .as_deref(),
        Some("the public boundary check is unavailable: public-phrases")
    );
    assert_eq!(onevcs::boundary::BOUNDARY_SCHEMA_VERSION, 4);
    assert!(declared.contains("pub const BOUNDARY_SCHEMA_VERSION: u32 = 4;"));
    assert_eq!(onevcs::boundary::PRIVATE_TERMS_VERSION, 2);
    assert!(declared.contains("pub const PRIVATE_TERMS_VERSION: u32 = 2;"));

    // The host's public phrases: the file, its version, its shape, and the matcher
    // that honours them, at the declared signatures and re-exported beside
    // `check_public_output`.
    assert_eq!(onevcs::PUBLIC_PHRASES_FILE, "public-phrases.yml");
    assert_eq!(onevcs::PUBLIC_PHRASES_VERSION, 1);
    assert!(declared.contains(&format!(
        "pub const PUBLIC_PHRASES_FILE: &str = \"{}\";",
        onevcs::boundary::PUBLIC_PHRASES_FILE
    )));
    let _: fn() -> onevcs::Result<PublicPhrases> = onevcs::public_phrases;
    let _: fn(Vec<TermRule>, &PublicPhrases) -> onevcs::Result<TermMatcher> =
        onevcs::TermMatcher::with_phrases;
    let _: fn(&TermMatcher, &str) -> usize = TermMatcher::exempted;
    let phrases = PublicPhrases {
        phrases: vec!["box-ab".to_owned()],
    };
    assert_eq!(PublicPhrases::default().phrases, Vec::<String>::new());
    assert_eq!(
        serde_json::to_value(&phrases).expect("serializes"),
        json!({"phrases": ["box-ab"]})
    );
    let whole_word = TermRule {
        term: "ab".to_owned(),
        mode: TermMode::WholeWord,
        case_sensitive: false,
    };
    let exempting =
        TermMatcher::with_phrases(vec![whole_word.clone()], &phrases).expect("compiles");
    let plain = TermMatcher::new(vec![whole_word]).expect("compiles");
    // The amendment's own example list, both halves of it.
    for exempt in [
        "ran on box-ab",
        "box-ab.",
        "(box-ab)",
        "BOX-AB",
        "box-\u{200b}ab",
    ] {
        assert!(exempting.find(exempt).is_empty(), "{exempt:?} is exempt");
        assert_eq!(exempting.exempted(exempt), 1, "{exempt:?}");
        assert_eq!(plain.find(exempt), vec![0], "{exempt:?} carries the term");
        assert_eq!(plain.exempted(exempt), 0);
    }
    for found in [
        "box-ab-2",
        "mybox-ab",
        "box-ab.lan",
        "ab",
        "other-ab",
        "box-ab-ab",
        "box-ab and ab",
    ] {
        assert_eq!(exempting.find(found), vec![0], "{found:?} is still found");
    }
    assert_eq!(exempting.exempted("box-ab and ab"), 1);
    // Joined by a word character, it is never exempted, and carries no whole-word hit.
    assert!(exempting.find("box-ab_x").is_empty());
    assert_eq!(exempting.exempted("box-ab_x"), 0);
    // A phrase empty once normalized is refused, naming no phrase.
    let empty = PublicPhrases {
        phrases: vec!["\u{200b}".to_owned()],
    };
    assert!(TermMatcher::with_phrases(Vec::new(), &empty).is_err());
    let amendment = regions().0;
    for spelled in [
        "`$ONEVCS_HOME/public-phrases.yml`",
        "`{\"verdict\":\"unavailable\",\"reason\":\"public-phrases\"}`",
        "`Occurrences exempted by host public phrases: <n>`",
        "`## Exempted by host public phrases`",
        "`tests/golden/boundary-schema-v4.json`",
        "`tests/golden/boundary-schema-v3.json`",
    ] {
        assert!(
            amendment.contains(spelled),
            "the amendment no longer states {spelled}"
        );
    }
    let fixture: serde_json::Value =
        yaml(&amendment_yaml_spelling("- \"box-ab\"")).expect("the phrase file fixture reads");
    assert_eq!(fixture, json!({"version": 1, "phrases": ["box-ab"]}));
    // The amendment's own input and verdict fixtures are ones this build reads.
    let fixture: BoundaryInput =
        serde_json::from_str(&amendment_block_declaring("json", "\"examples/demo.txt\""))
            .expect("the amendment's input fixture reads");
    assert_eq!(fixture.destination, Visibility::Public);
    let verdict: BoundaryVerdict = serde_json::from_str(&amendment_block_declaring(
        "json",
        "{\"verdict\": \"refuse\", \"surface\": \"text\"}",
    ))
    .expect("the amendment's verdict fixture reads");
    assert_eq!(
        verdict,
        BoundaryVerdict::Refuse {
            surface: Surface::Text
        }
    );
    assert_eq!(
        InspectRequest {
            repository: "x".to_owned()
        }
        .repository,
        "x"
    );
}

#[test]
fn the_rules_version_4_fixture_round_trips_with_a_declared_visibility() {
    let fixture = amendment_yaml_spelling("visibility: private");
    let rules: RulesFile = yaml(&fixture).expect("the fixture reads");
    assert_eq!(rules.version, 4);
    assert_eq!(
        rules.rules[0].visibility,
        Some(onevcs::rules::DeclaredVisibility::Private)
    );
    assert_eq!(
        rules.rules[1].visibility,
        Some(onevcs::rules::DeclaredVisibility::Public)
    );
    let written: serde_json::Value = serde_json::to_value(&rules).expect("the rules serialize");
    let read: serde_json::Value = yaml(&fixture).expect("YAML");
    assert_eq!(written, read, "the fixture round-trips");
    // A rule that sets none writes none, so a version 3 file read here is unchanged.
    let older = RulesFile {
        version: 3,
        trailer_prefix: None,
        rules: vec![Rule {
            r#match: RuleMatch::default(),
            publication: Some(MergePolicy::LocalDirect),
            approvals: None,
            drafts: None,
            visibility: None,
            base_merge: None,
            checks: None,
        }],
        default: rules.default.clone(),
    };
    assert!(!serde_saphyr::to_string(&older)
        .expect("serializes")
        .contains("visibility"));
}

#[test]
fn the_private_terms_fixture_is_the_declaration_this_build_reads() {
    let fixture = amendment_block_declaring("toml", "[[exceptions]]");
    let declared: onevcs::boundary::PrivateTerms =
        toml::from_str(&fixture).expect("the amendment's declaration reads");
    assert!(declared.schema_version <= onevcs::boundary::PRIVATE_TERMS_VERSION);
    assert_eq!(declared.terms, ["Lantern", "harborlight"]);
    assert_eq!(
        declared
            .exceptions
            .iter()
            .map(|exception| exception.action)
            .collect::<Vec<_>>(),
        [
            onevcs::boundary::ExceptionAction::CaseSensitive,
            onevcs::boundary::ExceptionAction::OwnerNameOnly
        ]
    );
    assert!(regions().0.contains(&format!(
        "`{}` at its root",
        onevcs::boundary::PRIVATE_TERMS_FILE
    )));
}

#[test]
fn the_term_levels_and_sanitize_amendment_fixtures_are_the_shapes_this_build_reads() {
    use onevcs::boundary::{
        LocatorKind, Replacement, SanitizeAnswer, SanitizeInput, SanitizeSurface, TermScope,
        TermsAnswer, Unavailability, Visibility,
    };
    // The level declaration fixture is one the crate reads as a directory level.
    let level = amendment_block_declaring("toml", "[[replacements]]");
    let declaration = privateterms::parse(
        level.as_bytes(),
        privateterms::Format::Toml,
        privateterms::LevelKind::Directory,
    )
    .expect("the amendment's level declaration reads");
    assert_eq!(declaration.schema_version, 2);
    assert_eq!(
        declaration.replacements,
        [
            Replacement::Replace {
                term: "harborlight".into(),
                with: "a private service".into()
            },
            Replacement::Reject {
                term: "lantern".into()
            }
        ]
    );
    // The input fixture, every member of it, and its defaults.
    let input: SanitizeInput =
        serde_json::from_str(&amendment_block_declaring("json", "\"fixed\": {"))
            .expect("the amendment's sanitize input reads");
    assert_eq!(input.destination, Visibility::Public);
    assert_eq!(
        input.scope,
        TermScope::Identities(vec!["github.com/acme/quietharbor".into()])
    );
    assert_eq!(input.replacements.len(), 2);
    assert_eq!(input.locators[0].kind, LocatorKind::Item);
    let bare: SanitizeInput =
        serde_json::from_value(json!({"destination": "public"})).expect("a bare input reads");
    assert!(bare.text.is_empty() && bare.fixed.text.is_empty() && bare.locators.is_empty());
    assert!(
        serde_json::from_value::<SanitizeInput>(json!({"destination": "public", "textz": []}))
            .is_err()
    );
    // The three answers, read and written back byte for byte in shape.
    for (marker, verdict) in [
        ("{\"verdict\": \"pass\", \"text\"", "pass"),
        ("\"unfixed\": [{\"surface\": \"text\"", "refuse"),
        ("\"reason\": \"replacements\"", "unavailable"),
    ] {
        let block = amendment_block_declaring("json", marker);
        let answer: SanitizeAnswer = serde_json::from_str(&block).expect("an answer reads");
        let written = serde_json::to_value(&answer).expect("serializes");
        assert_eq!(written["verdict"], verdict);
        assert_eq!(
            written,
            serde_json::from_str::<Value>(&block).expect("JSON"),
            "{verdict} round-trips, and an absent locators list stays absent"
        );
        if let SanitizeAnswer::Refuse {
            surface, unfixed, ..
        } = &answer
        {
            assert_eq!(*surface, SanitizeSurface::Text);
            assert_eq!(
                unfixed[0],
                onevcs::boundary::Unfixed::Rewritable {
                    surface: onevcs::boundary::EntrySurface::Text,
                    index: 0
                }
            );
        }
        // A rewritable locator is no state an answer can carry.
        assert!(serde_json::from_value::<onevcs::boundary::Unfixed>(
            json!({"surface": "locators", "index": 0, "fixed": false})
        )
        .is_err());
        if let SanitizeAnswer::Unavailable { reason } = &answer {
            assert_eq!(*reason, Unavailability::Replacements);
        }
    }
    assert_eq!(
        serde_json::to_value(onevcs::boundary::BoundaryVerdict::Unavailable {
            reason: Unavailability::TermLevels
        })
        .expect("serializes"),
        json!({"verdict": "unavailable", "reason": "term-levels"})
    );
    // The terms answer's two shapes.
    let terms: TermsAnswer = serde_json::from_value(json!({"terms": [{
        "term": "harborlight", "mode": "whole-word", "case_sensitive": false,
        "action": "replace", "with": "a private service"}]}))
    .expect("a terms answer reads");
    assert!(matches!(terms, TermsAnswer::Terms { .. }));
    let unavailable: TermsAnswer =
        serde_json::from_value(json!({"verdict": "unavailable", "reason": "term-levels"}))
            .expect("an unavailable answer reads");
    assert!(matches!(unavailable, TermsAnswer::Unavailable(_)));
    let _: fn(SanitizeInput) -> onevcs::Result<SanitizeAnswer> = onevcs::sanitize_public_output;
    let _: fn(onevcs::TermsRequest) -> onevcs::Result<TermsAnswer> = onevcs::declared_terms;
    let amendment = regions().0;
    for spelled in [
        "onevcs boundary sanitize --input -",
        "onevcs boundary terms --input -",
        "`term-levels`",
        "**Titles stay reject-only\neverywhere**",
        "`public-boundary-sanitize-latency`",
        "<redacted path 1>",
    ] {
        assert!(
            amendment.contains(spelled),
            "the amendment no longer states {spelled}"
        );
    }
}

#[test]
fn the_shipped_generic_word_list_is_versioned_sorted_and_dictionary_scale() {
    let list = repo_file("crates/onevcs/src/boundary/generic-words.txt");
    generic_word_list_holds_its_format(&list).unwrap_or_else(|why| panic!("{why}"));
    let header = list.lines().next().expect("a header");
    assert!(
        regions().0.contains(&format!("headed\n`{header}`"))
            || regions().0.contains(&format!("`{header}`")),
        "the amendment states the list's version"
    );
    assert!(
        regions().0.contains("`[a-z0-9]+(-[a-z0-9]+)*`"),
        "the amendment states the entry format"
    );
    let words: Vec<&str> = list
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    assert!(words.len() >= 5000, "{} words", words.len());
    for generic in [
        "docs",
        "server",
        "core",
        "app",
        "the", // version 1
        "e2e",
        "e2e-tests",
        "test-utils",
        "testkit",
        "i18n",
        "a11y",
        "k8s",
        "playwright",
        "eslint-config",
        "conftest",
        "protos", // version 2
    ] {
        assert!(words.binary_search(&generic).is_ok(), "{generic}");
    }
    // A compound of entries is not itself one: nothing narrows segment by segment.
    assert!(words.binary_search(&"e2e-harness").is_err());

    // The check above refuses the two ways the list could drift from its format.
    let version_1 = list.replacen("version 2", "version 1", 1);
    assert!(generic_word_list_holds_its_format(&version_1).is_err_and(|why| why.contains("header")));
    for outside in [
        "Upper",
        "trailing-",
        "double--hyphen",
        "snake_case",
        "-leading",
    ] {
        let widened = format!("{list}{outside}\n");
        assert!(
            generic_word_list_holds_its_format(&widened).is_err_and(|why| why.contains(outside)),
            "{outside:?} is outside the entry pattern"
        );
    }
    assert!(generic_word_list_holds_its_format(&format!("{list}zzz\nzzz\n")).is_err());
    // The packaged crate carries it: a word list the build reads and the archive
    // leaves out is a crate that does not compile from crates.io.
    let manifest = repo_file("crates/onevcs/Cargo.toml");
    assert!(manifest.contains("\"src/boundary/generic-words.txt\""));
}

/// Whether `list` is a version 2 generic-word list: its header, every entry matching
/// `[a-z0-9]+(-[a-z0-9]+)*`, and the entries sorted and unique.
fn generic_word_list_holds_its_format(list: &str) -> Result<(), String> {
    let header = list.lines().next().unwrap_or_default();
    if header != "# onevcs generic words, version 2" {
        return Err(format!("the header is {header:?}"));
    }
    let words: Vec<&str> = list
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    if let Some(outside) = words.iter().find(|word| {
        !word.split('-').all(|segment| {
            !segment.is_empty()
                && segment
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        })
    }) {
        return Err(format!("{outside:?} is outside the entry pattern"));
    }
    if let Some(pair) = words.windows(2).find(|pair| pair[0] >= pair[1]) {
        return Err(format!(
            "{:?} then {:?} is not sorted and unique",
            pair[0], pair[1]
        ));
    }
    Ok(())
}

#[test]
fn a_version_7_registry_round_trips_its_recorded_visibility_and_omits_what_it_never_recorded() {
    let golden: Value =
        serde_json::from_str(&repo_file("crates/onevcs/tests/golden/registry-v7.json"))
            .expect("the golden is JSON");
    assert_eq!(golden["version"], 7);
    let observed = json!({
        "version": 7,
        "identities": {
            "github.com/sample-owner/openwidget": {
                "origin": "github.com/sample-owner/openwidget",
                "gate": "just gate",
                "visibility": "public",
                "observation": "host",
                "observed_at": "2026-10-09T12:00:00.000Z",
            },
            "github.com/hiddenco/quietharbor": {
                "origin": "github.com/hiddenco/quietharbor",
                "gate": "just gate",
            },
        },
        "checkouts": {},
    });
    let registry: Registry = serde_json::from_value(observed.clone()).expect("a v7 registry");
    let public = &registry.identities["github.com/sample-owner/openwidget"];
    assert_eq!(public.visibility, onevcs::Visibility::Public);
    assert_eq!(public.observation, onevcs::boundary::Observation::Host);
    let unknown = &registry.identities["github.com/hiddenco/quietharbor"];
    assert_eq!(unknown.visibility, onevcs::Visibility::Unknown);
    assert_eq!(unknown.observed_at, None);
    assert_eq!(
        serde_json::to_value(&registry).expect("serializes"),
        observed,
        "what was recorded comes back, and nothing unrecorded is written"
    );
}

#[test]
fn the_standings_host_methods_default_to_the_refusal_for_a_seam_with_no_body() {
    // All four are defaulted, so the seam stays additive — and to the refusal this
    // repository reserves for a seam with no body, never to an answer: a host never
    // taught to read where change requests stand has not read that none of them moved,
    // and one never taught to move a change request has not moved it.
    struct Earlier;
    impl RemoteHost for Earlier {
        fn authenticated_user(&self) -> onevcs::Result<String> {
            unreachable!("the earlier surface is not driven here")
        }
        fn open_change(&self, _: ChangeSpec) -> onevcs::Result<ChangeRequest> {
            unreachable!("the earlier surface is not driven here")
        }
        fn find_changes(&self, _: &str, _: &str) -> onevcs::Result<Vec<ChangeRequest>> {
            unreachable!("the earlier surface is not driven here")
        }
        fn change_checks(&self, _: &ChangeRequest) -> onevcs::Result<ChangeChecks> {
            unreachable!("the earlier surface is not driven here")
        }
        fn check_log(&self, _: &ChangeRequest, _: &Check) -> onevcs::Result<ArtifactId> {
            unreachable!("the earlier surface is not driven here")
        }
        fn merge(&self, _: &ChangeRequest, _: MergePolicy) -> onevcs::Result<MergeOutcome> {
            unreachable!("the earlier surface is not driven here")
        }
    }
    let change = ChangeId("42".to_owned());
    let refused = |answer: Result<(), Error>, method: &str| {
        assert!(
            matches!(&answer, Err(Error::NotImplemented { operation }) if operation.contains(method)),
            "{method} answered {answer:?} rather than the refusal for a seam with no body"
        );
    };
    refused(
        Earlier
            .change_standings("main", std::slice::from_ref(&change))
            .map(drop),
        "change_standings",
    );
    refused(
        Earlier
            .review_standings("main", &[(change.clone(), None)])
            .map(drop),
        "review_standings",
    );
    refused(
        Earlier
            .retarget_change(&change, "main", Some("a body"))
            .map(drop),
        "retarget_change",
    );
    refused(Earlier.reopen_change(&change).map(drop), "reopen_change");
}

#[test]
fn the_base_merge_and_check_wait_amendment_declares_its_surface() {
    // What the engine's link compiles against and this host's adoption writes: the two
    // rules-file keys, the resolution `rules check` renders, the host's two reads, and
    // the armed ending — each as the amendment declares it.
    let declared = amendment_declaring("pub enum BaseMerge");
    for line in [
        "pub enum BaseMerge { Always, OnConflict }",
        "#[serde(deny_unknown_fields)]",
        "pub struct Checks { pub wait_seconds: Option<WaitSeconds> }",
        "pub struct WaitSeconds(f64);",
        "Rule     pub base_merge: Option<BaseMerge>, pub checks: Option<Checks>",
        "Policy   pub base_merge: Option<BaseMerge>, pub checks: Option<Checks>",
        "pub base_merge: BaseMerge,     pub base_merge_from: String,",
        "pub checks_wait: Duration,     pub checks_wait_from: String,",
    ] {
        assert!(
            declared.contains(line),
            "the amendment no longer declares: {line}"
        );
    }
    let host = amendment_declaring("fn requires_up_to_date");
    for line in [
        "fn requires_up_to_date(&self, base: &str) -> Result<bool>;",
        "fn allows_auto_merge(&self) -> Result<bool>;",
    ] {
        assert!(
            host.contains(line),
            "the amendment no longer declares: {line}"
        );
    }
    let armed = amendment_declaring("pub struct ArmedMerge");
    assert!(
        armed.contains("armed: Option<ArmedMerge>,")
            && armed.contains("pub struct ArmedMerge { pub change: Url, pub head: String }"),
        "{armed}"
    );

    // The fixture reads as the types declare it, at a version that predates both keys —
    // there is no bump — and writes back what it read.
    let fixture = amendment_yaml_spelling("base_merge: on-conflict");
    let file: RulesFile = yaml(&format!("version: 3\n{fixture}"))
        .expect("the amendment's fixture is a rules file at version 3");
    assert_eq!(file.rules[0].base_merge, Some(BaseMerge::OnConflict));
    assert_eq!(
        file.rules[0]
            .checks
            .and_then(|checks| checks.wait_seconds)
            .map(WaitSeconds::get),
        Some(7200.0)
    );
    assert_eq!(file.default.base_merge, Some(BaseMerge::Always));
    assert_eq!(
        file.default
            .checks
            .and_then(|checks| checks.wait_seconds)
            .map(WaitSeconds::get),
        Some(3600.0)
    );
    let plain: RulesFile =
        yaml("version: 3\nrules: []\ndefault: {publication: change-open, approvals: required}\n")
            .expect("a plain rules file");
    let written = serde_saphyr::to_string(&plain).expect("it writes");
    assert!(
        !written.contains("base_merge") && !written.contains("checks"),
        "a file naming neither writes neither back: {written}"
    );
    assert_eq!(
        serde_saphyr::to_string(&BaseMerge::OnConflict)
            .expect("it writes")
            .trim(),
        "on-conflict"
    );
    assert!(
        yaml::<Checks>("{wait_second: 60}").is_err(),
        "an unknown key inside checks is refused"
    );
    for refused in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(
            WaitSeconds::try_from(refused).is_err(),
            "{refused} is no wait"
        );
    }
    assert_eq!(WaitSeconds::try_from(0.5).map(WaitSeconds::get), Ok(0.5));

    // The resolution `rules check` renders, field for field.
    let resolved = |policy: &onevcs::ResolvedPolicy| {
        let onevcs::ResolvedPolicy {
            base_merge,
            base_merge_from,
            checks_wait,
            checks_wait_from,
            ..
        } = policy;
        (
            *base_merge,
            base_merge_from.clone(),
            *checks_wait,
            checks_wait_from.clone(),
        )
    };
    let _: fn(&onevcs::ResolvedPolicy) -> (BaseMerge, String, std::time::Duration, String) =
        resolved;

    // The host's two reads are defaulted to the refusal, so a host written before them
    // compiles, and a caller reads that refusal as "cannot be read".
    struct Earlier;
    impl RemoteHost for Earlier {
        fn authenticated_user(&self) -> onevcs::Result<String> {
            unreachable!("the earlier surface is not driven here")
        }
        fn open_change(&self, _: ChangeSpec) -> onevcs::Result<ChangeRequest> {
            unreachable!("the earlier surface is not driven here")
        }
        fn find_changes(&self, _: &str, _: &str) -> onevcs::Result<Vec<ChangeRequest>> {
            unreachable!("the earlier surface is not driven here")
        }
        fn change_checks(&self, _: &ChangeRequest) -> onevcs::Result<ChangeChecks> {
            unreachable!("the earlier surface is not driven here")
        }
        fn check_log(&self, _: &ChangeRequest, _: &Check) -> onevcs::Result<ArtifactId> {
            unreachable!("the earlier surface is not driven here")
        }
        fn merge(&self, _: &ChangeRequest, _: MergePolicy) -> onevcs::Result<MergeOutcome> {
            unreachable!("the earlier surface is not driven here")
        }
    }
    assert!(matches!(
        Earlier.requires_up_to_date("main"),
        Err(Error::NotImplemented { .. })
    ));
    assert!(matches!(
        Earlier.allows_auto_merge(),
        Err(Error::NotImplemented { .. })
    ));

    // The armed ending travels with its change and head, and is omitted where nothing
    // was armed — so an outcome an earlier build serialized reads unchanged.
    let url =
        Url::parse("https://github.com/nickderobertis/printobserver/pull/178").expect("a URL");
    let ended = PublishOutcome::Failed {
        kind: FailureKind::ChecksUnsettled,
        reason: "checks unsettled: … Its merge is armed".to_owned(),
        retained: None,
        armed: Some(ArmedMerge {
            change: url.clone(),
            head: "0f1e2d3".to_owned(),
        }),
    };
    let written = serde_json::to_value(&ended).expect("an outcome serializes");
    assert_eq!(
        written["failed"]["armed"],
        json!({"change": url.to_string(), "head": "0f1e2d3"})
    );
    assert_eq!(
        serde_json::from_value::<PublishOutcome>(written).expect("it reads back"),
        ended
    );
    let earlier = json!({"failed": {"kind": "checks-unsettled", "reason": "the bound"}});
    assert!(matches!(
        serde_json::from_value::<PublishOutcome>(earlier).expect("an earlier outcome reads"),
        PublishOutcome::Failed { armed: None, .. }
    ));

    let text = regions().0;
    for stated in [
        "optional keys, with **no** rules-file `version` bump",
        "under `on-conflict` the base is merged\nonly where",
        "Where\nthat requirement cannot be read, the base is merged",
        "asked\nbefore anything is changed",
        "**The exception: a skipped required check that awaits a run.**",
        "When\nthe wait elapses and **any** skipped required check still awaits the run a lift starts",
        "The publication ends `checks-unsettled` as before, **without** `armed`",
    ] {
        assert!(
            text.contains(stated),
            "the amendment no longer states: {stated}"
        );
    }
}

#[test]
fn the_draft_hold_amendment_declares_what_a_host_says_is_running_and_the_code_has_it() {
    // Three consumers restate this amendment — the engine's link, the UI's link and this
    // host's adoption — so the declaration and the code are held to each other here, the
    // way the lifecycle amendment's `Drafts` is.
    let declared = amendment_declaring("pub struct HeadActivity");
    for line in [
        "fn head_activity(&self, cr: &ChangeRequest) -> Result<HeadActivity>;  // default: NotImplemented",
        "#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]",
        "pub struct HeadActivity {",
        "pub head: Sha,",
        "pub in_progress: Vec<String>,",
        "pub complete: bool,",
    ] {
        assert!(
            declared.contains(line),
            "the amendment no longer declares: {line}"
        );
    }
    // Exactly those three fields, of exactly those types, exported from the crate root —
    // an exhaustive literal and an exhaustive pattern fail to compile on a fourth field.
    let answer = onevcs::HeadActivity {
        head: Sha("0f1e2d3".to_owned()),
        in_progress: vec!["ci".to_owned()],
        complete: false,
    };
    let onevcs::HeadActivity {
        head,
        in_progress,
        complete,
    } = answer.clone();
    let _: (Sha, Vec<String>, bool) = (head, in_progress, complete);
    let written = serde_json::to_value(&answer).expect("an answer serializes");
    assert_eq!(
        written,
        json!({"head": "0f1e2d3", "in_progress": ["ci"], "complete": false})
    );
    assert_eq!(
        serde_json::from_value::<onevcs::HeadActivity>(written).expect("it reads back"),
        answer
    );

    // Defaulted to the refusal, so a host written before the method compiles and is read
    // as having said nothing — never as "idle".
    struct Earlier;
    impl RemoteHost for Earlier {
        fn authenticated_user(&self) -> onevcs::Result<String> {
            unreachable!("the earlier surface is not driven here")
        }
        fn open_change(&self, _: ChangeSpec) -> onevcs::Result<ChangeRequest> {
            unreachable!("the earlier surface is not driven here")
        }
        fn find_changes(&self, _: &str, _: &str) -> onevcs::Result<Vec<ChangeRequest>> {
            unreachable!("the earlier surface is not driven here")
        }
        fn change_checks(&self, _: &ChangeRequest) -> onevcs::Result<ChangeChecks> {
            unreachable!("the earlier surface is not driven here")
        }
        fn check_log(&self, _: &ChangeRequest, _: &Check) -> onevcs::Result<ArtifactId> {
            unreachable!("the earlier surface is not driven here")
        }
        fn merge(&self, _: &ChangeRequest, _: MergePolicy) -> onevcs::Result<MergeOutcome> {
            unreachable!("the earlier surface is not driven here")
        }
    }
    let change = ChangeRequest {
        id: ChangeId("42".to_owned()),
        url: Url::parse("https://github.com/nickderobertis/onevcs/pull/42").expect("a URL"),
        head_sha: Sha("0f1e2d3".to_owned()),
        base: "main".to_owned(),
    };
    assert!(matches!(
        Earlier.head_activity(&change),
        Err(Error::NotImplemented { operation }) if operation == "RemoteHost::head_activity"
    ));
    // The one read the later amendment on skipped required checks adds beside it, whose
    // refusal is "cannot say" and never "does not run again".
    assert!(amendment_declaring("fn reruns_on_ready").contains(
        "fn reruns_on_ready(&self, cr: &ChangeRequest, check: &Check) -> Result<bool>;  // default: NotImplemented"
    ));
    let skipped: Check = serde_json::from_value(json!({
        "name": "gate", "status": "completed", "conclusion": "skipped", "required": true,
    }))
    .expect("a check reads");
    assert!(matches!(
        Earlier.reruns_on_ready(&change, &skipped),
        Err(Error::NotImplemented { operation }) if operation == "RemoteHost::reruns_on_ready"
    ));
    assert!(amendment_declaring("fn same_workflow").contains(
        "fn same_workflow(&self, cr: &ChangeRequest, one: &Check, other: &Check) -> Result<Option<bool>>;  // default: NotImplemented"
    ));
    assert!(matches!(
        Earlier.same_workflow(&change, &skipped, &skipped),
        Err(Error::NotImplemented { operation }) if operation == "RemoteHost::same_workflow"
    ));

    // The prose the decision is held to, and the reuse window the code reuses for.
    let text = regions().0.split_whitespace().collect::<Vec<_>>().join(" ");
    for stated in [
        "a draft is lifted early only when nothing on its pushed head is still running",
        "never asked on a poll where (a) already shows work in progress, nor before the grace window has elapsed",
        "An empty answer, an `Err`, or an answer about another commit is never reused.",
        "The grace window, every `drafts:` rules key and every event payload are unchanged",
        "an external app that has posted nothing at all by the grace window",
        "a workflow that runs on drafts needs **no** `ready_for_review` trigger",
        "GitHub counts a skipped required check as satisfied, and onevcs takes that verdict.",
        "The draft's own skip never settles it, however soon after the lift the host is read.",
        "A required check that never reported, or that failed, blocks as before.",
    ] {
        assert!(
            text.contains(stated),
            "the amendment no longer states: {stated}"
        );
    }
    let reuse = repo_file("crates/onevcs/src/gh.rs")
        .lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("pub const DEFAULT_HEAD_ACTIVITY_REUSE_SECONDS: f64 = ")?
                .strip_suffix(";")
                .map(str::to_owned)
        })
        .expect("gh.rs declares the reuse window");
    let seconds: f64 = reuse.parse().expect("a number of seconds");
    assert!(
        text.contains(&format!("**reused for up to {seconds:.0} seconds**")),
        "the amendment no longer states the {seconds:.0}-second reuse window"
    );
}

#[test]
fn operation_progress_public_signatures_match_the_documented_invocation_contract() {
    let declarations = amendment_declaring("pub enum DirectOperation");
    let _: fn(&onevcs::DirectOperation) -> onevcs::Result<onevcs::OperationHandle> =
        onevcs::OperationHandle::prepare;
    let _: fn(&str) -> onevcs::Result<onevcs::OperationHandle> = onevcs::OperationHandle::open;
    let _: fn(&onevcs::OperationHandle) -> onevcs::Result<onevcs::OperationEvents> =
        onevcs::OperationEvents::open;
    let _: fn(&onevcs::OperationHandle, &str) -> onevcs::Result<onevcs::OperationEvents> =
        onevcs::OperationEvents::resume;
    for declaration in [
        "pub fn id(&self) -> &str;",
        "pub fn read(&mut self) -> Result<Vec<Envelope>>;",
        "pub fn cursor(&self) -> String;",
        "pub enum Significance { Milestone, Blocker, Progress }",
    ] {
        assert!(declarations.contains(declaration), "{declaration}");
    }
    let _: fn(
        &Providers<'_>,
        &onevcs::BranchPublishRequest,
        &onevcs::OperationHandle,
    ) -> onevcs::Result<onevcs::PublishOutcome> = onevcs::publish_branch_in_operation;
    let _: fn(
        &Providers<'_>,
        &onevcs::RecoverRequest,
        &onevcs::OperationHandle,
    ) -> onevcs::Result<onevcs::PublishOutcome> = onevcs::recover_in_operation;
    let _: fn(
        &onevcs::IntegrateRequest,
        &onevcs::OperationHandle,
    ) -> onevcs::Result<onevcs::Integration> = onevcs::integrate_in_operation;
    let table = regions()
        .0
        .split("The producer classification table is exhaustive over current kinds:")
        .nth(1)
        .expect("classification table")
        .to_owned();
    for kind in all_event_kinds() {
        assert!(
            table.contains(&kind_name(kind)),
            "undocumented significance for {kind:?}"
        );
    }
    let matcher = onevcs::MatchFields {
        significance: Some(onevcs::Significance::Milestone),
        ..Default::default()
    };
    let value = serde_json::to_value(&matcher).expect("matcher wire schema");
    assert_eq!(value, json!({"significance":"milestone"}));
    assert_eq!(
        serde_json::from_value::<onevcs::MatchFields>(value).expect("round trip"),
        matcher
    );
    assert_eq!(
        serde_json::to_value(onevcs::MatchFields::default()).expect("empty fields"),
        json!({})
    );
    assert!(EventFilter::parse("include: [{significance: important}]").is_err());
}

// Compile the private pure producer function against the public vocabulary. This
// keeps its exhaustive contract reconciliation in the contract graph, without a
// public testing seam or a unit-tier dependency on docs.
#[path = "../src/significance.rs"]
mod producer_significance;

mod significance_contract_tests {
    use super::producer_significance::{significance, EmissionResult};
    use super::*;

    #[test]
    fn operation_progress_producer_reconciles_the_complete_documented_table_and_typed_results() {
        let doc = contract();
        let table = doc
            .split("The producer classification table is exhaustive over current kinds:")
            .nth(1)
            .expect("classification contract")
            .split("For every kind,")
            .next()
            .expect("classification rows");
        let mut tested = std::collections::BTreeSet::new();
        for row in table.lines().filter(|line| {
            line.starts_with("| ") && !line.starts_with("| Kinds") && !line.starts_with("| ---")
        }) {
            let columns: Vec<_> = row.split('|').collect();
            let expected: Significance =
                serde_json::from_value(serde_json::Value::String(columns[2].trim().to_owned()))
                    .expect("documented significance");
            for word in columns[1].split(',').map(str::trim) {
                let kind: EventKind =
                    serde_json::from_value(serde_json::Value::String(word.to_owned()))
                        .expect("every documented kind exists");
                assert!(tested.insert(word.to_owned()), "{word} is classified twice");
                assert_eq!(
                    significance(kind, EmissionResult::Success),
                    expected,
                    "{word}"
                );
                assert_eq!(
                    significance(kind, EmissionResult::Failed),
                    Significance::Blocker,
                    "failure override for {word}"
                );
            }
        }
        // Count the actual enum's declarations rather than a second maintained list.
        let source = repo_file("crates/onevcs/src/event.rs");
        let variants = source
            .split("pub enum EventKind {")
            .nth(1)
            .expect("event kind enum")
            .split("\n}")
            .next()
            .expect("enum body")
            .lines()
            .filter(|line| line.trim().ends_with(',') && !line.trim().starts_with("///"))
            .count();
        assert_eq!(
            tested.len(),
            variants,
            "every current kind has exactly one row"
        );
        for state in [
            CheckState::Passed,
            CheckState::Skipped,
            CheckState::Pending,
            CheckState::Failed,
            CheckState::NoVerdict,
        ] {
            for required in [true, false] {
                let unusable = matches!(state, CheckState::Failed | CheckState::NoVerdict);
                let expected = match (required, unusable) {
                    (true, true) => Significance::Blocker,
                    (false, true) => Significance::Attention,
                    _ => Significance::Progress,
                };
                assert_eq!(
                    significance(
                        EventKind::ChangeCheck,
                        EmissionResult::Check { required, state }
                    ),
                    expected
                );
            }
        }
        assert!(
            table.contains("attention for a failed or no-verdict check that is not required"),
            "the change-check row documents the attention class"
        );
        for conclusion in [
            "failure",
            "timed_out",
            "action_required",
            "cancelled",
            "stale",
        ] {
            let check = Check {
                name: "required".to_owned(),
                status: "completed".to_owned(),
                conclusion: Some(conclusion.to_owned()),
                required: true,
                head: None,
                url: None,
                started_at: None,
                completed_at: None,
            };
            assert_eq!(
                significance(
                    EventKind::ChangeCheck,
                    EmissionResult::Check {
                        required: check.required,
                        state: check.state()
                    }
                ),
                Significance::Blocker,
                "required {conclusion} is an immediate blocker"
            );
            assert_eq!(
                significance(
                    EventKind::ChangeCheck,
                    EmissionResult::Check {
                        required: false,
                        state: check.state()
                    }
                ),
                Significance::Attention,
                "a {conclusion} check nothing requires asks for a person and blocks nothing"
            );
        }
        for ruling in [
            EmissionResult::Passed,
            EmissionResult::PassedWithSkipped,
            EmissionResult::Failed,
            EmissionResult::NoVerdict,
        ] {
            let passed = matches!(
                ruling,
                EmissionResult::Passed | EmissionResult::PassedWithSkipped
            );
            assert_eq!(
                significance(EventKind::GateRun, ruling),
                if passed {
                    Significance::Progress
                } else {
                    Significance::Blocker
                }
            );
            assert_eq!(
                significance(EventKind::ChecksSettled, ruling),
                if passed {
                    Significance::Milestone
                } else {
                    Significance::Blocker
                }
            );
        }
    }
}

#[test]
fn repository_maintenance_surface_and_wire_follow_the_contract() {
    use onevcs::repository_config::{
        read_repository_maintenance, validate_repository_config, MaintenanceSource, FILE,
    };
    assert_eq!(FILE, "onevcs.toml");
    let _: fn(&Path) -> onevcs::Result<Option<onevcs::workspaces::Maintenance>> =
        read_repository_maintenance;
    let _: fn(&str, &str) -> onevcs::Result<Option<onevcs::workspaces::Maintenance>> =
        validate_repository_config;
    let maintenance = validate_repository_config(
        "schema_version = 1\n[pool.maintain]\ncommand = [\"scripts/maintain-slot.sh\"]\n",
        "fixture",
    )
    .expect("valid declaration")
    .expect("maintenance");
    for (source, value) in [
        (
            MaintenanceSource::Declared {
                document: PathBuf::from("/repo/onevcs.toml"),
                maintenance: maintenance.clone(),
            },
            json!({"source":"declared","from":"/repo/onevcs.toml","command":["scripts/maintain-slot.sh"],"timeout":"30m","reason":null}),
        ),
        (
            MaintenanceSource::HostRule {
                from: "rule 3 of /host/workspaces.yml".to_owned(),
                maintenance,
            },
            json!({"source":"host-rule","from":"rule 3 of /host/workspaces.yml","command":["scripts/maintain-slot.sh"],"timeout":"30m","reason":null}),
        ),
        (
            MaintenanceSource::Undeclared {
                looked_in: PathBuf::from("/repo"),
            },
            json!({"source":"undeclared","from":"/repo","command":null,"timeout":null,"reason":null}),
        ),
        (
            MaintenanceSource::Unreadable {
                reason: "cannot read /repo".to_owned(),
            },
            json!({"source":"unreadable","from":null,"command":null,"timeout":null,"reason":"cannot read /repo"}),
        ),
    ] {
        assert_eq!(
            serde_json::to_value(&source).expect("source serializes"),
            value
        );
        assert_eq!(
            serde_json::from_value::<MaintenanceSource>(value).expect("source reads"),
            source
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        let path = PathBuf::from(std::ffi::OsString::from_vec(vec![0xff]));
        let maintenance = validate_repository_config(
            "schema_version = 1\n[pool.maintain]\ncommand = [\"true\"]\n",
            "fixture",
        )
        .expect("configuration")
        .expect("command");
        for source in [
            MaintenanceSource::Undeclared {
                looked_in: path.clone(),
            },
            MaintenanceSource::Declared {
                document: path,
                maintenance,
            },
        ] {
            assert!(
                serde_json::to_value(source).is_err(),
                "refuse a path JSON cannot round-trip instead of silently replacing bytes"
            );
        }
    }
    for malformed in [
        json!({"source":"unknown"}),
        json!({"source":"declared","from":"/repo","command":["true"],"timeout":"30m","reason":"unexpected"}),
        json!({"source":"host-rule","from":"rule 1","command":["true"]}),
        json!({"source":"undeclared","from":"/repo","command":["true"]}),
        json!({"source":"undeclared","from":"/repo","timeout":"30m"}),
        json!({"source":"undeclared","from":"/repo","reason":"unexpected"}),
        json!({"source":"undeclared","from":"/repo","extra":true}),
        json!({"source":"unreadable","reason":"refused","from":"/repo"}),
        json!({"source":"unreadable","reason":"refused","command":["true"]}),
        json!({"source":"unreadable","reason":"refused","timeout":"30m"}),
    ] {
        assert!(
            serde_json::from_value::<MaintenanceSource>(malformed.clone()).is_err(),
            "refuse source-inconsistent wire data: {malformed}"
        );
    }
    let unreadable = IdentityOutcome::MaintenanceUnreadable {
        reason: "cannot read /repo".to_owned(),
    };
    assert_eq!(
        serde_json::to_value(&unreadable).expect("outcome serializes"),
        json!({"maintenance-unreadable":{"reason":"cannot read /repo"}})
    );
    let ran = SlotOutcome::Ran {
        outcome: MaintenanceOutcome::Succeeded,
        duration_ms: 10,
        log: None,
        disk: Some(onevcs::SlotDisk {
            before_bytes: 8192,
            after_bytes: 4096,
        }),
    };
    assert_eq!(
        serde_json::to_value(&ran).expect("ran serializes"),
        json!({"ran":{"outcome":"succeeded","duration_ms":10,"log":null,"disk":{"before_bytes":8192,"after_bytes":4096}}})
    );
    let contract = repo_file("docs/contract.md");
    for item in ["pub const FILE: &str = \"onevcs.toml\";", "pub fn read_repository_maintenance(path: &Path) -> Result<Option<Maintenance>>;", "pub fn validate_repository_config(document: &str, origin: &str) -> Result<Option<Maintenance>>;", "pub enum MaintenanceSource", "pub struct SlotDisk { pub before_bytes: u64, pub after_bytes: u64 }"] {
        assert!(contract.contains(item), "missing contract item {item}");
    }
}

#[test]
fn repository_maintenance_documentation_summaries_follow_the_contract_source() {
    fn summary(document: &str) -> &str {
        document
            .split_once("<!-- repository-maintenance-summary:start -->")
            .expect("summary start")
            .1
            .split_once("<!-- repository-maintenance-summary:end -->")
            .expect("summary end")
            .0
    }
    let contract = repo_file("docs/contract.md");
    for document in ["docs/inferred-surface.md", "DESIGN.md", "README.md"] {
        assert_eq!(
            summary(&repo_file(document)),
            summary(&contract),
            "{document} must follow the contract's maintenance summary"
        );
    }
    let guidance = repo_file("crates/onevcs/AGENTS.md")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let source = contract.split_whitespace().collect::<Vec<_>>().join(" ");
    for (canonical, fact) in [
        ("onevcs pool declaration PATH", "onevcs pool declaration PATH"),
        ("onevcs.toml", "onevcs.toml"), ("schema_version = 1", "schema_version = 1"),
        ("[pool.maintain]", "[pool.maintain]"), ("non-empty `command`", "non-empty `command`"),
        ("`timeout`", "`timeout`"), ("`Span`", "`Span`"), ("default `30m`", "default `30m`"),
        ("Version 1 refuses unknown keys and tables", "refuse unknown version-1 keys"),
        ("later versions ignore unknown keys", "ignore later schemas' unknown keys"),
        ("publication checkout on its base branch", "publication checkout on its base branch"),
        ("never a slot or session", "never a slot or session"),
        ("repository command first, then the matching host workspaces rule or `default:` when the file or table is absent, otherwise nothing", "repository → host rule/default → none"),
        ("Unreadable files or checkouts block fallback", "Unreadable runs nothing and blocks fallback"),
        ("no default command", "no default command"),
        ("PoolStatus.maintenance", "PoolStatus.maintenance"), ("MaintenanceUnreadable", "MaintenanceUnreadable"),
        ("SlotOutcome::Ran.disk", "SlotOutcome::Ran.disk"), ("before_bytes", "before_bytes"), ("after_bytes", "after_bytes"),
        ("each inode once", "each inode once"), ("following no symlink", "no symlink followed"), ("inside the claim", "inside the claim"),
        ("Measurement errors warn and leave disk null without changing the outcome", "Measurement failures warn and leave disk null without changing command outcomes"),
        ("`duration_ms` times the command alone", "`duration_ms` is command time alone"),
        ("worktree <before> → <after>", "worktree <before> → <after>"),
    ] {
        assert!(source.contains(canonical), "contract must still state {canonical}");
        assert!(guidance.contains(fact), "crate guidance must follow {canonical}: {fact}");
    }
    assert!(guidance.contains("../../docs/contract.md"));
}

#[test]
fn release_sweep_runs_disjoint_workloads_after_its_quality_gate() {
    let workflow: serde_json::Value =
        yaml(&repo_file(".github/workflows/ci.yml")).expect("workflow YAML");
    let runs: Vec<_> = workflow["jobs"]["sweep"]["steps"]
        .as_array()
        .expect("sweep steps")
        .iter()
        .filter_map(|step| step["run"].as_str())
        .collect();
    let gate = runs
        .iter()
        .position(|run| *run == "just ci-tier run -t check")
        .expect("quality gate");
    let workload = runs
        .iter()
        .position(|run| *run == "just workload")
        .expect("release sweep runs workloads");
    assert!(workload > gate);
}

#[test]
fn check_visibility_amendment_states_the_surface_the_crate_exports() {
    let section = regions()
        .0
        .split("## Check visibility: attention, late checks, and what holds a release")
        .nth(1)
        .expect("the check visibility amendment")
        .split("\n## ")
        .next()
        .expect("its body")
        .to_owned();
    let declarations = amendment_declaring("pub struct FollowChecksRequest");
    for declaration in [
        "pub struct FollowedHead { pub change: Url, pub head: Sha }",
        "pub struct FollowedChecks { pub changes: Vec<FollowedChange>, pub cost: ReadCost }",
        "pub fn follow_checks(providers: &Providers, request: &FollowChecksRequest) -> Result<FollowedChecks>;",
        "fn follow_checks(&self, changes: &[(ChangeId, Sha)]) -> Result<FollowedChecks>;",
    ] {
        assert!(declarations.contains(declaration), "{declaration}");
    }
    let holdup = amendment_declaring("pub struct ReleaseHoldup");
    assert!(holdup.contains("pub fn release_holdup(repo: &str) -> Result<ReleaseHoldup>;"));
    assert!(section.contains("pub enum Significance { Milestone, Blocker, Progress, Attention }"));
    for phrase in [
        "onevcs change follow-checks <REPO> --root <R> --change <URL>=<SHA> [--change <URL>=<SHA>]... [--json]",
        "onevcs release holdup <REPO> [--json]",
        "release_change: {head: \"release-plz-*\"}",
        "A reader built before this release refuses an `attention` stamp",
        "`<name> (required — blocks the merge)`",
        "`<name> (not required — does not block)`",
    ] {
        assert!(section.contains(phrase), "{phrase}");
    }

    // The code is what the text says: every declared signature, and the wire spellings.
    let _: fn(
        &Providers<'_>,
        &onevcs::FollowChecksRequest,
    ) -> onevcs::Result<onevcs::FollowedChecks> = onevcs::follow_checks;
    let _: fn(&str) -> onevcs::Result<onevcs::ReleaseHoldup> = onevcs::release_holdup;
    fn seam(
        host: &dyn onevcs::RemoteHost,
        changes: &[(onevcs::ChangeId, onevcs::Sha)],
    ) -> onevcs::Result<onevcs::FollowedChecks> {
        host.follow_checks(changes)
    }
    let _ = seam;
    assert_eq!(
        serde_json::to_value(onevcs::Significance::Attention).expect("a wire word"),
        json!("attention")
    );
    let matcher = onevcs::MatchFields {
        significance: Some(onevcs::Significance::Attention),
        ..Default::default()
    };
    assert_eq!(
        serde_json::to_value(&matcher).expect("matcher wire schema"),
        json!({"significance": "attention"})
    );
    assert!(EventFilter::parse("include: [{significance: attention}]").is_ok());
    let followed = onevcs::FollowedChange {
        change: onevcs::Url::parse("https://github.com/acme-corp/widgets/pull/1").expect("a URL"),
        head: onevcs::Sha("a".repeat(40)),
        checks: Vec::new(),
        outstanding: false,
        superseded: true,
        recorded: 0,
    };
    let fields: Vec<String> = serde_json::to_value(&followed)
        .expect("serializes")
        .as_object()
        .expect("an object")
        .keys()
        .cloned()
        .collect();
    assert_eq!(
        fields,
        [
            "change",
            "head",
            "checks",
            "outstanding",
            "superseded",
            "recorded"
        ]
    );
    let holdup = onevcs::ReleaseHoldup {
        identity: "github.com/acme-corp/widgets".to_owned(),
        declared: false,
        changes: Vec::new(),
        cost: onevcs::ReadCost::default(),
    };
    assert_eq!(
        serde_json::to_value(&holdup).expect("serializes"),
        json!({
            "identity": "github.com/acme-corp/widgets",
            "declared": false,
            "changes": [],
            "cost": {"graphql_points": 0, "rest_requests": 0},
        })
    );
}

/// The fields a `pub struct` a section declares, in order, each as
/// `name: Type` — read off both spellings it uses, the one-line `{ pub a: A, pub b: B }`
/// and one field a line.
fn documented_fields(section: &str, name: &str) -> Vec<String> {
    let opening = format!("pub struct {name} {{");
    let body = section
        .split(&opening)
        .nth(1)
        .unwrap_or_else(|| panic!("the amendment declares {name}"))
        .split('}')
        .next()
        .expect("its body");
    body.split([',', '\n'])
        .map(str::trim)
        .filter(|field| field.starts_with("pub "))
        .map(|field| field.trim_start_matches("pub ").replace(' ', ""))
        .collect()
}

#[test]
fn check_visibility_amendment_declares_each_struct_with_the_fields_the_crate_has() {
    let section = regions()
        .0
        .split("## Check visibility: attention, late checks, and what holds a release")
        .nth(1)
        .expect("the check visibility amendment")
        .split("\n## ")
        .next()
        .expect("its body")
        .to_owned();
    // Each literal below is exhaustive and typed, so a field the crate adds, drops,
    // renames or retypes fails to compile here, and the list beside it is what the
    // amendment must say — so neither side can move without this test.
    let url = onevcs::Url::parse("https://github.com/acme-corp/widgets/pull/1").expect("a URL");
    let head = onevcs::Sha("a".repeat(40));
    let followed_head = onevcs::FollowedHead {
        change: url.clone(),
        head: head.clone(),
    };
    let _ = onevcs::FollowChecksRequest {
        repo: String::new(),
        root: String::new(),
        changes: vec![followed_head],
    };
    let followed = onevcs::FollowedChange {
        change: url.clone(),
        head: head.clone(),
        checks: Vec::<Check>::new(),
        outstanding: false,
        superseded: false,
        recorded: 0_u32,
    };
    let _ = onevcs::FollowedChecks {
        changes: vec![followed],
        cost: onevcs::ReadCost::default(),
    };
    let change = onevcs::ReleaseChange {
        url,
        head_branch: String::new(),
        head,
        draft: false,
        checks: Vec::<Check>::new(),
        verdict: onevcs::ChecksVerdict::Passed,
    };
    let _ = onevcs::ReleaseHoldup {
        identity: String::new(),
        declared: true,
        changes: vec![change],
        cost: onevcs::ReadCost::default(),
    };
    for (name, fields) in [
        (
            "FollowChecksRequest",
            &["repo:String", "root:String", "changes:Vec<FollowedHead>"][..],
        ),
        ("FollowedHead", &["change:Url", "head:Sha"][..]),
        (
            "FollowedChecks",
            &["changes:Vec<FollowedChange>", "cost:ReadCost"][..],
        ),
        (
            "FollowedChange",
            &[
                "change:Url",
                "head:Sha",
                "checks:Vec<Check>",
                "outstanding:bool",
                "superseded:bool",
                "recorded:u32",
            ][..],
        ),
        (
            "ReleaseHoldup",
            &[
                "identity:String",
                "declared:bool",
                "changes:Vec<ReleaseChange>",
                "cost:ReadCost",
            ][..],
        ),
        (
            "ReleaseChange",
            &[
                "url:Url",
                "head_branch:String",
                "head:Sha",
                "draft:bool",
                "checks:Vec<Check>",
                "verdict:ChecksVerdict",
            ][..],
        ),
    ] {
        assert_eq!(documented_fields(&section, name), fields, "{name}");
    }
}

#[test]
fn shared_export_fixtures_match_the_declared_consumer_surface() {
    use onevcs_testing::export_fixtures::*;
    let contract = include_str!("../../../docs/contract.md");
    for declaration in [
        "pub mod export_fixtures {",
        "pub enum Carrier { JpegExif, JpegXmp, PngText, StlHeader, ThreeMfMember, ThreeMfMemberName, GzipPayload, MarkdownText }",
        "pub struct Plant { pub term: String, pub carrier: Carrier }",
        "pub fn sample_set(plant: Option<&Plant>) -> Vec<(String, Vec<u8>)>;",
        "pub fn sample_opaque_patterns() -> Vec<String>;",
        "pub fn lfs_attributes() -> String;",
        "pub enum Encoding { Utf8, Utf16Le, Utf16Be }",
        "pub enum ZipForm { Stored, Deflate, Zip64 }",
        "pub enum Layer { Gzip, Zip { member: String, form: ZipForm }, ZipName { form: ZipForm } }",
        "pub fn layered(text: &str, encoding: Encoding, layers: &[Layer]) -> Vec<u8>;",
        "pub fn gzip_members(texts: &[&str]) -> Vec<u8>;",
        "pub enum UnreadableMember { Encrypted, Lzma }",
        "pub fn zip_with_unreadable_member(kind: UnreadableMember, visible: &str) -> Vec<u8>;",
        "pub fn gzip_of_zeros(decoded_len: u64) -> Vec<u8>;",
    ] {
        assert!(contract.contains(declaration), "missing declaration: {declaration}");
    }
    type SampleFiles = Vec<(String, Vec<u8>)>;
    let _: fn(Option<&Plant>) -> SampleFiles = sample_set;
    let _: fn() -> Vec<String> = sample_opaque_patterns;
    let _: fn() -> String = lfs_attributes;
    let _: fn(&str, Encoding, &[Layer]) -> Vec<u8> = layered;
    let _: fn(&[&str]) -> Vec<u8> = gzip_members;
    let _: fn(UnreadableMember, &str) -> Vec<u8> = zip_with_unreadable_member;
    let _: fn(u64) -> Vec<u8> = gzip_of_zeros;
    let plant = Plant {
        term: "generic".into(),
        carrier: Carrier::MarkdownText,
    };
    let _: String = plant.term;
    let _: Carrier = plant.carrier;
    // Exhaustive matches keep the declared enum sets exact for consumers.
    let _ = |carrier: Carrier| match carrier {
        Carrier::JpegExif
        | Carrier::JpegXmp
        | Carrier::PngText
        | Carrier::StlHeader
        | Carrier::ThreeMfMember
        | Carrier::ThreeMfMemberName
        | Carrier::GzipPayload
        | Carrier::MarkdownText => (),
    };
    let _ = |encoding: Encoding| match encoding {
        Encoding::Utf8 | Encoding::Utf16Le | Encoding::Utf16Be => (),
    };
    let _ = |form: ZipForm| match form {
        ZipForm::Stored | ZipForm::Deflate | ZipForm::Zip64 => (),
    };
    let _ = |layer: Layer| match layer {
        Layer::Gzip => (),
        Layer::Zip { member, form } => {
            let _: String = member;
            let _: ZipForm = form;
        }
        Layer::ZipName { form } => {
            let _: ZipForm = form;
        }
    };
    let _ = |kind: UnreadableMember| match kind {
        UnreadableMember::Encrypted | UnreadableMember::Lzma => (),
    };
}

#[test]
fn the_adoption_amendment_states_the_surface_the_crate_exports() {
    let section = regions()
        .0
        .split("## Whether a release adoption can ever complete is answered here")
        .nth(1)
        .expect("the adoption amendment")
        .split("\n## ")
        .next()
        .expect("its body")
        .to_owned();
    let declarations = amendment_declaring("pub struct AdoptionVerdict");
    for declared in [
        "pub fn opens_change_request(&self) -> bool;",
        "pub fn adoption_check(query: &AdoptionQuery) -> Result<AdoptionVerdict>;",
        "pub const ADOPTION_VERDICT_VERSION: u32 = 1;",
        "pub enum AdoptionState { Completes, NeverCompletes, Unanswered }",
        "pub struct AdoptionRefusal { pub rule: AdoptionRule, pub reason: String }",
        "pub enum AdoptionRule { PublishedNoTarget, ConsumesUndeclaredTarget, Uninstalled, DefaultTaken }",
        "pub enum AdoptionSource { Rule { index: usize, file: PathBuf }, Default { file: PathBuf }, BuiltIn }",
    ] {
        assert!(declarations.contains(declared), "{declared}");
    }
    for phrase in [
        "onevcs release check-adoption <PRODUCER> --consumer <REPO> [--adoption fast|published] \
         [--consumes <TARGET>] [--policy <MERGE_POLICY>] [--json]",
        "`published-no-target`",
        "`consumes-undeclared-target`",
        "`uninstalled`",
        "`default-taken`",
        "installs: [npm:onetaskgraph-cli, pypi:onejudge-cli]",
        "**`rule` is an open set within version 1.**",
        "adds an `installs` field",
        "exits `0` for `completes`, `1` for `never-completes` and `3` for `unanswered`",
    ] {
        assert!(section.contains(phrase), "{phrase}");
    }
    // The publication policy decides no rule: the engine holds a consumer that opens no
    // change request unlanded until its release and then lands it, so the two rules that
    // read it were withdrawn and no document may name them again.
    let (contract, readme) = (contract(), repo_file("README.md"));
    for withdrawn in ["fast-no-change-request", "consumes-without-change-request"] {
        assert!(
            !contract.contains(withdrawn),
            "docs/contract.md names {withdrawn}"
        );
        assert!(!readme.contains(withdrawn), "README.md names {withdrawn}");
    }

    // The code is what the text says: the signatures, each struct's fields in order, and
    // every wire spelling.
    let _: fn(&onevcs::AdoptionQuery) -> onevcs::Result<onevcs::AdoptionVerdict> =
        onevcs::adoption_check;
    let _: fn(&onevcs::MergePolicy) -> bool = onevcs::MergePolicy::opens_change_request;
    assert_eq!(onevcs::ADOPTION_VERDICT_VERSION, 1);
    // Exhaustive, so a source the crate adds or reshapes fails to compile here.
    let _ = |rule: onevcs::AdoptionRule| match rule {
        onevcs::AdoptionRule::PublishedNoTarget => (),
        onevcs::AdoptionRule::ConsumesUndeclaredTarget => (),
        onevcs::AdoptionRule::Uninstalled => (),
        onevcs::AdoptionRule::DefaultTaken => (),
    };
    let _ = |source: onevcs::AdoptionSource| match source {
        onevcs::AdoptionSource::Rule { index: _, file: _ } => (),
        onevcs::AdoptionSource::Default { file: _ } => (),
        onevcs::AdoptionSource::BuiltIn => (),
    };
    let _ = onevcs::AdoptionQuery {
        consumer: String::new(),
        producer: String::new(),
        adoption: Some(onevcs::Adoption::Fast),
        consumes: None::<onevcs::TargetName>,
        consumer_policy: Some(onevcs::MergePolicy::ChangeOpen),
    };
    let _ = onevcs::ReleaseFacts {
        adoption: Some(onevcs::ResolvedAdoption {
            rung: onevcs::Adoption::Fast,
            from: onevcs::AdoptionSource::BuiltIn,
        }),
        targets: Vec::<onevcs::TargetName>::new(),
        default_target: None,
        declaration: None::<onevcs::DeclarationSource>,
        opens_change_request: true,
        findings: Vec::<String>::new(),
    };
    let verdict = onevcs::AdoptionVerdict {
        schema_version: 1,
        consumer: "github.com/acme-corp/app".to_owned(),
        producer: "github.com/acme-corp/widgets".to_owned(),
        adoption: onevcs::Adoption::Published,
        releasing: true,
        target: None,
        state: onevcs::AdoptionState::NeverCompletes,
        refusals: vec![onevcs::AdoptionRefusal {
            rule: onevcs::AdoptionRule::PublishedNoTarget,
            reason: "the consumer … ".to_owned(),
        }],
        unanswered: None,
    };
    let documented: serde_json::Value = serde_json::from_str(&amendment_block_declaring(
        "json",
        "\"published-no-target\"",
    ))
    .expect("the amendment's verdict is JSON");
    assert_eq!(
        serde_json::to_value(&verdict).expect("serializes"),
        documented
    );
    for (name, fields) in [
        (
            "AdoptionQuery",
            &[
                "consumer:String",
                "producer:String",
                "adoption:Option<Adoption>",
                "consumes:Option<TargetName>",
                "consumer_policy:Option<MergePolicy>",
            ][..],
        ),
        (
            "ResolvedAdoption",
            &["rung:Adoption", "from:AdoptionSource"][..],
        ),
        (
            "AdoptionVerdict",
            &[
                "schema_version:u32",
                "consumer:String",
                "producer:String",
                "adoption:Adoption",
                "releasing:bool",
                "target:Option<TargetName>",
                "state:AdoptionState",
                "refusals:Vec<AdoptionRefusal>",
                "unanswered:Option<String>",
            ][..],
        ),
        (
            "ReleaseFacts",
            &[
                "adoption:Option<ResolvedAdoption>",
                "targets:Vec<TargetName>",
                "default_target:Option<TargetName>",
                "declaration:Option<DeclarationSource>",
                "opens_change_request:bool",
                "findings:Vec<String>",
            ][..],
        ),
    ] {
        assert_eq!(documented_fields(&declarations, name), fields, "{name}");
    }
    for (rule, spelled) in [
        (
            onevcs::AdoptionRule::PublishedNoTarget,
            "published-no-target",
        ),
        (
            onevcs::AdoptionRule::ConsumesUndeclaredTarget,
            "consumes-undeclared-target",
        ),
        (onevcs::AdoptionRule::Uninstalled, "uninstalled"),
        (onevcs::AdoptionRule::DefaultTaken, "default-taken"),
    ] {
        assert_eq!(serde_json::to_value(rule).expect("a word"), json!(spelled));
        assert_eq!(rule.as_str(), spelled);
    }
    for (state, spelled) in [
        (onevcs::AdoptionState::Completes, "completes"),
        (onevcs::AdoptionState::NeverCompletes, "never-completes"),
        (onevcs::AdoptionState::Unanswered, "unanswered"),
    ] {
        assert_eq!(serde_json::to_value(state).expect("a word"), json!(spelled));
    }
}

#[test]
fn the_repository_declared_policy_amendment_states_the_surface_the_crate_has() {
    let section = regions()
        .0
        .split("## Repository-declared publication policy")
        .nth(1)
        .expect("the repository-declared policy amendment")
        .split("\n## ")
        .next()
        .expect("its body")
        .to_owned();
    let declared = only_block("rust", &section, "the repository-declared policy amendment");
    // Each shape the crate has, spelled in the words the amendment declares it in…
    for spelled in [
        "pub enum PolicyDeclaration {",
        "Declared { document: PathBuf },",
        "Undeclared { looked_in: PathBuf },",
        "Unreadable { reason: String },",
        "pub declaration: PolicyDeclaration,",
        "pub policy: Option<ResolvedPolicy>,",
        "pub release: Option<ReleaseFacts>,",
    ] {
        assert!(
            declared.contains(spelled),
            "the amendment must declare {spelled}"
        );
    }
    // …and the crate held to them: the match is exhaustive and each binding is typed,
    // so a variant added or a field retyped fails to compile here rather than leaving
    // the amendment behind.
    let variant = |declaration: onevcs::PolicyDeclaration| match declaration {
        onevcs::PolicyDeclaration::Declared { document } => {
            let _: PathBuf = document;
            "Declared { document: PathBuf },"
        }
        onevcs::PolicyDeclaration::Undeclared { looked_in } => {
            let _: PathBuf = looked_in;
            "Undeclared { looked_in: PathBuf },"
        }
        onevcs::PolicyDeclaration::Unreadable { reason } => {
            let _: String = reason;
            "Unreadable { reason: String },"
        }
    };
    for declaration in [
        onevcs::PolicyDeclaration::Declared {
            document: PathBuf::from("/repo/onevcs.toml"),
        },
        onevcs::PolicyDeclaration::Undeclared {
            looked_in: PathBuf::from("/repo"),
        },
        onevcs::PolicyDeclaration::Unreadable {
            reason: String::new(),
        },
    ] {
        assert!(declared.contains(variant(declaration)));
    }
    let _: fn(&onevcs::ResolvedPolicy) -> &onevcs::PolicyDeclaration = |policy| &policy.declaration;
    // The three fields the amendment gives `RulesCheck`, at the types it gives them.
    type Reported<'c> = (
        &'c onevcs::PolicyDeclaration,
        &'c Option<onevcs::ResolvedPolicy>,
        &'c Option<onevcs::ReleaseFacts>,
    );
    let _: fn(&onevcs::RulesCheck) -> Reported<'_> =
        |checked| (&checked.declaration, &checked.policy, &checked.release);
    // The `rules check` surface the struct literal near the top of the contract spells.
    let rules_check = amendment_declaring("pub struct RulesCheck {");
    for spelled in [
        "pub declaration: PolicyDeclaration,",
        "pub policy: Option<ResolvedPolicy>,",
        "pub release: Option<ReleaseFacts> }",
    ] {
        assert!(
            rules_check.contains(spelled),
            "RulesCheck must declare {spelled}"
        );
    }
}

#[test]
fn the_worktree_reuse_amendment_declares_its_fields_and_spells_both_outcomes_as_serde_does() {
    let declarations = amendment_declaring("pub enum WorktreeReuse");
    for field in [
        "SessionRequest     pub worktree_of: Option<SessionToken>",
        "Session            pub worktree_reuse: Option<WorktreeReuse>",
        "WorkspaceCapacity  pub waiting_on: Option<SessionToken>",
        "Reused { session: SessionToken, worktree: PathBuf }",
        "Declined { session: SessionToken, reason: String }",
    ] {
        assert!(
            declarations.contains(field),
            "the amendment no longer declares {field:?}: {declarations}"
        );
    }
    // The two outcomes as the amendment spells them read back as the type and are
    // written back byte for byte.
    let fixture = amendment_block_declaring("json", "\"outcome\": \"reused\"");
    let lines: Vec<&str> = fixture.lines().collect();
    assert_eq!(lines.len(), 2, "one line per outcome: {fixture}");
    let reused: onevcs::WorktreeReuse =
        serde_json::from_str(lines[0]).expect("the reused fixture reads");
    assert!(matches!(reused, onevcs::WorktreeReuse::Reused { .. }));
    let declined: onevcs::WorktreeReuse =
        serde_json::from_str(lines[1]).expect("the declined fixture reads");
    assert!(matches!(declined, onevcs::WorktreeReuse::Declined { .. }));
    for (line, value) in lines.iter().zip([&reused, &declined]) {
        assert_eq!(
            serde_json::to_value(value).expect("serializes"),
            serde_json::from_str::<Value>(line).expect("JSON")
        );
    }
    // Unset, each field is omitted, so the objects are what they always were; set, it
    // round-trips.
    let request = |worktree_of: Option<SessionToken>| SessionRequest {
        placement: onevcs::Placement::Shared,
        resume_bundle: None,
        repo: "onevcs".to_owned(),
        branch: None,
        branch_name: None,
        branch_prefix: None,
        base: None,
        execution_checkout: None,
        pool: None,
        overflow: None,
        labels: Default::default(),
        refuse_conflicts: false,
        caller_merges_base: false,
        worktree_of,
    };
    assert_eq!(
        serde_json::to_value(request(None)).expect("a session request serializes"),
        json!({"repo": "onevcs", "branch": null, "base": null, "execution_checkout": null})
    );
    let asked = serde_json::to_value(request(Some(SessionToken("s-0123456789ab".into()))))
        .expect("a session request serializes");
    assert_eq!(asked["worktree_of"], json!("s-0123456789ab"));
    let round: SessionRequest = serde_json::from_value(asked).expect("it reads back");
    assert_eq!(
        round.worktree_of,
        Some(SessionToken("s-0123456789ab".into()))
    );
    let session = |worktree_reuse| Session {
        sealed_bundle: None,
        token: SessionToken("s-0123456789ab".into()),
        worktree: PathBuf::from("/abs/worktree"),
        branch: "feature".into(),
        base: "main".into(),
        conflict: None,
        worktree_reuse,
    };
    let unasked = serde_json::to_value(session(None)).expect("a session serializes");
    assert!(unasked.get("worktree_reuse").is_none(), "{unasked}");
    let carried = serde_json::to_value(session(Some(declined.clone()))).expect("serializes");
    assert_eq!(carried["worktree_reuse"]["outcome"], json!("declined"));
    let read: Session = serde_json::from_value(carried).expect("reads back");
    assert_eq!(read.worktree_reuse, Some(declined));
}

#[test]
fn the_close_amendment_declares_its_surface_and_spells_closed_as_serde_does() {
    let declarations = amendment_declaring("pub struct CloseRequest");
    for declared in [
        "pub fn close_change(providers: &Providers, request: &CloseRequest) -> Result<Closed>;",
        "fn close_change(&self, change: &ChangeId, comment: &str) -> Result<ReadCost>;",
        "pub enum CloseOutcome { Closed, AlreadyClosed }",
        "pub enum BranchRemoval { Deleted, AlreadyGone }",
    ] {
        assert!(
            declarations.contains(declared),
            "the amendment no longer declares {declared:?}: {declarations}"
        );
    }
    let fixture = amendment_block_declaring("json", "\"branch_removal\": \"deleted\"");
    let closed: onevcs::Closed = serde_json::from_str(&fixture).expect("the fixture reads");
    assert_eq!(closed.outcome, onevcs::CloseOutcome::Closed);
    assert_eq!(closed.branch_removal, onevcs::BranchRemoval::Deleted);
    assert_eq!(
        serde_json::to_value(&closed).expect("serializes"),
        serde_json::from_str::<Value>(&fixture).expect("JSON"),
        "written back as the amendment spells it"
    );
    for (outcome, word) in [
        (onevcs::CloseOutcome::Closed, "closed"),
        (onevcs::CloseOutcome::AlreadyClosed, "already-closed"),
    ] {
        assert_eq!(serde_json::to_value(outcome).expect("serializes"), word);
    }
    for (removal, word) in [
        (onevcs::BranchRemoval::Deleted, "deleted"),
        (onevcs::BranchRemoval::AlreadyGone, "already-gone"),
    ] {
        assert_eq!(serde_json::to_value(removal).expect("serializes"), word);
    }
    let usage = usage_in(&regions().0)
        .into_iter()
        .find(|body| body.starts_with("onevcs change close "))
        .expect("the amendment spells the `change close` usage");
    assert_eq!(
        spelled_flags(&usage),
        parser_flags(&["change", "close"]),
        "the amendment's `change close` usage and the parser disagree about its flags"
    );
}

#[test]
fn sealed_session_contract_matches_types_cli_and_serialized_fields() {
    use onevcs::{Candidate, Placement, ReleaseMessage, Released};

    let declarations = amendment_declaring("pub enum Placement");
    for spelling in [
        "Sealed { root: PathBuf }",
        "pub placement: Placement",
        "pub resume_bundle: Option<PathBuf>",
        "pub sealed_bundle: Option<PathBuf>",
        "pub struct Candidate { pub tree: String, pub base: String }",
        "pub struct ReleaseMessage { pub subject: String, pub body: Option<String> }",
        "pub struct Released { pub branch: String, pub commit: String, pub tree: String }",
        "fn prepare_release(&self, token: &SessionToken) -> Result<Candidate>;",
        "fn release_session(&self, token: &SessionToken, tree: &str, message: &ReleaseMessage) -> Result<Released>;",
    ] {
        assert!(declarations.contains(spelling), "missing {spelling}");
    }
    let _: fn(&dyn Vcs, &SessionToken) -> onevcs::Result<Candidate> =
        |vcs, token| vcs.prepare_release(token);
    let _: fn(&dyn Vcs, &SessionToken, &str, &ReleaseMessage) -> onevcs::Result<Released> =
        |vcs, token, tree, message| vcs.release_session(token, tree, message);
    let root = PathBuf::from("/sealed");
    let mut request = SessionRequest {
        repo: "project".to_owned(),
        placement: Placement::Shared,
        resume_bundle: None,
        branch: None,
        branch_name: None,
        branch_prefix: None,
        base: None,
        execution_checkout: None,
        pool: None,
        overflow: None,
        labels: Default::default(),
        refuse_conflicts: false,
        caller_merges_base: false,
        worktree_of: None,
    };
    let old = serde_json::to_value(&request).expect("request JSON");
    assert!(old.get("placement").is_none());
    assert!(old.get("resume_bundle").is_none());
    assert_eq!(
        serde_json::from_value::<SessionRequest>(old)
            .expect("old request")
            .placement,
        Placement::Shared
    );
    request.placement = Placement::Sealed { root };
    request.resume_bundle = Some(PathBuf::from("/sealed/earlier.bundle"));
    let encoded = serde_json::to_value(&request).expect("request JSON");
    assert_eq!(encoded["placement"]["kind"], "sealed");
    assert_eq!(
        serde_json::from_value::<SessionRequest>(encoded).expect("sealed request"),
        request
    );
    let candidate = Candidate {
        tree: "tree".to_owned(),
        base: "base".to_owned(),
    };
    assert_eq!(
        serde_json::to_value(candidate).expect("candidate JSON"),
        serde_json::json!({"tree":"tree", "base":"base"})
    );
    let message = ReleaseMessage {
        subject: "feat: public".to_owned(),
        body: None,
    };
    let encoded = serde_json::to_value(&message).expect("message JSON");
    assert!(encoded.get("body").is_none());
    assert_eq!(
        serde_json::from_value::<ReleaseMessage>(encoded).expect("message"),
        message
    );
    let released = Released {
        branch: "feature".to_owned(),
        commit: "commit".to_owned(),
        tree: "tree".to_owned(),
    };
    assert_eq!(
        serde_json::to_value(released).expect("release JSON"),
        serde_json::json!({"branch":"feature", "commit":"commit", "tree":"tree"})
    );
    assert_eq!(
        parser_flags(&["session", "prepare-release"]),
        BTreeSet::new()
    );
    assert_eq!(
        parser_flags(&["session", "release"]),
        BTreeSet::from(["tree".to_owned(), "subject".to_owned(), "body".to_owned()])
    );
    let amendment = regions().0;
    for reason in [
        "candidate-changed",
        "not-released",
        "sealed_bundle",
        "resume_bundle",
    ] {
        assert!(amendment.contains(reason), "contract names {reason}");
    }
}

#[test]
fn a_store_s_retention_and_the_workload_it_is_budgeted_at_are_stated_once() {
    let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let between = |text: &str, before: &str, after: &str| -> i64 {
        let found: BTreeSet<i64> = text
            .split(before)
            .skip(1)
            .filter_map(|rest| {
                rest.split_once(after)?
                    .0
                    .replace([',', '_'], "")
                    .parse()
                    .ok()
            })
            .collect();
        assert_eq!(found.len(), 1, "{before:?} .. {after:?}: {found:?}");
        found.into_iter().next().expect("one figure")
    };

    // The durations, as the amendment says them and as the code keeps them.
    let amended = words(&regions().0);
    let plain_hours = between(
        &amended,
        "the same lines, from ",
        " hours after that hour ended",
    );
    let kept_days = between(
        &amended,
        "<YYYY-MM-DD>/` from ",
        " days after that day ended",
    );
    let due_hours = between(&amended, "finds the last compaction ", " or more hours old");
    assert!(amended.contains("no other is started for an hour after it"));
    let compact = repo_file("crates/onevcs/src/usage/compact.rs");
    for (constant, unit, stated) in [
        ("PLAIN_FOR", "hours", plain_hours),
        ("KEPT_FOR", "days", kept_days),
        ("DUE_AFTER", "hours", due_hours),
        ("STARTED_FOR", "hours", 1),
    ] {
        let declared = format!("const {constant}: Duration = Duration::{unit}({stated});");
        assert!(compact.contains(&declared), "{declared}");
    }
    let report = repo_file("crates/onevcs-usage-report/src/select.rs");
    let declared = format!("const RETENTION_DAYS: i64 = {kept_days};");
    assert!(report.contains(&declared), "{declared}");
    // A recorder leaves an hour's file alone an hour before a compaction may replace it.
    let late_hours = plain_hours - 1;
    let store = repo_file("crates/onevcs-usage/src/store.rs");
    let declared = format!("const LATE_AFTER_HOURS: i128 = {late_hours};");
    assert!(store.contains(&declared), "{declared}");

    // Each place a person reads them.
    let documented = |file: &str| words(&repo_file(file).replace("///", "").replace("//!", ""));
    let mut cli = Cli::command();
    let help = cli
        .find_subcommand_mut("usage")
        .and_then(|usage| usage.find_subcommand_mut("compact"))
        .expect("the parser takes `usage compact`")
        .render_long_help()
        .to_string();
    for (place, text, stated) in [
        (
            "the amendments",
            amended.clone(),
            vec![
                format!("keeps a machine's store to {kept_days} days"),
                format!("within their {kept_days} days"),
                format!("Nothing older than those {kept_days} days"),
                format!("A record is late from {late_hours} hours after its hour **ended**"),
                format!("may be replaced from {plain_hours} hours after it ended"),
            ],
        ),
        (
            "README.md",
            documented("README.md"),
            vec![
                format!("this machine's own calls for {kept_days} days"),
                format!(
                    "kept for {kept_days} days, compressed once they are {plain_hours} hours old"
                ),
                format!("once the last compaction is {due_hours} hours old"),
            ],
        ),
        (
            "`onevcs usage compact --help`",
            words(&help),
            vec![
                format!("records that are {plain_hours} hours old"),
                format!("delete those that are {kept_days} days old"),
                format!("once the last is {due_hours} hours old"),
            ],
        ),
        (
            "`onevcs::usage::compact`",
            documented("crates/onevcs/src/usage.rs"),
            vec![
                format!("each hour that ended {plain_hours} or more hours ago"),
                format!("each day that ended {kept_days} or more days ago"),
                format!("once the last is {due_hours} hours old"),
            ],
        ),
        (
            "`onevcs_usage`",
            documented("crates/onevcs-usage/src/lib.rs"),
            vec![
                format!("from {plain_hours} hours after the hour ended"),
                format!("written {late_hours} or more hours after the hour ended"),
            ],
        ),
    ] {
        for stated in stated {
            assert!(text.contains(&stated), "{place} does not say {stated:?}");
        }
    }

    // The days the store's size is projected from are that retention's.
    let workload = |file: &str| repo_file(&format!("crates/onevcs/tests/usage-workload/{file}"));
    let (plain_days, compressed_days) = (plain_hours / 24, kept_days - plain_hours / 24);
    let projected = format!("(plain * {plain_days} + compressed * {compressed_days})");
    assert!(
        workload("usage-budget.mjs").contains(&projected),
        "{projected}"
    );
    // So are the days the latency is measured beside, each from the first old enough to compress.
    let copied = format!(
        "const OLDER_DAYS: std::ops::RangeInclusive<i64> = {plain_days}..={};",
        kept_days - 1
    );
    assert!(workload("main.rs").contains(&copied), "{copied}");
    let budgets = words(&workload("budgets.yaml"));
    for stated in [
        format!("{plain_days} days of plain raw hours and {compressed_days} days of compressed raw hours"),
        format!("plain bytes times {plain_days} plus"),
        format!("compresses it to times {compressed_days}."),
        format!("beside {compressed_days} days of compressed raw hours"),
        format!("kept raw for {kept_days} days with hours {plain_hours} or more hours old compressed"),
    ] {
        assert!(budgets.contains(&stated), "{stated}");
    }

    // And the day they are measured over is the one the journey writes.
    let day = workload("day.rs");
    for (constant, stated) in [
        (
            "RECORDS",
            [
                ("synthesized day of ", " records"),
                ("Workload: ", " records a day"),
            ],
        ),
        (
            "PEAK",
            [
                ("its peak hour ", " records"),
                ("5,000 an hour on average, ", " in the peak hour"),
            ],
        ),
        (
            "REFUSED",
            [
                ("records of which ", " were made after"),
                ("in the peak hour, ", " of them refused"),
            ],
        ),
    ] {
        let written = between(&day, &format!("pub const {constant}: usize = "), ";");
        for (before, after) in stated {
            assert_eq!(between(&budgets, before, after), written, "{constant}");
        }
    }
}

/// The action's journeys name a job's instance and artifact by this fixture and not by the
/// contract itself, which would run them, over a release build, for every edit of it.
#[test]
fn the_usage_action_s_fixture_names_a_job_s_instance_and_artifact_as_the_contract_does() {
    let parsed = |text: &str| serde_json::from_str::<Value>(text).expect("it is JSON");
    let fixture = parsed(&repo_file("crates/onevcs/tests/fixtures/usage-ci-job.json"));
    let instances = only_block(
        "json usage-ci-instances",
        &regions().0,
        "the contract's amendments",
    );
    assert_eq!(fixture["instances"], parsed(&instances));
    let contract = contract();
    let (_, stated) = contract
        .split_once("An artifact's name is\n`")
        .expect("the contract names the artifact");
    let (artifact, _) = stated.split_once('`').expect("the name is closed");
    assert_eq!(fixture["artifact_name"], artifact);
}

/// Spelled as `docs/contract.md` spells a usage line, so the two compare as text.
fn usage_of(name: &str) -> String {
    let parser = Cli::command();
    let command = parser
        .find_subcommand(name)
        .unwrap_or_else(|| panic!("the parser has `{name}`"));
    let mut usage = format!("onevcs {name}");
    for arg in command
        .get_arguments()
        .filter(|arg| arg.get_long() != Some("help"))
    {
        let long = arg.get_long().map(|long| format!("--{long}"));
        let value = arg.get_action().takes_values().then(|| {
            let [value] = arg.get_value_names().expect("its value is named") else {
                panic!("{arg:?} takes one value at a time");
            };
            format!("<{value}>")
        });
        let spelled = [long, value].into_iter().flatten().collect::<Vec<_>>();
        let spelled = spelled.join(" ");
        let spelled = if arg.is_required_set() {
            spelled
        } else {
            format!("[{spelled}]")
        };
        let repeats = matches!(arg.get_action(), clap::ArgAction::Append);
        usage.push_str(&format!(" {spelled}{}", if repeats { "..." } else { "" }));
    }
    usage
}

#[test]
fn the_branch_replacement_amendment_states_the_command_and_the_function_as_they_are() {
    let documented = usage_in(&regions().0)
        .into_iter()
        .find(|body| body.starts_with("onevcs replace-branch "))
        .expect("the amendment spells the `replace-branch` usage");
    assert_eq!(documented.trim(), usage_of("replace-branch"));

    let signature = |source: &str, ends: char| -> String {
        let (_, after) = source
            .split_once("pub fn replace_branch(")
            .expect("it declares the function");
        let (signature, _) = after.split_once(ends).expect("the signature ends");
        let compact: String = signature.split_whitespace().collect();
        compact.replace(",)", ")")
    };
    assert_eq!(
        signature(&amendment_declaring("pub struct ReplaceBranchRequest"), ';'),
        signature(&repo_file("crates/onevcs/src/lib.rs"), '{'),
    );
}

#[test]
fn the_branch_replacement_types_carry_exactly_the_fields_the_amendment_declares() {
    let declarations = amendment_declaring("pub struct ReplaceBranchRequest");
    let source = repo_file("crates/onevcs/src/replace_branch.rs");
    for name in ["ReplaceBranchRequest", "ReplacedBranch"] {
        assert_eq!(
            documented_fields(&declarations, name),
            documented_fields(&source, name),
            "{name}"
        );
    }
    let declared = |name: &str| -> BTreeSet<String> {
        documented_fields(&declarations, name)
            .iter()
            .filter_map(|field| field.split_once(':'))
            .map(|(field, _)| field.to_owned())
            .collect()
    };
    let keys = |value: &Value| -> BTreeSet<String> {
        value
            .as_object()
            .expect("an object")
            .keys()
            .cloned()
            .collect()
    };
    let mut request = onevcs::ReplaceBranchRequest {
        repo: "widgets".to_owned(),
        branch: "feature/thing".to_owned(),
        expected_head: "a".repeat(40),
        rewritten: "b".repeat(40),
        term_scope: onevcs::TermScope::Identities(Vec::new()),
    };
    let wire = serde_json::to_value(&request).expect("a request serializes");
    assert_eq!(keys(&wire), declared("ReplaceBranchRequest"));
    request.term_scope = onevcs::TermScope::Registry;
    let wire = serde_json::to_value(&request).expect("a request serializes");
    assert!(wire.get("term_scope").is_none(), "{wire}");
    let read: onevcs::ReplaceBranchRequest = serde_json::from_value(wire).expect("it reads back");
    assert_eq!(read, request);

    let replaced = onevcs::ReplacedBranch {
        identity: "github.com/acme-corp/widgets".to_owned(),
        branch: request.branch,
        remote: "https://github.com/acme-corp/widgets.git".to_owned(),
        old_head: onevcs::Sha(request.expected_head),
        new_head: onevcs::Sha(request.rewritten),
    };
    let wire = serde_json::to_value(&replaced).expect("an answer serializes");
    assert_eq!(keys(&wire), declared("ReplacedBranch"));
    // The event's payload is this value, so the amendment's payload is held to it too.
    let (_, payload) = regions()
        .0
        .split_once("- `branch-replaced`: `{")
        .map(|(before, after)| (before.to_owned(), after.to_owned()))
        .expect("the amendment states the payload");
    let payload: BTreeSet<String> = payload
        .split_once('}')
        .expect("the payload closes")
        .0
        .split(", ")
        .map(str::to_owned)
        .collect();
    assert_eq!(keys(&wire), payload);
    let read: onevcs::ReplacedBranch = serde_json::from_value(wire).expect("it reads back");
    assert_eq!(read, replaced);
}

#[test]
fn a_reopen_that_restored_no_base_is_declared_and_serialized_as_the_amendment_spells_it() {
    let declarations = amendment_declaring("pub struct ReopenRequest");
    for declared in [
        "pub restore_base_at: Option<Sha>,                    // omitted when None",
        "pub struct Reopened { pub change: Url, pub restored_base: Option<String>, pub cost: \
         ReadCost }",
        "pub fn reopen_change(providers: &Providers, request: &ReopenRequest) -> \
         Result<Reopened>;",
    ] {
        assert!(
            declarations.contains(declared),
            "the amendment no longer declares: {declared}"
        );
    }
    let (amendments, _) = regions();
    for stated in [
        "onevcs change reopen <CHANGE> [--restore-base-at <COMMIT>] [--repo <R>] [--json]",
        "`\"restored_base\": null` in `--json`",
        "one `change-reopened` `{change_url, restored_base, at}`\n(both `null` for a reopen \
         that restored no base)",
    ] {
        assert!(
            amendments.contains(stated),
            "the amendment no longer states: {stated}"
        );
    }

    // The types are the declared ones — these literals stop compiling otherwise — and
    // serialize as the amendment says: an absent commit omitted, an absent restored base
    // written as `null`.
    let change = url::Url::parse("https://github.com/acme-corp/stacked/pull/2").expect("a URL");
    let request = onevcs::ReopenRequest {
        repo: "github.com/acme-corp/stacked".to_owned(),
        change: change.clone(),
        restore_base_at: None,
    };
    let written = serde_json::to_value(&request).expect("a request serializes");
    assert!(written.get("restore_base_at").is_none(), "{written}");
    let read: onevcs::ReopenRequest = serde_json::from_value(written).expect("and reads back");
    assert_eq!(read, request);
    let reopened = onevcs::Reopened {
        change,
        restored_base: None,
        cost: onevcs::ReadCost::default(),
    };
    let written = serde_json::to_value(&reopened).expect("an answer serializes");
    assert_eq!(written.get("restored_base"), Some(&serde_json::Value::Null));
    let read: onevcs::Reopened = serde_json::from_value(written).expect("and reads back");
    assert_eq!(read, reopened);
}
