//! The record contract, driven through the real `record()` and `read()` against a real
//! store. `cargo nextest` runs each test in a process of its own, which is what makes
//! setting this process's environment safe here.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

use onevcs_usage::{
    child_env, ci, labels, machine, manager_session, rate_limit_source, read, record, root,
    set_process_labels, set_process_manager_session, with_labels, Ci, Cost, CostBasis, CostUnit,
    Credential, Error, Fingerprint, Kind, Outcome, RateLimit, RateLimitKind, RateLimitSource,
    Record, CI_INSTANCE_ENV, DIR_ENV, DISABLE_ENV, LABELS_ENV, MACHINE_ENV, MANAGER_SESSION_ENV,
    SCHEMA_VERSION,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use time::macros::{datetime, format_description};
use time::{Duration, OffsetDateTime};

/// The record's types compiled again with their `JsonSchema` derives, which `cfg(test)`
/// switches on here and leaves off in the library under test.
#[allow(
    dead_code,
    reason = "only the types' schema is read; the library's own copy is driven"
)]
#[path = "../src/model.rs"]
mod model;

const SCHEMA_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/schema/record.v1.json");
const MAX_LINE: usize = 4096;

/// Where a child process finds the records it is to write.
const JOB_ENV: &str = "ONEVCS_USAGE_TEST_JOB";

const SESSION_ENVS: [&str; 5] = [
    MANAGER_SESSION_ENV,
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_SESSION_ID",
    "CODEX_THREAD_ID",
    "CODEX_SESSION_ID",
];

/// A scratch store this process writes to, with nothing inherited from whatever ran the
/// suite.
fn scratch() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a scratch directory");
    for name in [
        LABELS_ENV,
        DISABLE_ENV,
        MACHINE_ENV,
        CI_INSTANCE_ENV,
        "ONEVCS_HOME",
    ]
    .into_iter()
    .chain(SESSION_ENVS)
    {
        std::env::remove_var(name);
    }
    std::env::set_var(DIR_ENV, dir.path());
    dir
}

/// `OffsetDateTime` to the millisecond, which is what the store keeps.
fn millis(at: OffsetDateTime) -> OffsetDateTime {
    at.replace_millisecond(at.millisecond())
        .expect("the same millisecond")
}

fn hours_ago(hours: i64) -> OffsetDateTime {
    millis(OffsetDateTime::now_utc() - Duration::hours(hours))
}

fn sample(at: OffsetDateTime) -> Record {
    Record {
        schema_version: SCHEMA_VERSION,
        at,
        machine: "host-a".into(),
        tool: "onevcs".into(),
        tool_version: "0.74.0".into(),
        caller: "onevcs".into(),
        kind: Kind::Rest,
        method: "GET".into(),
        route: "/repos/{owner}/{repo}/pulls?head&state".into(),
        operation: None,
        repository: Some("acme/widgets".into()),
        status: Some(200),
        outcome: Outcome::Answered,
        ambiguous: false,
        rate_limit_kind: None,
        cost: Cost {
            unit: CostUnit::Requests,
            amount: 1,
            basis: CostBasis::Counted,
        },
        credential: Some(credential("ghp_", "sample")),
        rate_limit: Some(RateLimit {
            resource: "core".into(),
            limit: 5000,
            remaining: 4999,
            used: 1,
            reset: 1_797_600_000,
            source: RateLimitSource::Charged,
        }),
        duration_ms: Some(120),
        ci: Some(Ci {
            repository: "acme/widgets".into(),
            workflow: "CI".into(),
            job: "gate".into(),
            run_id: "123".into(),
            run_attempt: "1".into(),
            instance: "c42".into(),
            runner_os: "Linux".into(),
        }),
        manager_session: None,
        labels: BTreeMap::new(),
        labels_truncated: false,
        labels_removed: 0,
        fields_truncated: false,
    }
}

/// The fingerprint and type a writer records for a token, by the contract's rule.
fn credential(prefix: &str, rest: &str) -> Credential {
    let digest = Sha256::digest(format!("{prefix}{rest}"));
    let digits: String = digest.iter().take(4).map(|b| format!("{b:02x}")).collect();
    let token_type = match prefix {
        "ghp_" => "classic-pat",
        "github_pat_" => "fine-grained-pat",
        "gho_" => "oauth",
        "ghu_" => "user-to-server",
        "ghs_" => "installation",
        _ => "unknown",
    };
    Credential {
        fingerprint: Fingerprint::try_from(digits).expect("8 hex digits"),
        token_type: token_type.into(),
    }
}

/// Every file under `directory`, in path order.
fn files_under(directory: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let Ok(entries) = std::fs::read_dir(directory) else {
        return files;
    };
    for entry in entries {
        let path = entry.expect("a readable entry").path();
        if path.is_dir() {
            files.extend(files_under(&path));
        } else {
            files.push(path);
        }
    }
    files.sort();
    files
}

/// The bytes of the one line a store holds, its newline included.
fn only_line(store: &Path) -> String {
    let files = files_under(store);
    assert_eq!(files.len(), 1, "one file: {files:?}");
    let text = std::fs::read_to_string(&files[0]).expect("a readable store");
    assert_eq!(text.matches('\n').count(), 1, "one line");
    assert!(text.ends_with('\n'), "a whole line");
    assert!(text.len() <= MAX_LINE, "{} bytes", text.len());
    text
}

/// Writes `given` under `labels` twice, each time to a store of its own, and answers the
/// line — the same both times — with the record it holds.
fn written(given: &Record, labels: &BTreeMap<String, String>) -> (String, Record) {
    let pairs: Vec<(&str, &str)> = labels.iter().map(|(k, v)| (&**k, &**v)).collect();
    let lines = [(); 2].map(|()| {
        let store = tempfile::tempdir().expect("a scratch store");
        std::env::set_var(DIR_ENV, store.path());
        with_labels(&pairs, || record(given));
        only_line(store.path())
    });
    assert_eq!(lines[0], lines[1], "the same input yields the same line");
    let parsed = serde_json::from_str(&lines[0]).expect("the line is a record");
    (lines[0].clone(), parsed)
}

/// Everything from epoch to far ahead.
fn read_all(store: &Path) -> Vec<Record> {
    read(
        store,
        datetime!(1970-01-01 0:00 UTC),
        datetime!(2200-01-01 0:00 UTC),
    )
    .collect::<Result<_, _>>()
    .expect("every line is a record")
}

// ---- The size rules, recomputed here from the contract's words by trying every prefix
// and measuring with the real serialiser, so the crate's arithmetic is not its own proof.

fn serialised_len(text: &str) -> usize {
    serde_json::to_string(text).expect("a string").len() - 2
}

/// The longest prefix of `text` that, followed by `…`, satisfies `fits`.
fn longest_prefix(text: &str, fits: impl Fn(&str) -> bool) -> Option<String> {
    // Asked first only because the answer is usually no, and every prefix is then spared.
    if !fits("…") {
        return None;
    }
    let ends: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
    ends.into_iter()
        .rev()
        .map(|end| format!("{}…", &text[..end]))
        .find(|candidate| fits(candidate))
}

fn expected_field(given: &str, bound: usize) -> String {
    if serialised_len(given) <= bound {
        return given.to_owned();
    }
    longest_prefix(given, |text| serialised_len(text) <= bound).expect("… fits every bound")
}

fn expected_route(given: &str) -> String {
    if serialised_len(given) <= 128 {
        return given.to_owned();
    }
    let parts = |text: &str, separator: &str| {
        let cut: Vec<String> = text
            .split(separator)
            .map(|p| expected_field(p, 32))
            .collect();
        cut.join(separator)
    };
    let cut = match given.split_once('?') {
        Some((path, query)) => format!("{}?{}", parts(path, "/"), parts(query, "&")),
        None => parts(given, "/"),
    };
    expected_field(&cut, 128)
}

/// What the label rule makes of `labels` beside the fields `line` holds.
fn expected_labels(
    line: &Record,
    labels: &BTreeMap<String, String>,
) -> (BTreeMap<String, String>, u16) {
    let fits = |labels: &BTreeMap<String, String>, removed: u16| {
        let candidate = Record {
            labels: labels.clone(),
            labels_truncated: true,
            labels_removed: removed,
            ..line.clone()
        };
        serde_json::to_string(&candidate).expect("a record").len() < MAX_LINE
    };
    let mut kept = labels.clone();
    let mut by_length: Vec<(&String, &String)> = labels.iter().collect();
    by_length.sort_by_key(|(key, value)| (std::cmp::Reverse(serialised_len(value)), *key));
    for (key, value) in by_length {
        if fits(&kept, 0) {
            return (kept, 0);
        }
        if serialised_len(value) <= '…'.len_utf8() {
            continue;
        }
        let shorter = longest_prefix(value, |text| {
            let mut tried = kept.clone();
            tried.insert(key.clone(), text.to_owned());
            fits(&tried, 0)
        });
        kept.insert(key.clone(), shorter.unwrap_or_else(|| "…".to_owned()));
    }
    let mut removed = 0;
    while !fits(&kept, removed) {
        kept.pop_last().expect("a record without labels fits");
        removed += 1;
    }
    (kept, removed)
}

/// `count` labels of five nearby lengths, each shared by several of them, so both the
/// longest-first order and its tie by key show in what is cut.
fn many_labels(count: usize, length: usize) -> BTreeMap<String, String> {
    (0..count)
        .map(|n| {
            let value: String = "v\"é€".chars().cycle().take(length - n % 5).collect();
            (format!("onevcs.key-{n:03}"), value)
        })
        .collect()
}

/// Asserts that `line` is `given` but for the labels, `manager_session` and the three
/// truncation fields.
fn assert_given_otherwise(line: &Record, given: &Record) {
    let restored = Record {
        manager_session: given.manager_session.clone(),
        labels: given.labels.clone(),
        labels_truncated: given.labels_truncated,
        labels_removed: given.labels_removed,
        fields_truncated: given.fields_truncated,
        ..line.clone()
    };
    assert_eq!(&restored, given);
}

#[test]
fn the_committed_schema_is_the_one_the_types_generate() {
    let generated = schemars::generate::SchemaSettings::draft2020_12()
        .for_serialize()
        .into_generator()
        .into_root_schema_for::<model::Record>();
    let generated = serde_json::to_string_pretty(&generated).expect("a schema") + "\n";
    if std::env::var_os("ONEVCS_USAGE_WRITE_SCHEMA").is_some() {
        std::fs::write(SCHEMA_PATH, &generated).expect("a writable schema");
    }
    let committed = std::fs::read_to_string(SCHEMA_PATH)
        .expect("the committed schema")
        .replace("\r\n", "\n");
    assert_eq!(
        committed, generated,
        "schema/record.v1.json is not what Record generates; a stored shape that changed is \
         a new SCHEMA_VERSION, and an unreleased one is regenerated with \
         ONEVCS_USAGE_WRITE_SCHEMA=1"
    );
    let schema: Value = serde_json::from_str(&committed).expect("the schema is JSON");
    for key in ["labels_truncated", "labels_removed", "fields_truncated"] {
        assert!(schema["properties"][key].is_object(), "{key}");
    }
    let required = schema["required"].as_array().expect("required keys").len();
    let declared = schema["properties"].as_object().expect("properties").len();
    assert_eq!(required, declared, "every key is on every record");
}

#[test]
fn labels_over_the_limit_are_cut_longest_value_first() {
    let _store = scratch();
    set_process_manager_session("session-1");
    let mut given = sample(hours_ago(1));
    given.manager_session = Some("not the resolver's".into());
    let labels = many_labels(16, 250);

    let (line, record) = written(&given, &labels);

    assert_given_otherwise(&record, &given);
    assert_eq!(record.manager_session.as_deref(), Some("session-1"));
    assert!(record.labels_truncated);
    assert_eq!(record.labels_removed, 0);
    assert!(!record.fields_truncated);
    assert!(
        line.len() > MAX_LINE - 8,
        "the space is used: {}",
        line.len()
    );
    assert_eq!(record.labels, expected_labels(&record, &labels).0);
    let cut: Vec<_> = record
        .labels
        .iter()
        .filter(|(k, v)| labels[*k] != **v)
        .collect();
    assert!(!cut.is_empty() && cut.len() < labels.len());
    assert!(cut.iter().all(|(_, value)| value.ends_with('…')));
}

#[test]
fn labels_that_do_not_fit_cut_are_removed_greatest_key_first() {
    let _store = scratch();
    let given = sample(hours_ago(1));
    let labels = many_labels(220, 40);

    let (_, record) = written(&given, &labels);

    assert_given_otherwise(&record, &given);
    assert_eq!(record.manager_session, None);
    assert!(record.labels_truncated);
    let removed = usize::from(record.labels_removed);
    assert!(removed > 0);
    assert_eq!(record.labels.len(), labels.len() - removed);
    assert!(
        record
            .labels
            .keys()
            .eq(labels.keys().take(record.labels.len())),
        "the removed labels are the greatest keys"
    );
    assert!(record.labels.values().all(|value| value.ends_with('…')));
    let expected = expected_labels(&record, &labels);
    assert_eq!((record.labels, record.labels_removed), expected);
}

#[test]
fn values_no_longer_than_the_ellipsis_are_kept_whole_and_only_removed() {
    let _store = scratch();
    let given = sample(hours_ago(1));
    let mut labels: BTreeMap<String, String> = ["", "v", "\"", "é", "abc", "€"]
        .into_iter()
        .cycle()
        .take(220)
        .enumerate()
        .map(|(n, value)| (format!("onevcs.key-{n:03}"), value.to_owned()))
        .collect();
    labels.insert("onevcs.key-000".into(), "long enough to cut".into());

    let (line, record) = written(&given, &labels);

    assert_given_otherwise(&record, &given);
    assert!(record.labels_truncated && !record.fields_truncated);
    let removed = usize::from(record.labels_removed);
    assert!(removed > 0);
    let mut kept = labels.clone();
    kept.insert("onevcs.key-000".into(), "…".into());
    let mut kept = kept.into_iter();
    assert!(record
        .labels
        .clone()
        .into_iter()
        .eq(kept.by_ref().take(labels.len() - removed)));
    let (key, value) = kept.next().expect("the last label removed");
    let entry = format!(",{}:{}", Value::from(key), Value::from(value));
    assert!(
        line.len() + entry.len() > MAX_LINE,
        "no more are removed than must be: {} bytes",
        line.len()
    );
    let expected = expected_labels(&record, &labels);
    assert_eq!((record.labels, record.labels_removed), expected);
}

#[test]
fn one_byte_over_the_limit_removes_a_label_where_no_value_can_be_cut() {
    let _store = scratch();
    let given = sample(hours_ago(1));
    let mut labels = map(&[("k00", "")]);
    let (line, _) = written(&given, &labels);

    // Beside its key, `,"":""` is six bytes.
    let mut room = MAX_LINE - line.len();
    while room > 0 {
        let entry = if room <= 70 { room } else { 60 };
        let key = format!("k{:02}", labels.len());
        labels.insert(format!("{key:x<width$}", width = entry - 6), String::new());
        room -= entry;
    }
    let (line, record) = written(&given, &labels);
    assert_eq!(line.len(), MAX_LINE);
    assert_eq!(record.labels, labels);
    assert!(!record.labels_truncated);

    labels.insert("k00".into(), "v".into());
    let (_, record) = written(&given, &labels);
    assert!(record.labels_truncated);
    assert_eq!(record.labels_removed, 1);
    labels.pop_last();
    assert_eq!(record.labels, labels);
}

#[test]
fn a_record_at_the_limit_is_left_alone_and_one_byte_more_cuts_one_value() {
    let _store = scratch();
    let given = sample(hours_ago(1));
    let mut labels = map(&[("k.00", "first")]);
    let (line, record) = written(&given, &labels);
    assert_eq!(record.labels, labels);
    assert!(!record.labels_truncated && !record.fields_truncated);
    assert_eq!(record.labels_removed, 0);

    // Beside its value, `,"k.NN":""` is ten bytes.
    let mut room = MAX_LINE - line.len();
    while room > 0 {
        let value = if room <= 266 { room - 10 } else { 200 };
        labels.insert(format!("k.{:02}", labels.len()), "x".repeat(value));
        room -= value + 10;
    }
    let (line, record) = written(&given, &labels);
    assert_eq!(line.len(), MAX_LINE);
    assert_eq!(record.labels, labels);
    assert!(!record.labels_truncated);

    labels.insert("k.00".into(), "first!".into());
    let (_, record) = written(&given, &labels);
    assert!(record.labels_truncated);
    assert_eq!(record.labels_removed, 0);
    let cut: Vec<_> = record
        .labels
        .iter()
        .filter(|(k, v)| labels[*k] != **v)
        .collect();
    assert_eq!(cut.len(), 1, "{cut:?}");
    assert!(cut[0].1.ends_with('…'));
}

#[test]
fn an_overlong_machine_is_cut_to_its_bound_and_labels_fit_what_is_left() {
    let _store = scratch();
    let mut given = sample(hours_ago(1));
    given.machine = "m".repeat(5000);
    let labels = many_labels(16, 250);

    let (_, record) = written(&given, &labels);

    assert_eq!(record.machine, format!("{}…", "m".repeat(61)));
    assert!(record.fields_truncated && record.labels_truncated);
    let expected = expected_labels(&record, &labels);
    assert_eq!((record.labels.clone(), record.labels_removed), expected);
    let machine_restored = Record {
        machine: given.machine.clone(),
        ..record
    };
    assert_given_otherwise(&machine_restored, &given);
}

#[test]
fn every_field_at_its_bound_is_written_as_given_and_leaves_the_labels_their_room() {
    let _store = scratch();
    set_process_manager_session(&"s".repeat(64));
    let mut given = extreme(|bound| "x".repeat(bound));
    given.route = format!("/{}", "r".repeat(127));

    let (line, record) = written(&given, &BTreeMap::new());

    assert!(!record.fields_truncated);
    assert_given_otherwise(&record, &given);
    assert!(line.len() < 1700, "{} bytes before any label", line.len());
}

/// A record whose bounded fields but `route` are `value(bound)` and whose integers are at
/// their types' maximum.
fn extreme(value: impl Fn(usize) -> String) -> Record {
    Record {
        machine: value(64),
        tool: value(24),
        tool_version: value(24),
        caller: value(64),
        kind: Kind::Graphql,
        method: value(10),
        operation: Some(value(64)),
        repository: Some(value(100)),
        status: Some(u16::MAX),
        outcome: Outcome::RateLimited,
        rate_limit_kind: Some(RateLimitKind::Secondary),
        cost: Cost {
            unit: CostUnit::Requests,
            amount: u32::MAX,
            basis: CostBasis::LowerBound,
        },
        credential: Some(Credential {
            token_type: value(24),
            ..credential("ghs_", "extreme")
        }),
        rate_limit: Some(RateLimit {
            resource: value(32),
            limit: u32::MAX,
            remaining: u32::MAX,
            used: u32::MAX,
            reset: u32::MAX,
            source: RateLimitSource::RateLimitEndpoint,
        }),
        duration_ms: Some(u64::MAX),
        ci: Some(Ci {
            repository: value(100),
            workflow: value(64),
            job: value(64),
            run_id: value(20),
            run_attempt: value(10),
            instance: value(32),
            runner_os: value(16),
        }),
        ..sample(hours_ago(1))
    }
}

/// Two short escapes, a control character's long one, and a three- and a four-byte
/// character: everything a byte cut can land inside.
const TOKENS: [char; 5] = ['"', '\\', '\u{1}', '€', '😀'];

/// Whether cutting `text`'s serialised bytes at `offset` would split an escape or a
/// character.
fn splits_a_token(text: &str, offset: usize) -> bool {
    let mut at = 0;
    text.chars().any(|c| {
        let start = at;
        at += serialised_len(c.encode_utf8(&mut [0; 4]));
        start < offset && offset < at
    })
}

/// A value over `bound` with `token` across the last byte its content may reach beside
/// `…`, and a control character's escape across the bound itself.
fn hostile(bound: usize, token: char) -> String {
    let start = bound - if token == '😀' { 5 } else { 4 };
    let tail: String = TOKENS.iter().collect();
    let value = format!("{}{token}\u{1}{tail}{tail}", "a".repeat(start));
    assert!(splits_a_token(&value, bound - 3), "{token:?} at {bound}");
    assert!(splits_a_token(&value, bound), "{token:?} at {bound}");
    value
}

/// A route whose long segments are hostile to their own bound and which, once they are
/// cut, is hostile to the whole route's.
fn hostile_route(token: char) -> String {
    let segment = hostile(32, token);
    (0..32)
        .map(|pad| {
            let pad = "p".repeat(pad);
            format!("/repos/{{owner}}/{{repo}}/{segment}/{{n}}/{segment}/{pad}/{token}\u{1}/{segment}?{segment}")
        })
        .find(|route| {
            let cut = route.split('/').map(|part| expected_field(part, 32));
            let cut = cut.collect::<Vec<_>>().join("/");
            splits_a_token(&cut, 125) && splits_a_token(&cut, 128)
        })
        .expect("a padding that puts a token across both")
}

#[test]
fn a_maximal_record_is_cut_to_every_bound_and_still_written_whole() {
    let _store = scratch();
    let schema: Value =
        serde_json::from_str(&std::fs::read_to_string(SCHEMA_PATH).expect("the schema"))
            .expect("the schema is JSON");
    let schema = jsonschema::validator_for(&schema).expect("a valid schema");
    let labels = many_labels(120, 250);

    for (token, session_len) in TOKENS.into_iter().zip([65, 66, 100, 199, 200]) {
        let session = "S".repeat(session_len);
        set_process_manager_session(&session);
        let mut given = extreme(|bound| hostile(bound, token));
        given.route = hostile_route(token);
        given.manager_session = Some("another shape / entirely".into());

        let (line, record) = written(&given, &labels);

        let value: Value = serde_json::from_str(&line).expect("the line is JSON");
        if let Err(error) = schema.validate(&value) {
            panic!("{token:?}: {error} at {}", error.instance_path());
        }
        let mut expected = extreme(|bound| expected_field(&hostile(bound, token), bound));
        expected.at = given.at;
        expected.route = expected_route(&given.route);
        expected.manager_session = Some(expected_field(&session, 64));
        expected.fields_truncated = true;
        expected.labels_truncated = true;
        (expected.labels, expected.labels_removed) = expected_labels(&expected, &labels);
        assert_eq!(record, expected, "{token:?}");
        assert!(record.labels_removed > 0);
        assert!(serialised_len(&record.route) <= 128 && record.route.ends_with('…'));
        assert!(record.route.starts_with("/repos/{owner}/{repo}/"));
    }
}

#[test]
fn a_route_is_cut_by_segment_before_it_is_cut_whole() {
    let _store = scratch();
    let long = "s".repeat(60);
    let mut given = sample(hours_ago(1));

    given.route = format!(
        "/repos/{{owner}}/{{repo}}/{long}/{{n}}/{long}?{}&up",
        "k".repeat(40)
    );
    let (_, record) = written(&given, &BTreeMap::new());
    let part = format!("{}…", "s".repeat(29));
    assert_eq!(
        record.route,
        format!(
            "/repos/{{owner}}/{{repo}}/{part}/{{n}}/{part}?{}…&up",
            "k".repeat(29)
        )
    );
    assert!(record.fields_truncated);

    given.route = format!("/repos/{{owner}}/{{repo}}/commits/{long}");
    let (_, record) = written(&given, &BTreeMap::new());
    assert_eq!(
        record.route, given.route,
        "a route within its bound is not cut"
    );
    assert!(!record.fields_truncated);
}

#[test]
fn a_route_without_a_query_is_cut_by_segment_too() {
    let _store = scratch();
    let long = "s".repeat(60);
    let mut given = sample(hours_ago(1));
    given.route = format!("/{long}/{long}/{{n}}/{long}");
    let (_, record) = written(&given, &BTreeMap::new());
    let part = format!("{}…", "s".repeat(29));
    assert_eq!(record.route, format!("/{part}/{part}/{{n}}/{part}"));
    assert!(record.fields_truncated);
}

#[test]
fn every_character_json_escapes_is_counted_as_it_is_written() {
    let _store = scratch();
    for c in ('\0'..='\u{1f}').chain(['"', '\\', '/', '\u{7f}', '\u{2028}']) {
        let text: String = std::iter::repeat_n(c, 70).collect();
        let mut given = sample(hours_ago(1));
        given.machine = text.clone();
        let (_, record) = written(&given, &BTreeMap::new());
        assert_eq!(record.machine, expected_field(&text, 64), "{c:?}");
    }
}

#[test]
fn a_record_with_nothing_optional_and_each_word_of_the_contract_is_kept() {
    let store = scratch();
    let bare = Record {
        repository: None,
        status: None,
        outcome: Outcome::Unanswered,
        credential: None,
        rate_limit: None,
        duration_ms: None,
        ci: None,
        ..sample(hours_ago(1))
    };
    let mut given = vec![(bare.clone(), "/outcome", "unanswered")];
    for (outcome, word) in [
        (Outcome::Answered, "answered"),
        (Outcome::Refused, "refused"),
        (Outcome::RateLimited, "rate-limited"),
        (Outcome::Cached, "cached"),
    ] {
        let record = Record {
            outcome,
            ..bare.clone()
        };
        given.push((record, "/outcome", word));
    }
    for (kind, word) in [(Kind::Rest, "rest"), (Kind::Graphql, "graphql")] {
        let record = Record {
            kind,
            ..bare.clone()
        };
        given.push((record, "/kind", word));
    }
    for (kind, word) in [
        (RateLimitKind::Primary, "primary"),
        (RateLimitKind::Secondary, "secondary"),
    ] {
        let record = Record {
            rate_limit_kind: Some(kind),
            ..bare.clone()
        };
        given.push((record, "/rate_limit_kind", word));
    }
    for (unit, word) in [
        (CostUnit::Requests, "requests"),
        (CostUnit::Points, "points"),
    ] {
        let cost = Cost { unit, ..bare.cost };
        let record = Record {
            cost,
            ..bare.clone()
        };
        given.push((record, "/cost/unit", word));
    }
    for (basis, word) in [
        (CostBasis::Counted, "counted"),
        (CostBasis::Uncharged, "uncharged"),
        (CostBasis::Reported, "reported"),
        (CostBasis::LowerBound, "lower-bound"),
        (CostBasis::NotRun, "not-run"),
    ] {
        let cost = Cost { basis, ..bare.cost };
        let record = Record {
            cost,
            ..bare.clone()
        };
        given.push((record, "/cost/basis", word));
    }
    for (source, word) in [
        (RateLimitSource::RateLimitEndpoint, "rate-limit-endpoint"),
        (RateLimitSource::Charged, "charged"),
    ] {
        let rate_limit = sample(bare.at).rate_limit;
        let record = Record {
            rate_limit: rate_limit.map(|reading| RateLimit { source, ..reading }),
            ambiguous: true,
            ..bare.clone()
        };
        given.push((record, "/rate_limit/source", word));
    }

    for (given, _, _) in &given {
        record(given);
    }
    let text = std::fs::read_to_string(hour_file(store.path(), bare.at, ".jsonl")).expect("lines");
    let lines: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).expect("a JSON line"))
        .collect();
    assert_eq!(lines.len(), given.len());
    for (line, (_, at, word)) in lines.iter().zip(&given) {
        assert_eq!(line.pointer(at).and_then(Value::as_str), Some(*word));
    }
    for key in [
        "operation",
        "repository",
        "status",
        "rate_limit_kind",
        "credential",
        "rate_limit",
        "duration_ms",
        "ci",
        "manager_session",
    ] {
        assert_eq!(lines[0].get(key), Some(&Value::Null), "{key}");
    }
    let given: Vec<Record> = given.into_iter().map(|(record, _, _)| record).collect();
    assert_eq!(read_all(store.path()), given);
}

#[test]
fn more_labels_removed_than_can_be_counted_are_counted_as_the_most() {
    let store = scratch();
    let labels: BTreeMap<String, String> = (0..70_000)
        .map(|n| (format!("k{n:05}"), String::new()))
        .collect();
    let pairs: Vec<(&str, &str)> = labels.iter().map(|(k, v)| (&**k, &**v)).collect();
    with_labels(&pairs, || record(&sample(hours_ago(1))));
    only_line(store.path());
    let record = read_all(store.path()).remove(0);
    assert!(record.labels_truncated);
    assert_eq!(record.labels_removed, u16::MAX);
    assert!(labels.len() - record.labels.len() > usize::from(u16::MAX));
    assert!(!record.labels.is_empty());
}

#[test]
fn no_token_reaches_the_store_or_a_child_and_every_line_holds_exactly_the_contracts_keys() {
    let store = scratch();
    let sentinel = "SENTINEL0123456789abcdefSENTINEL";
    let prefixes = ["ghp_", "github_pat_", "gho_", "ghu_", "ghs_"];
    let mut tokens: Vec<String> = prefixes.iter().map(|p| format!("{p}{sentinel}")).collect();
    tokens.push(format!("ghp_gh-{sentinel}"));
    tokens.push(format!("ghs_github-{sentinel}"));
    std::env::set_var("GH_TOKEN", &tokens[5]);
    std::env::set_var("GITHUB_TOKEN", &tokens[6]);
    set_process_labels(&[("onevcs.command", "publish")]);

    for prefix in prefixes {
        let mut given = sample(hours_ago(1));
        given.credential = Some(credential(prefix, sentinel));
        record(&given);
        given.credential = None;
        record(&given);
    }

    let keys = |value: &Value| -> BTreeSet<String> {
        value
            .as_object()
            .expect("an object")
            .keys()
            .cloned()
            .collect()
    };
    let set = |names: &[&str]| -> BTreeSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    };
    let mut lines = 0;
    let mut types = BTreeSet::new();
    let mut fingerprints = BTreeSet::new();
    for file in files_under(store.path()) {
        let text = std::fs::read_to_string(&file).expect("a readable store");
        for token in &tokens {
            assert!(!text.contains(token.as_str()), "{}", file.display());
        }
        assert!(!text.contains(sentinel), "{}", file.display());
        for line in text.lines() {
            lines += 1;
            let line: Value = serde_json::from_str(line).expect("a JSON line");
            assert_eq!(
                keys(&line),
                set(&[
                    "schema_version",
                    "at",
                    "machine",
                    "tool",
                    "tool_version",
                    "caller",
                    "kind",
                    "method",
                    "route",
                    "operation",
                    "repository",
                    "status",
                    "outcome",
                    "ambiguous",
                    "rate_limit_kind",
                    "cost",
                    "credential",
                    "rate_limit",
                    "duration_ms",
                    "ci",
                    "manager_session",
                    "labels",
                    "labels_truncated",
                    "labels_removed",
                    "fields_truncated",
                ])
            );
            assert_eq!(keys(&line["cost"]), set(&["unit", "amount", "basis"]));
            assert_eq!(
                keys(&line["rate_limit"]),
                set(&["resource", "limit", "remaining", "used", "reset", "source"])
            );
            assert_eq!(
                keys(&line["ci"]),
                set(&[
                    "repository",
                    "workflow",
                    "job",
                    "run_id",
                    "run_attempt",
                    "instance",
                    "runner_os",
                ])
            );
            if !line["credential"].is_null() {
                assert_eq!(keys(&line["credential"]), set(&["fingerprint", "type"]));
                let text = |key: &str| line["credential"][key].as_str().expect("text").to_owned();
                types.insert(text("type"));
                fingerprints.insert(text("fingerprint"));
            }
        }
    }
    assert_eq!(lines, 10);
    assert_eq!(
        types,
        set(&[
            "classic-pat",
            "fine-grained-pat",
            "oauth",
            "user-to-server",
            "installation"
        ])
    );
    let given = prefixes.map(|prefix| credential(prefix, sentinel).fingerprint);
    assert_eq!(
        fingerprints,
        set(&given.each_ref().map(Fingerprint::as_str))
    );
    for (name, value) in child_env() {
        assert!(!value.contains(sentinel), "{name}");
    }

    // And a token handed over as a fingerprint is refused, without being repeated.
    let refused = Fingerprint::try_from(tokens[0].clone()).expect_err("not a fingerprint");
    assert!(!refused.to_string().contains(sentinel));
    for near in ["ABCDEF01", "abcdef0", "abcdef012", "abcdefg0"] {
        assert!(Fingerprint::try_from(near.to_owned()).is_err(), "{near}");
    }
}

fn day_and_hour(at: OffsetDateTime) -> (String, String) {
    let format = |description| at.format(description).expect("a formatted time");
    (
        format(format_description!("[year]-[month]-[day]")),
        format(format_description!("[hour]")),
    )
}

fn hour_file(store: &Path, at: OffsetDateTime, suffix: &str) -> PathBuf {
    let (day, hour) = day_and_hour(at);
    store
        .join("records")
        .join(day)
        .join(format!("{hour}{suffix}"))
}

#[test]
fn each_record_lands_in_its_own_hours_file_under_the_configured_root() {
    let store = scratch();
    let nearly_late = millis(OffsetDateTime::now_utc() - Duration::minutes(47 * 60 - 1));
    let times = [hours_ago(0), hours_ago(1), hours_ago(25), nearly_late];
    for at in times {
        record(&sample(at));
    }
    let expected: BTreeSet<PathBuf> = times
        .iter()
        .map(|at| hour_file(store.path(), *at, ".jsonl"))
        .collect();
    assert_eq!(expected.len(), times.len());
    assert_eq!(
        files_under(store.path())
            .into_iter()
            .collect::<BTreeSet<_>>(),
        expected
    );
    for at in times {
        let line = std::fs::read_to_string(hour_file(store.path(), at, ".jsonl")).expect("a file");
        assert_eq!(
            serde_json::from_str::<Record>(&line).expect("a record"),
            sample(at)
        );
    }

    // An instant given in another offset is filed, and written, in UTC.
    let elsewhere = tempfile::tempdir().expect("a scratch store");
    std::env::set_var(DIR_ENV, elsewhere.path());
    let offset = time::UtcOffset::from_hms(-7, -30, 0).expect("an offset");
    record(&sample(times[1].to_offset(offset)));
    assert_eq!(
        files_under(elsewhere.path()),
        [hour_file(elsewhere.path(), times[1], ".jsonl")]
    );
    assert!(only_line(elsewhere.path()).contains(r#"Z","machine""#));
}

#[test]
fn a_time_is_stored_with_exactly_three_fractional_digits_and_never_rounded_up() {
    let _store = scratch();
    for (at, stored) in [
        (
            datetime!(2026-01-02 03:04:05.120_999_999 UTC),
            "2026-01-02T03:04:05.120Z",
        ),
        (
            datetime!(2026-12-31 23:59:59.999_999_999 UTC),
            "2026-12-31T23:59:59.999Z",
        ),
        (
            datetime!(2026-01-02 03:04:05 UTC),
            "2026-01-02T03:04:05.000Z",
        ),
    ] {
        let (line, record) = written(&sample(at), &BTreeMap::new());
        let value: Value = serde_json::from_str(&line).expect("the line is JSON");
        assert_eq!(value["at"], stored);
        assert_eq!(record.at, millis(at));
    }
}

#[test]
fn the_root_is_the_usage_directory_then_the_onevcs_home_then_the_users() {
    let store = scratch();
    let home = tempfile::tempdir().expect("a scratch home");
    let user = tempfile::tempdir().expect("a scratch user home");
    let user_home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::set_var("ONEVCS_HOME", home.path());
    std::env::set_var(user_home, user.path());
    let at = hours_ago(1);

    let cases = [
        (Some(DIR_ENV), store.path().to_owned()),
        (Some("ONEVCS_HOME"), home.path().join("usage")),
        (None, user.path().join(".onevcs").join("usage")),
    ];
    for (named_by, expected) in cases {
        assert_eq!(root().as_deref(), Some(&*expected));
        record(&sample(at));
        assert_eq!(files_under(&expected), [hour_file(&expected, at, ".jsonl")]);
        if let Some(name) = named_by {
            // Set to nothing is refused rather than passed over, so nothing is written
            // into the next root down.
            std::env::set_var(name, "");
            assert_eq!(root(), None, "{name}");
            record(&sample(at));
            std::env::remove_var(name);
        }
    }
    std::env::remove_var(user_home);
    assert_eq!(root(), None, "a process with no home has no store");
    record(&sample(at));
    std::env::set_var(user_home, "");
    assert_eq!(root(), None, "nor has one whose home is empty");
    record(&sample(at));
    for directory in [store.path(), home.path(), user.path()] {
        assert_eq!(files_under(directory).len(), 1);
    }
}

#[test]
fn the_machine_is_the_one_named_then_the_host() {
    let _store = scratch();
    let host = machine();
    assert!(!host.is_empty() && host == host.trim());
    let asked = Command::new("hostname")
        .output()
        .expect("a host name to compare");
    let asked = String::from_utf8(asked.stdout).expect("a host name is text");
    assert!(
        host.eq_ignore_ascii_case(asked.trim()),
        "{host} and {asked}"
    );
    std::env::set_var(MACHINE_ENV, "build-7");
    assert_eq!(machine(), "build-7");
    std::env::set_var(MACHINE_ENV, "");
    assert_eq!(machine(), host);
}

/// Where a child process writes the machine it answers.
#[cfg(unix)]
const MACHINE_ANSWER_ENV: &str = "ONEVCS_USAGE_TEST_MACHINE_ANSWER";

/// A host name is asked for once a process, so each case is this test run again.
#[cfg(unix)]
#[test]
fn a_host_with_no_usable_name_is_unknown() {
    use std::os::unix::fs::PermissionsExt;

    if let Some(answer) = std::env::var_os(MACHINE_ANSWER_ENV) {
        std::fs::write(answer, machine()).expect("a writable answer");
        return;
    }
    let _store = scratch();
    let published = std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|name| name.trim().to_owned())
        .ok()
        .filter(|name| !name.is_empty());
    for (hostname, expected) in [
        (None, "unknown"),
        (Some("echo liar; exit 1"), "unknown"),
        (Some("echo ' '"), "unknown"),
        (Some(r"printf '\377\n'"), "unknown"),
        (Some("echo ' named '"), "named"),
    ] {
        let path = tempfile::tempdir().expect("a scratch PATH");
        if let Some(script) = hostname {
            let program = path.path().join("hostname");
            std::fs::write(&program, format!("#!/bin/sh\n{script}\n")).expect("a program");
            let executable = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(&program, executable).expect("an executable program");
        }
        let answer = path.path().join("answer");
        let status = Command::new(std::env::current_exe().expect("this test binary"))
            .args([
                "--exact",
                "a_host_with_no_usable_name_is_unknown",
                "--quiet",
            ])
            .env(MACHINE_ANSWER_ENV, &answer)
            .env("PATH", path.path())
            .stdout(std::process::Stdio::null())
            .status()
            .expect("a child process");
        assert!(status.success());
        let answer = std::fs::read_to_string(&answer).expect("the child's answer");
        // A name the kernel publishes is used without asking.
        let expected = published.as_deref().unwrap_or(expected);
        assert_eq!(answer, expected, "{hostname:?}");
    }
}

#[cfg(unix)]
#[test]
fn a_variable_that_is_not_text_is_passed_over() {
    use std::os::unix::ffi::OsStrExt;

    let _store = scratch();
    let host = machine();
    let not_text = std::ffi::OsStr::from_bytes(b"\xff");
    for name in [
        MACHINE_ENV,
        LABELS_ENV,
        MANAGER_SESSION_ENV,
        "GITHUB_REPOSITORY",
    ] {
        std::env::set_var(name, not_text);
    }
    std::env::set_var("CLAUDE_CODE_SESSION_ID", "next");
    std::env::set_var("GITHUB_ACTIONS", "true");
    assert_eq!(machine(), host);
    assert_eq!(labels(), BTreeMap::new());
    assert_eq!(manager_session().as_deref(), Some("next"));
    assert_eq!(ci().expect("a CI job").repository, "");
}

#[test]
fn the_ci_job_is_read_from_the_runner_and_is_nothing_outside_one() {
    let _store = scratch();
    for (name, value) in [
        ("GITHUB_REPOSITORY", "acme/widgets"),
        ("GITHUB_WORKFLOW", "CI"),
        ("GITHUB_JOB", "gate"),
        ("GITHUB_RUN_ID", "987"),
        ("GITHUB_RUN_ATTEMPT", "2"),
        ("RUNNER_OS", "Linux"),
    ] {
        std::env::set_var(name, value);
    }
    let mut expected = Ci {
        repository: "acme/widgets".into(),
        workflow: "CI".into(),
        job: "gate".into(),
        run_id: "987".into(),
        run_attempt: "2".into(),
        instance: String::new(),
        runner_os: "Linux".into(),
    };
    std::env::remove_var("GITHUB_ACTIONS");
    assert_eq!(ci(), None);
    std::env::set_var("GITHUB_ACTIONS", "true");
    assert_eq!(ci().as_ref(), Some(&expected));
    std::env::set_var(CI_INSTANCE_ENV, "c555");
    expected.instance = "c555".into();
    assert_eq!(ci().as_ref(), Some(&expected));
    std::env::remove_var("GITHUB_RUN_ATTEMPT");
    std::env::remove_var("RUNNER_OS");
    expected.run_attempt = String::new();
    expected.runner_os = String::new();
    assert_eq!(ci(), Some(expected), "one that is unset is empty");
}

// ---- Other processes: this test binary run again as one that writes.

/// A process that writes `records` to `store` once `go` exists.
fn start_writer(scratch: &Path, name: &str, records: &[Record], store: &Path) -> Child {
    let this = std::env::current_exe().expect("this test binary");
    start_writer_as(Command::new(this), scratch, name, records, store)
}

/// [`start_writer`], for a `command` that runs this test binary some other way.
fn start_writer_as(
    mut command: Command,
    scratch: &Path,
    name: &str,
    records: &[Record],
    store: &Path,
) -> Child {
    let job = scratch.join(format!("{name}.json"));
    std::fs::write(&job, serde_json::to_vec(records).expect("records")).expect("a writable job");
    command
        .args([
            "--exact",
            "a_process_writes_the_records_it_is_handed",
            "--quiet",
        ])
        .env(JOB_ENV, job)
        .env(DIR_ENV, store)
        .stdout(std::process::Stdio::null())
        .spawn()
        .expect("a writer process")
}

fn let_go(scratch: &Path, writers: Vec<Child>) {
    std::fs::write(scratch.join("go"), "").expect("a writable signal");
    for mut writer in writers {
        assert!(writer.wait().expect("a finished writer").success());
    }
}

#[test]
fn a_process_writes_the_records_it_is_handed() {
    if let Some(job) = std::env::var_os(JOB_ENV).map(PathBuf::from) {
        let records = std::fs::read(&job).expect("the job");
        let records: Vec<Record> = serde_json::from_slice(&records).expect("the job's records");
        let go = job.with_file_name("go");
        while !go.exists() {
            std::thread::yield_now();
        }
        records.iter().for_each(record);
        return;
    }
    let store = scratch();
    let work = tempfile::tempdir().expect("a scratch directory");
    let given = sample(hours_ago(1));
    let writer = start_writer(
        work.path(),
        "one",
        std::slice::from_ref(&given),
        store.path(),
    );
    let_go(work.path(), vec![writer]);
    assert_eq!(read_all(store.path()), [given]);
}

#[test]
fn records_written_at_once_by_threads_and_processes_are_each_read_once_and_whole() {
    let store = scratch();
    let work = tempfile::tempdir().expect("a scratch directory");
    let at = hours_ago(1);
    let batch = |writer: &str| -> Vec<Record> {
        (0..150)
            .map(|n| Record {
                caller: format!("{writer}-{n}"),
                // Lines of every length, so an interleaved one could not pass for whole.
                operation: Some("o".repeat(n % 64)),
                ..sample(at)
            })
            .collect()
    };
    let writers: Vec<Child> = (0..4)
        .map(|n| {
            let name = format!("process-{n}");
            start_writer(work.path(), &name, &batch(&name), store.path())
        })
        .collect();
    std::thread::scope(|scope| {
        for n in 0..4 {
            let records = batch(&format!("thread-{n}"));
            scope.spawn(move || records.iter().for_each(record));
        }
        let_go(work.path(), writers);
    });

    assert_eq!(
        files_under(store.path()),
        [hour_file(store.path(), at, ".jsonl")]
    );
    let by_caller = |records: Vec<Record>| -> BTreeMap<String, Record> {
        records.into_iter().map(|r| (r.caller.clone(), r)).collect()
    };
    let read = read_all(store.path());
    assert_eq!(read.len(), 8 * 150);
    let given = (0..4)
        .flat_map(|n| {
            [
                batch(&format!("process-{n}")),
                batch(&format!("thread-{n}")),
            ]
        })
        .flatten()
        .collect();
    assert_eq!(by_caller(read), by_caller(given));
}

/// Replaces an hour's plain file with its compressed form, as compaction does.
fn compress(store: &Path, at: OffsetDateTime) -> Vec<u8> {
    let plain = hour_file(store, at, ".jsonl");
    let lines = std::fs::read(&plain).expect("the hour's records");
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&lines).expect("compressed lines");
    let bytes = encoder.finish().expect("a whole stream");
    std::fs::write(hour_file(store, at, ".jsonl.gz"), &bytes).expect("a writable store");
    std::fs::remove_file(plain).expect("a removable file");
    bytes
}

#[test]
fn a_range_over_plain_and_compressed_hours_is_read_exactly_once() {
    let store = scratch();
    let newest = hours_ago(1);
    // Two a hour over three hours, oldest first.
    let given: Vec<Record> = (0..3)
        .rev()
        .flat_map(|hour| {
            let start = newest.replace_minute(0).expect("the hour") - Duration::hours(hour);
            [10, 40].map(|minute| sample(millis(start + Duration::minutes(minute))))
        })
        .collect();
    given.iter().for_each(record);
    compress(store.path(), given[2].at);
    // Names the store does not own are not records.
    std::fs::write(store.path().join("records/notes.txt"), "not a day").expect("a stray file");

    assert_eq!(read_all(store.path()), given);
    // From inside the oldest hour to inside the newest: the start is in, the end is not.
    let range: Vec<Record> = read(store.path(), given[1].at, given[5].at)
        .collect::<Result<_, _>>()
        .expect("every line is a record");
    assert_eq!(range, given[1..5]);
    let inside = read(
        store.path(),
        given[2].at + Duration::minutes(1),
        given[3].at,
    );
    assert_eq!(inside.count(), 0);
    let backwards = read(store.path(), given[5].at, given[0].at);
    assert_eq!(backwards.count(), 0, "a range that ends before it starts");
    let nowhere = store.path().join("nowhere");
    assert_eq!(read_all(&nowhere), []);
}

#[test]
fn a_record_of_a_compacted_hour_lands_whole_in_a_late_file_of_its_own() {
    let store = scratch();
    let work = tempfile::tempdir().expect("a scratch directory");
    let at = hours_ago(50);
    let named = |caller: &str| Record {
        caller: caller.into(),
        ..sample(at)
    };
    let plain = hour_file(store.path(), at, ".jsonl");
    std::fs::create_dir_all(plain.parent().expect("the day")).expect("a writable store");
    let line = |record: &Record| serde_json::to_string(record).expect("a record") + "\n";
    std::fs::write(&plain, line(&named("early"))).expect("the hour's records");
    let compressed = compress(store.path(), at);
    std::fs::write(&plain, line(&named("leftover"))).expect("a leftover");
    let temporary = format!(".{}.late-1-2.tmp", day_and_hour(at).1);
    std::fs::write(plain.with_file_name(temporary), line(&named("unfinished")))
        .expect("an unfinished late file");

    let writers = ["late-a", "late-b"]
        .map(|name| start_writer(work.path(), name, &[named(name)], store.path()));
    let_go(work.path(), writers.into());

    let late: Vec<PathBuf> = files_under(store.path())
        .into_iter()
        .filter(|path| {
            let name = path
                .file_name()
                .expect("a name")
                .to_string_lossy()
                .into_owned();
            name.starts_with(&format!("{}.late-", day_and_hour(at).1)) && name.ends_with(".jsonl")
        })
        .collect();
    assert_eq!(late.len(), 2, "{late:?}");
    for path in &late {
        let text = std::fs::read_to_string(path).expect("a late file");
        assert!(text.ends_with('\n') && text.matches('\n').count() == 1);
    }
    assert_eq!(
        files_under(store.path()).len(),
        5,
        "and nothing else was left"
    );
    assert_eq!(
        std::fs::read(hour_file(store.path(), at, ".jsonl.gz")).expect("the compressed hour"),
        compressed
    );
    let read: Vec<Record> = read_all(store.path());
    assert_eq!(read[0], named("early"));
    let callers: BTreeSet<&str> = read[1..].iter().map(|r| &*r.caller).collect();
    assert_eq!(
        (read.len(), callers),
        (3, BTreeSet::from(["late-a", "late-b"]))
    );
}

#[test]
fn a_record_is_late_before_its_hour_may_be_compacted() {
    let store = scratch();
    // Its hour ended between 47 and 48 hours ago, when compaction may not have run yet but
    // may before an append lands.
    let given = sample(hours_ago(48));
    record(&given);
    let files = files_under(store.path());
    assert_eq!(files.len(), 1);
    let name = files[0].file_name().expect("a name").to_string_lossy();
    let hour = day_and_hour(given.at).1;
    assert!(name.starts_with(&format!("{hour}.late-")), "{name}");
    assert_eq!(read_all(store.path()), [given]);
}

#[test]
fn a_line_the_schema_would_refuse_is_not_read_as_a_record() {
    let store = scratch();
    let given = sample(hours_ago(1));
    record(&given);
    let file = hour_file(store.path(), given.at, ".jsonl");
    let line: Value = serde_json::from_str(&only_line(store.path())).expect("JSON");
    let schema: Value =
        serde_json::from_str(&std::fs::read_to_string(SCHEMA_PATH).expect("the schema"))
            .expect("the schema is JSON");
    let schema = jsonschema::validator_for(&schema).expect("a valid schema");
    schema.validate(&line).expect("the line as written is one");

    let objects = ["", "/cost", "/credential", "/rate_limit", "/ci"];
    let mut refused = Vec::new();
    for at in objects {
        let keys = line
            .pointer(at)
            .and_then(Value::as_object)
            .expect("an object");
        for key in keys.keys() {
            let mut without = line.clone();
            let object = without.pointer_mut(at).and_then(Value::as_object_mut);
            object.expect("an object").remove(key);
            refused.push((format!("{at}/{key} missing"), without));
        }
        let mut with = line.clone();
        with.pointer_mut(at).expect("an object")["extra"] = Value::Null;
        refused.push((format!("{at}/extra added"), with));
    }
    for (key, value) in [
        ("/credential/fingerprint", "ABCDEF01"),
        ("/machine", &*"m".repeat(65)),
        ("/outcome", "lost"),
    ] {
        let mut changed = line.clone();
        *changed.pointer_mut(key).expect("a key") = value.into();
        refused.push((format!("{key} = {value}"), changed));
    }
    let labelled = |key: &str, value: &str| {
        let mut changed = line.clone();
        changed["labels"][key] = value.into();
        changed
    };
    let longest = labelled(&"k".repeat(64), &"é".repeat(256));
    schema.validate(&longest).expect("the longest label is one");
    for (key, value) in [
        ("Upper", "x"),
        ("", "x"),
        (&*"k".repeat(65), "x"),
        ("a", &*"é".repeat(257)),
    ] {
        refused.push((format!("label {key} = {value}"), labelled(key, value)));
    }
    for (what, value) in &refused {
        assert!(!schema.is_valid(value), "the schema admits {what}");
    }
    // Within the characters a schema can count and over the bytes the bound does.
    let mut bytes = line.clone();
    bytes["machine"] = "é".repeat(33).into();
    refused.push(("/machine over in bytes".into(), bytes));

    for (what, value) in refused {
        std::fs::write(&file, format!("{value}\n")).expect("a writable store");
        let answers: Vec<_> = read(store.path(), given.at, given.at + Duration::HOUR).collect();
        assert!(
            matches!(&answers[..], [Err(Error::Malformed { line: 1, .. })]),
            "{what}: {answers:?}"
        );
    }
    std::fs::write(&file, format!("{longest}\n")).expect("a writable store");
    assert_eq!(read_all(store.path())[0].labels.len(), 1);
}

#[test]
fn what_is_not_a_record_is_an_error_in_its_place_and_the_rest_is_read() {
    let store = scratch();
    let given = sample(hours_ago(2));
    record(&given);
    let file = hour_file(store.path(), given.at, ".jsonl");
    let whole = std::fs::read_to_string(&file).expect("the hour");
    let newer = whole.replace("\"schema_version\":1", "\"schema_version\":2,\"new\":[]");
    let long = "x".repeat(20_000);
    std::fs::write(&file, format!("{whole}{{\"torn\n{newer}{long}\n{whole}")).expect("a store");
    let next = sample(given.at + Duration::hours(1));
    let broken = hour_file(store.path(), next.at, ".jsonl.gz");
    std::fs::create_dir_all(broken.parent().expect("the day")).expect("a writable store");
    std::fs::write(&broken, "not gzip").expect("a writable store");
    let after = sample(given.at + Duration::hours(2));
    record(&after);

    let range = (given.at - Duration::hours(1), given.at + Duration::hours(3));
    let answers: Vec<_> = read(store.path(), range.0, range.1).collect();

    let said: Vec<String> = answers
        .iter()
        .map(|answer| match answer {
            Ok(record) if *record == given => "record".to_owned(),
            Ok(record) => {
                assert_eq!(*record, after);
                "the next hour's record".to_owned()
            }
            Err(error) => error.to_string(),
        })
        .collect();
    assert_eq!(said.len(), 7, "{said:#?}");
    assert_eq!((&*said[0], &*said[4]), ("record", "record"));
    for (line, reason) in [
        (2, "EOF"),
        (3, "schema_version is 2"),
        (4, "longer than 4096"),
    ] {
        let at = format!("{}:{line} is not a usage record: ", file.display());
        assert!(said[line - 1].starts_with(&at), "{}", said[line - 1]);
        assert!(said[line - 1].contains(reason), "{}", said[line - 1]);
    }
    assert!(
        said[5].starts_with(&format!("cannot read {}", broken.display())),
        "{}",
        said[5]
    );
    assert_eq!(said[6], "the next hour's record");
    assert!(matches!(&answers[5], Err(error @ Error::Io { .. })
        if std::error::Error::source(error).is_some()));
    assert!(matches!(&answers[1], Err(error @ Error::Malformed { .. })
        if std::error::Error::source(error).is_none()));

    // A day, and a whole store, that is not a directory.
    let stray = tempfile::tempdir().expect("a scratch store");
    std::fs::write(stray.path().join("records"), "").expect("a stray file");
    let whole_store: Vec<_> = read(stray.path(), range.0, range.1).collect();
    assert!(
        matches!(&whole_store[..], [Err(Error::Io { .. })]),
        "{whole_store:?}"
    );
    std::fs::remove_file(stray.path().join("records")).expect("a removable file");
    let day = stray.path().join("records").join(day_and_hour(given.at).0);
    std::fs::create_dir(stray.path().join("records")).expect("a records directory");
    std::fs::write(&day, "").expect("a stray file");
    let tomorrow = sample(given.at + Duration::DAY);
    std::env::set_var(DIR_ENV, stray.path());
    record(&tomorrow);
    let both_days: Vec<_> = read(stray.path(), given.at, given.at + Duration::days(2)).collect();
    assert!(
        matches!(&both_days[..], [Err(Error::Io { .. }), Ok(record)] if *record == tomorrow),
        "{both_days:?}"
    );
}

/// A link to itself, which is there and which nobody, root included, can open.
#[cfg(unix)]
#[test]
fn an_hour_that_cannot_be_opened_is_an_error_and_the_next_hour_is_read() {
    let store = scratch();
    let at = hours_ago(2);
    let next = sample(at + Duration::HOUR);
    record(&next);
    let shut = hour_file(store.path(), at, ".jsonl");
    std::fs::create_dir_all(shut.parent().expect("the day")).expect("a writable store");
    std::os::unix::fs::symlink(&shut, &shut).expect("a link");

    let answers: Vec<_> = read(store.path(), at, at + Duration::hours(2)).collect();

    assert!(
        matches!(&answers[..], [Err(Error::Io { path, .. }), Ok(record)]
            if *path == shut && *record == next),
        "{answers:?}"
    );
}

/// What is listed and then gone when it is opened, as compaction deleting a day leaves it:
/// a link to nothing.
#[cfg(unix)]
#[test]
fn a_day_or_late_file_gone_since_it_was_listed_holds_nothing() {
    let store = scratch();
    let given = sample(hours_ago(1));
    record(&given);
    let gone = store.path().join("gone");
    let late = hour_file(store.path(), given.at, ".late-1-2.jsonl");
    let day = day_and_hour(given.at - Duration::DAY).0;
    for link in [late, store.path().join("records").join(day)] {
        std::os::unix::fs::symlink(&gone, link).expect("a link");
    }
    assert_eq!(read_all(store.path()), [given]);
}

/// Linux alone: Apple's filesystems refuse such a name, and Windows has no bytes to give.
#[cfg(target_os = "linux")]
#[test]
fn a_name_that_is_not_text_is_no_day_and_no_late_file() {
    use std::os::unix::ffi::OsStrExt;

    let store = scratch();
    let given = sample(hours_ago(1));
    record(&given);
    let file = hour_file(store.path(), given.at, ".jsonl");
    let day = file.parent().expect("the day");
    let mut late = format!("{}.late-", day_and_hour(given.at).1).into_bytes();
    late.extend(b"\xff.jsonl");
    for name in [
        store
            .path()
            .join("records")
            .join(std::ffi::OsStr::from_bytes(b"\xff")),
        day.join(std::ffi::OsStr::from_bytes(&late)),
    ] {
        std::fs::write(name, "not a record\n").expect("a stray file");
    }
    assert_eq!(read_all(store.path()), [given]);
}

#[test]
fn a_compressed_hour_is_read_across_its_members_and_up_to_where_it_is_cut_short() {
    let store = scratch();
    let given = sample(hours_ago(1));
    let second = Record {
        caller: "second".into(),
        ..given.clone()
    };
    let members = [&given, &second].map(|given| {
        record(given);
        compress(store.path(), given.at)
    });
    let file = hour_file(store.path(), given.at, ".jsonl.gz");
    let both = members.concat();
    std::fs::write(&file, &both).expect("a writable store");
    assert_eq!(read_all(store.path()), [given.clone(), second.clone()]);

    // The last member's trailer, so every line is whole and the stream is not.
    std::fs::write(&file, &both[..both.len() - 8]).expect("a writable store");
    let answers: Vec<_> = read(store.path(), given.at, given.at + Duration::HOUR).collect();
    assert!(
        matches!(&answers[..], [Ok(first), Ok(last), Err(Error::Io { path, .. })]
            if *first == given && *last == second && *path == file),
        "{answers:?}"
    );
}

#[test]
fn a_line_is_read_at_the_limit_and_refused_one_byte_over_it() {
    let store = scratch();
    let given = sample(hours_ago(1));
    record(&given);
    let file = hour_file(store.path(), given.at, ".jsonl");
    let line = only_line(store.path());
    let line = line.trim_end();
    // Space after a JSON value is part of the line and not of the value.
    let padded = |length: usize| format!("{line:<width$}\n", width = length - 1);

    std::fs::write(&file, padded(MAX_LINE)).expect("a writable store");
    assert_eq!(read_all(store.path()), std::slice::from_ref(&given));
    std::fs::write(&file, padded(MAX_LINE + 1)).expect("a writable store");
    let answers: Vec<_> = read(store.path(), given.at, given.at + Duration::HOUR).collect();
    assert!(
        matches!(&answers[..], [Err(Error::Malformed { line: 1, .. })]),
        "{answers:?}"
    );
}

#[test]
fn a_time_is_read_in_any_offset_and_refused_where_it_is_not_one() {
    let store = scratch();
    let given = sample(datetime!(2026-01-02 03:04:05.120 UTC));
    record(&given);
    let file = files_under(store.path()).remove(0);
    let line = only_line(store.path());
    let dated = |at: &str| {
        let line = line.replace("2026-01-02T03:04:05.120Z", at);
        std::fs::write(&file, line).expect("a writable store");
    };
    dated("2026-01-02T05:34:05.120+02:30");
    assert_eq!(read_all(store.path()), std::slice::from_ref(&given));
    dated("yesterday");
    let answers: Vec<_> = read(store.path(), given.at, given.at + Duration::HOUR).collect();
    assert!(
        matches!(&answers[..], [Err(Error::Malformed { line: 1, .. })]),
        "{answers:?}"
    );
}

#[test]
fn a_last_line_without_its_newline_is_read_where_whole_and_an_error_where_torn() {
    let store = scratch();
    let given = sample(hours_ago(1));
    record(&given);
    let file = hour_file(store.path(), given.at, ".jsonl");
    let first = only_line(store.path());
    let last = Record {
        caller: "last".into(),
        ..given.clone()
    };
    let unended = serde_json::to_string(&last).expect("a record");

    std::fs::write(&file, format!("{first}{unended}")).expect("a writable store");
    assert_eq!(read_all(store.path()), [given.clone(), last]);

    let torn = &unended[..unended.len() / 2];
    std::fs::write(&file, format!("{first}{torn}")).expect("a writable store");
    let answers: Vec<_> = read(store.path(), given.at, given.at + Duration::HOUR).collect();
    assert!(
        matches!(&answers[..], [Ok(record), Err(Error::Malformed { line: 2, .. })]
            if *record == given),
        "{answers:?}"
    );
}

#[test]
fn nothing_is_written_when_disabled_or_where_the_store_cannot_be() {
    let store = scratch();
    std::env::set_var(DISABLE_ENV, "1");
    record(&sample(hours_ago(1)));
    record(&sample(hours_ago(50)));
    assert_eq!(files_under(store.path()), Vec::<PathBuf>::new());

    std::env::set_var(DISABLE_ENV, "0");
    let file = store.path().join("a-file");
    std::fs::write(&file, "untouched").expect("a writable directory");
    std::env::set_var(DIR_ENV, &file);
    record(&sample(hours_ago(1)));
    record(&sample(hours_ago(50)));
    assert_eq!(files_under(store.path()), std::slice::from_ref(&file));
    assert_eq!(
        std::fs::read_to_string(&file).expect("the file"),
        "untouched"
    );

    std::env::set_var(DIR_ENV, store.path());
    record(&sample(datetime!(9999-12-31 23:00 -5)));
    assert_eq!(files_under(store.path()), [file], "a time with no UTC form");
    record(&sample(hours_ago(1)));
    assert_eq!(read_all(store.path()).len(), 1, "any other value records");
}

/// One record of a recent hour and one of an hour whose records go into late files.
#[cfg(unix)]
fn recent_and_late() -> [Record; 2] {
    [1, 50].map(|hours| named("before", &sample(hours_ago(hours))))
}

#[cfg(unix)]
fn named(caller: &str, given: &Record) -> Record {
    Record {
        caller: caller.into(),
        ..given.clone()
    }
}

#[cfg(unix)]
fn callers(store: &Path) -> Vec<String> {
    read_all(store).into_iter().map(|r| r.caller).collect()
}

#[cfg(unix)]
#[test]
fn a_record_whose_file_cannot_be_opened_is_lost_alone() {
    use std::os::unix::fs::PermissionsExt;

    let store = scratch();
    for given in recent_and_late() {
        std::env::set_var(DIR_ENV, store.path().join(given.at.hour().to_string()));
        let root = root().expect("the root");
        record(&given);
        let file = files_under(&root).remove(0);
        let day = file.parent().expect("the day");
        let allow = |file_mode, day_mode| {
            for (path, mode) in [(&*file, file_mode), (day, day_mode)] {
                let permissions = std::fs::Permissions::from_mode(mode);
                std::fs::set_permissions(path, permissions).expect("permissions");
            }
        };

        allow(0o400, 0o500);
        record(&named("refused", &given));
        allow(0o600, 0o700);
        assert_eq!(callers(&root), ["before"]);
        assert_eq!(files_under(&root), std::slice::from_ref(&file));

        record(&named("after", &given));
        let kept: BTreeSet<String> = callers(&root).into_iter().collect();
        assert_eq!(kept, BTreeSet::from(["before".into(), "after".into()]));
    }
}

/// This test binary run where no file grows past `blocks`, which are 512 bytes or 1,024 by
/// the shell. The signal that limit raises is ignored, so a write answers instead: what it
/// wrote where that is some of its bytes, an error where it is none.
#[cfg(unix)]
fn limited(blocks: u8) -> Command {
    let mut limited = Command::new("sh");
    limited
        .args(["-c", "trap '' XFSZ; ulimit -f \"$0\"; exec \"$@\""])
        .arg(blocks.to_string())
        .arg(std::env::current_exe().expect("this test binary"))
        // An instrumented run would leave a cut-off profile that fails the merge.
        .env("LLVM_PROFILE_FILE", "/dev/null");
    limited
}

#[cfg(unix)]
#[test]
fn a_record_only_partly_written_is_never_finished_and_costs_the_line_it_is_on() {
    let store = scratch();
    let work = tempfile::tempdir().expect("a scratch directory");
    let [recent, late] = recent_and_late();
    record(&recent);
    record(&late);
    let hour = hour_file(store.path(), recent.at, ".jsonl");
    let before = std::fs::read(&hour).expect("the hour");
    let whole = files_under(store.path());

    // Two blocks: the line already there fits in the smaller, and the next one, longer
    // than the larger, is cut inside.
    assert!(before.len() < 1024, "{} bytes", before.len());
    let torn = [&recent, &late].map(|given| named("torn", given));
    let labels = many_labels(8, 250);
    let mut command = limited(2);
    command.env(
        LABELS_ENV,
        serde_json::to_string(&labels).expect("a JSON object"),
    );
    let writer = start_writer_as(command, work.path(), "limited", &torn, store.path());
    let_go(work.path(), vec![writer]);

    let cut = std::fs::read(&hour).expect("the hour");
    let part = cut.strip_prefix(&*before).expect("what was there stays");
    assert!(
        part.starts_with(b"{") && !part.contains(&b'\n'),
        "some of the line and not its end: {} bytes",
        part.len()
    );
    let left: Vec<PathBuf> = files_under(store.path())
        .into_iter()
        .filter(|file| !whole.contains(file))
        .collect();
    assert!(
        matches!(&left[..], [file] if file.extension().is_some_and(|e| e == "tmp")
            && file.metadata().is_ok_and(|file| file.len() > 0)),
        "the late record's unfinished file: {left:?}"
    );

    // The next append runs on from the cut, and the one after it has a line of its own.
    record(&named("next", &recent));
    record(&named("after", &recent));
    record(&named("after", &late));
    let appended = std::fs::read(&hour).expect("the hour");
    assert!(appended.starts_with(&cut), "nothing written is rewritten");
    let answers: Vec<_> = read(store.path(), recent.at, recent.at + Duration::HOUR).collect();
    assert!(
        matches!(&answers[..], [Ok(first), Err(Error::Malformed { line: 2, .. }), Ok(last)]
            if first.caller == "before" && last.caller == "after"),
        "{answers:?}"
    );
    let late: Vec<_> = read(store.path(), late.at, late.at + Duration::HOUR)
        .map(|answer| answer.expect("a late record").caller)
        .collect();
    assert_eq!(
        late.iter().map(|c| &**c).collect::<BTreeSet<_>>(),
        BTreeSet::from(["before", "after"])
    );
    assert_eq!(late.len(), 2);
}

#[cfg(unix)]
#[test]
fn a_record_whose_bytes_cannot_be_written_is_lost_alone() {
    let store = scratch();
    let work = tempfile::tempdir().expect("a scratch directory");
    let given = recent_and_late();
    given.iter().for_each(record);
    let before = files_under(store.path());
    let bytes = |files: &[PathBuf]| -> Vec<Vec<u8>> {
        let read = |file| std::fs::read(file).expect("a readable store");
        files.iter().map(read).collect()
    };
    let held = bytes(&before);

    // Files open and no byte goes into one, as on a full disk.
    let lost = given.each_ref().map(|given| named("lost", given));
    let writer = start_writer_as(limited(0), work.path(), "limited", &lost, store.path());
    let_go(work.path(), vec![writer]);

    assert_eq!(bytes(&before), held);
    let left: Vec<PathBuf> = files_under(store.path())
        .into_iter()
        .filter(|file| !before.contains(file))
        .collect();
    assert!(
        matches!(&left[..], [file] if file.extension().is_some_and(|e| e == "tmp")),
        "only the late record's unfinished file: {left:?}"
    );
    assert_eq!(callers(store.path()), ["before", "before"]);

    given.iter().for_each(record);
    assert_eq!(read_all(store.path()).len(), 4);
}

fn map(labels: &[(&str, &str)]) -> BTreeMap<String, String> {
    labels
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn scoped_labels_overlay_the_processs_which_overlay_the_inherited() {
    let store = scratch();
    let at = hours_ago(1);
    std::env::set_var(
        LABELS_ENV,
        r#"{"a":"inherited","b":"inherited","c":"inherited"}"#,
    );
    set_process_labels(&[("b", "replaced"), ("gone", "x")]);
    set_process_labels(&[("b", "process"), ("c", "process")]);
    let outside = map(&[("a", "inherited"), ("b", "process"), ("c", "process")]);
    assert_eq!(labels(), outside);

    let answer = with_labels(&[("c", "scoped"), ("d", "scoped")], || {
        record(&sample(at));
        with_labels(&[("d", "inner")], || assert_eq!(labels()["d"], "inner"));
        assert_eq!(labels()["d"], "scoped");
        std::thread::scope(|scope| {
            let elsewhere = scope.spawn(labels).join().expect("a finished thread");
            assert_eq!(elsewhere, outside, "a scope is its own thread's");
        });
        7
    });
    assert_eq!(answer, 7);
    record(&sample(at));
    let unwound =
        std::panic::catch_unwind(|| with_labels(&[("d", "lost")], || panic!("on purpose")));
    assert!(unwound.is_err());
    assert_eq!(labels(), outside, "a scope ends however its closure does");

    let written: Vec<_> = read_all(store.path())
        .into_iter()
        .map(|r| r.labels)
        .collect();
    let inside = map(&[
        ("a", "inherited"),
        ("b", "process"),
        ("c", "scoped"),
        ("d", "scoped"),
    ]);
    assert_eq!(written, [inside, outside]);
}

/// Records under its name as its thread is torn down.
struct RecordsWhenDropped(&'static str);

impl Drop for RecordsWhenDropped {
    fn drop(&mut self) {
        record(&Record {
            caller: self.0.into(),
            ..sample(hours_ago(1))
        });
    }
}

thread_local! {
    static FIRST: RecordsWhenDropped = const { RecordsWhenDropped("first") };
    static LAST: RecordsWhenDropped = const { RecordsWhenDropped("last") };
}

#[test]
fn a_thread_being_torn_down_still_records_under_the_processs_labels() {
    let store = scratch();
    set_process_labels(&[("a", "process")]);
    std::thread::spawn(|| {
        // One on each side of the crate's own thread-local, so that whichever order the
        // platform drops them in, one of them records once that is gone.
        FIRST.with(|_| ());
        with_labels(&[("a", "scoped")], || ());
        LAST.with(|_| ());
    })
    .join()
    .expect("a finished thread");

    let written: BTreeMap<String, _> = read_all(store.path())
        .into_iter()
        .map(|r| (r.caller, r.labels))
        .collect();
    let process = map(&[("a", "process")]);
    let expected = ["first", "last"].map(|name| (name.to_owned(), process.clone()));
    assert_eq!(written, BTreeMap::from(expected));
}

#[test]
fn a_label_of_another_shape_is_passed_over_wherever_it_was_set() {
    let _store = scratch();
    let (long_key, long_value) = ("k".repeat(65), "é".repeat(257));
    let (full_key, full_value) = ("k".repeat(64), "é".repeat(256));
    let pairs = [
        ("", "v"),
        (".dot-first", "v"),
        ("Upper", "v"),
        ("sp ace", "v"),
        (&*long_key, "v"),
        ("too-long", &*long_value),
        (&*full_key, &*full_value),
        ("0.a_b-c", ""),
    ];
    let kept = map(&[(&full_key, &full_value), ("0.a_b-c", "")]);
    with_labels(&pairs, || assert_eq!(labels(), kept));
    set_process_labels(&pairs);
    assert_eq!(labels(), kept);
    set_process_labels(&[]);
    let mut inherited = serde_json::to_value(map(&pairs)).expect("a JSON object");
    inherited["number"] = 7.into();
    std::env::set_var(LABELS_ENV, inherited.to_string());
    assert_eq!(labels(), kept);
    for not_an_object in ["", "[]", "{"] {
        std::env::set_var(LABELS_ENV, not_an_object);
        assert_eq!(labels(), BTreeMap::new());
    }
}

#[test]
fn a_child_given_child_env_records_under_its_parents_labels_and_session() {
    let store = scratch();
    let work = tempfile::tempdir().expect("a scratch directory");
    let given = sample(hours_ago(1));
    assert_eq!(child_env(), [(LABELS_ENV, "{}".to_owned())]);
    set_process_labels(&[("onevcs.command", "publish")]);

    for (n, inherited) in ["CLAUDE_SESSION_ID", "CODEX_SESSION_ID"]
        .into_iter()
        .enumerate()
    {
        let session = format!("parent-{n}");
        std::env::set_var(inherited, &session);
        let env = with_labels(&[("onevcs.step", "push \"quoted\"")], child_env);
        std::env::remove_var(inherited);

        let job = work.path().join(format!("{n}.json"));
        std::fs::write(&job, serde_json::to_vec(&[&given]).expect("a record")).expect("a job");
        std::fs::write(work.path().join("go"), "").expect("a writable signal");
        let status = Command::new(std::env::current_exe().expect("this test binary"))
            .args([
                "--exact",
                "a_process_writes_the_records_it_is_handed",
                "--quiet",
            ])
            .env(JOB_ENV, job)
            .env("CLAUDE_CODE_SESSION_ID", "the-childs-own")
            .envs(env)
            .stdout(std::process::Stdio::null())
            .status()
            .expect("a child process");
        assert!(status.success());

        let record = read_all(store.path()).pop().expect("the child's record");
        assert_eq!(record.manager_session, Some(session));
        assert_eq!(
            record.labels,
            map(&[
                ("onevcs.command", "publish"),
                ("onevcs.step", "push \"quoted\"")
            ])
        );
    }
    assert_eq!(read_all(store.path()).len(), 2);
}

#[test]
fn the_manager_session_is_the_first_that_holds_a_session_id() {
    let store = scratch();
    let mut given = sample(hours_ago(1));
    given.manager_session = Some("the-records-own".into());
    let mut recorded = 0;
    let mut answers = |expected: Option<&str>| {
        assert_eq!(manager_session().as_deref(), expected);
        record(&given);
        recorded += 1;
        let records = read_all(store.path());
        assert_eq!(records.len(), recorded);
        assert_eq!(records[recorded - 1].manager_session.as_deref(), expected);
    };
    answers(None);

    let too_long = "i".repeat(201);
    let not_ids = [
        "",
        "-first",
        "with space",
        "line\nbreak",
        "é",
        "a/b",
        &too_long,
    ];
    // Lowest first, so each is asked alone and then beneath the one above it.
    for (position, name) in SESSION_ENVS.into_iter().enumerate().rev() {
        for lower in &SESSION_ENVS[position + 1..] {
            std::env::remove_var(lower);
        }
        let id = format!("id-{position}");
        std::env::set_var(name, &id);
        answers(Some(&id));
        if let Some(above) = position.checked_sub(1).map(|above| SESSION_ENVS[above]) {
            for not_an_id in not_ids {
                std::env::set_var(above, not_an_id);
                answers(Some(&id));
            }
            std::env::set_var(above, "above");
            answers(Some("above"));
            std::env::remove_var(above);
        }
    }
    for not_an_id in not_ids {
        set_process_manager_session(not_an_id);
        answers(Some("id-0"));
    }
    let process = "P".repeat(60);
    set_process_manager_session(&process);
    answers(Some(&process));
    std::env::remove_var(MANAGER_SESSION_ENV);
    answers(Some(&process));

    let longest = "L".repeat(200);
    set_process_manager_session(&longest);
    assert_eq!(manager_session(), Some(longest), "the longest id is one");
}

#[test]
fn only_the_rate_limit_endpoint_reads_its_own_counter() {
    for route in ["/rate_limit", "/rate_limit?page"] {
        let source = rate_limit_source(route);
        assert_eq!(source, RateLimitSource::RateLimitEndpoint, "{route}");
    }
    for route in [
        "/graphql",
        "/user",
        "/repos/{owner}/{repo}",
        "/rate_limits",
        "/x/rate_limit",
        "",
    ] {
        assert_eq!(
            rate_limit_source(route),
            RateLimitSource::Charged,
            "{route}"
        );
    }
}
