//! Reading a report back: its JSON by owner, and its text held to that JSON.

use std::collections::BTreeSet;

use serde_json::Value;

use super::host::{Token, MACHINE};

/// Every key path in `value`, a list's entries read as one. An owner and a split of calls
/// are each one shape wherever they stand, as the contract says, so each is read under its
/// own name; and what a group's `by` is keyed by is the question's, not the shape's.
pub fn shape(value: &Value) -> BTreeSet<String> {
    let mut paths = BTreeSet::new();
    gather(value, "", &mut paths);
    paths
}

fn gather(value: &Value, under: &str, paths: &mut BTreeSet<String>) {
    match value {
        Value::Object(fields) => {
            let under = match fields.get("kind").and_then(Value::as_str) {
                Some(kind) => format!("<{kind} owner>"),
                None => under.to_owned(),
            };
            for (key, field) in fields {
                let path = format!("{under}.{key}");
                match key.as_str() {
                    "by" => {}
                    "answered" | "primary" | "secondary" | "unspecified" => {
                        gather(field, "<split>", paths);
                    }
                    _ => gather(field, &path, paths),
                }
                paths.insert(path);
            }
        }
        Value::Array(entries) => {
            for entry in entries {
                gather(entry, under, paths);
            }
        }
        _ => {}
    }
}

pub fn strings(list: &Value) -> Vec<String> {
    list.as_array()
        .expect("a list")
        .iter()
        .map(|entry| entry.as_str().expect("text").to_owned())
        .collect()
}

pub fn list(value: &Value) -> &[Value] {
    value.as_array().expect("a list")
}

/// The one window a report answered.
pub fn window(report: &Value) -> &Value {
    let windows = list(&report["windows"]);
    assert_eq!(windows.len(), 1, "one window: {windows:#?}");
    &windows[0]
}

fn only<'v>(found: Vec<&'v Value>, of: &str) -> &'v Value {
    assert_eq!(found.len(), 1, "one {of}: {found:#?}");
    found[0]
}

fn sections<'v>(window: &'v Value, resource: &str) -> impl Iterator<Item = &'v Value> {
    let resource = resource.to_owned();
    list(&window["sections"])
        .iter()
        .filter(move |section| section["resource"] == *resource)
}

pub fn account<'v>(window: &'v Value, login: &str) -> &'v Value {
    account_of(window, login, "core")
}

pub fn account_of<'v>(window: &'v Value, login: &str, resource: &str) -> &'v Value {
    let found = sections(window, resource)
        .filter(|section| section["owner"]["login"] == login)
        .collect();
    only(found, login)
}

/// The section of a token nothing joins to another, named by fingerprint and type.
pub fn credential(window: &Value, token: Token) -> &Value {
    let found = sections(window, "core")
        .filter(|section| is_credential(&section["owner"], token))
        .collect();
    only(found, "credential")
}

pub fn is_credential(owner: &Value, token: Token) -> bool {
    owner["kind"] == "credential"
        && owner["fingerprint"] == token.fingerprint()
        && owner["type"] == token.kind
}

/// The fingerprints a section lists.
pub fn fingerprints(section: &Value) -> Vec<String> {
    list(&section["tokens"])
        .iter()
        .map(|token| token["fingerprint"].as_str().expect("one").to_owned())
        .collect()
}

pub fn sorted(tokens: &[Token]) -> Vec<String> {
    let mut named: Vec<String> = tokens.iter().map(|token| token.fingerprint()).collect();
    named.sort();
    named
}

/// `(total, spend, lowest remainder, highest)`.
pub fn figures(section: &Value) -> (u64, u64, u64, u64) {
    let number = |value: &Value| value.as_u64().unwrap_or_else(|| panic!("{section:#}"));
    (
        number(&section["total"]["used"]),
        number(&section["recorded_spend"]["amount"]),
        number(&section["remainder"]["low"]),
        number(&section["remainder"]["high"]),
    )
}

/// The rows of `split`'s table for one dimension, as `(value, calls)`.
pub fn rows(split: &Value, dimension: &str) -> Vec<(Value, u64)> {
    let found = list(&split["tables"])
        .iter()
        .filter(|table| table["dimension"] == dimension)
        .collect();
    list(&only(found, dimension)["rows"])
        .iter()
        .map(|row| (row["value"].clone(), row["calls"].as_u64().expect("calls")))
        .collect()
}

/// `split`'s groups over every dimension asked for: each one's values, calls and spend.
pub fn groups(split: &Value, by: &[&str]) -> Vec<(Vec<String>, u64, u64)> {
    list(&split["groups"])
        .iter()
        .map(|group| {
            let keys = group["by"].as_object().expect("the group's dimensions");
            assert_eq!(keys.len(), by.len(), "exactly what was asked: {group}");
            (
                by.iter()
                    .map(|key| keys[*key].as_str().unwrap_or("").to_owned())
                    .collect(),
                group["calls"].as_u64().expect("calls"),
                group["spend"].as_u64().expect("spend"),
            )
        })
        .collect()
}

pub fn row(value: &str, calls: u64) -> (Value, u64) {
    (value.into(), calls)
}

fn thousands(value: &Value) -> String {
    let digits = value.as_u64().expect("a figure").to_string();
    let mut grouped = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

fn named(owner: &Value) -> String {
    let word = |key: &str| owner[key].as_str().expect("text").to_owned();
    match owner["kind"].as_str() {
        Some("account") => format!("account {}", word("login")),
        Some("credential") => format!("token {} ({})", word("fingerprint"), word("type")),
        _ => "unidentified".to_owned(),
    }
}

/// How a table names a row: the words its line has to carry.
fn row_name(dimension: &str, value: &Value) -> Vec<String> {
    match value {
        Value::String(text) if dimension == "machine" && text == MACHINE => {
            vec![format!("{MACHINE} (this machine)")]
        }
        Value::String(text) => vec![text.clone()],
        Value::Null => vec![match dimension {
            "manager-session" => "no manager session",
            "ci" => "(not in a CI job)",
            label if label.starts_with("label:") => "(no label)",
            _ => "(none named)",
        }
        .to_owned()],
        job => ["repository", "job", "run_id", "instance"]
            .iter()
            .map(|key| job[*key].as_str().expect("text").to_owned())
            .collect(),
    }
}

/// Text with every run of spaces made one, so a figure is looked for and not a column.
struct Text(Vec<String>);

impl Text {
    fn has(&self, words: &[String]) {
        let found = self
            .0
            .iter()
            .any(|line| words.iter().all(|word| line.contains(word.as_str())));
        assert!(found, "a line holding {words:?} in:\n{}", self.0.join("\n"));
    }
}

fn split_shown(text: &Text, split: &Value) {
    let shares = |calls: &Value| {
        let of = split["calls"].as_f64().expect("calls").max(1.0);
        format!(
            "{} {:.1}%",
            thousands(calls),
            calls.as_f64().expect("calls") * 100.0 / of
        )
    };
    for table in list(&split["tables"]) {
        let dimension = table["dimension"].as_str().expect("a dimension");
        for row in list(&table["rows"]) {
            let mut words = row_name(dimension, &row["value"]);
            let share = row["share"].as_f64().expect("a share") * 100.0;
            words.push(format!("{} {share:.1}%", thousands(&row["calls"])));
            text.has(&words);
            if row["own"].is_object() {
                text.has(&["its own calls".to_owned(), shares(&row["own"]["calls"])]);
            }
            for run in row["runs"].as_array().into_iter().flatten() {
                let id = run["run_id"].as_str().expect("a run");
                text.has(&[format!("run {id} "), shares(&run["calls"])]);
            }
        }
    }
}

/// Holds the human rendering to every figure of the JSON one.
pub fn agree(report: &Value, human: &str) {
    let lines: Vec<String> = human
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    let whole = Text(lines.clone());
    for statement in strings(&report["statements"]) {
        whole.has(&[statement.split_whitespace().collect::<Vec<_>>().join(" ")]);
    }
    whole.has(&[format!(
        "this machine: {}",
        report["sources"]["machine"].as_str().expect("a machine")
    )]);
    whole.has(&["GitHub requests this report sent: ".to_owned()]);

    let mut shown = lines
        .split(|line| line.starts_with("owner "))
        .zip(
            std::iter::once(None).chain(
                lines
                    .iter()
                    .filter(|line| line.starts_with("owner "))
                    .map(Some),
            ),
        )
        .skip(1);
    for window in list(&report["windows"]) {
        if let Some(because) = window["nothing_recorded"]["because"].as_str() {
            whole.has(&[because.to_owned()]);
        }
        for other in list(&window["other_windows"]) {
            whole.has(&[
                named(&other["owner"]),
                if other["highest_used"].is_null() {
                    "no reading of its own".to_owned()
                } else {
                    format!("highest reading {}", thousands(&other["highest_used"]))
                },
                format!("--window {}", other["reset"]),
            ]);
        }
        for section in list(&window["sections"]) {
            let (body, owner) = shown.next().expect("a section for each owner");
            let owner = owner.expect("the owner's line");
            assert!(owner.contains(&named(&section["owner"])), "{owner}");
            section_shown(&Text(body.to_vec()), section);
        }
    }
    assert!(shown.next().is_none(), "no section the JSON does not hold");
}

fn section_shown(text: &Text, section: &Value) {
    let total = &section["total"];
    if total.is_null() {
        let because = section["total_unknown_because"].as_str().expect("why");
        text.has(&[format!("total unknown: {because}")]);
        text.has(&["remainder unknown".to_owned()]);
    } else {
        text.has(&[format!(
            "total {} of {} used, read {}",
            thousands(&total["used"]),
            thousands(&total["limit"]),
            total["read_at"].as_str().expect("a time")
        )]);
        let says_uncertain = text.0.iter().any(|line| line.ends_with(", uncertain"));
        assert_eq!(total["uncertain"], says_uncertain);
        if says_uncertain {
            for sequence in list(&total["sequences"]) {
                let mut words = strings(&sequence["fingerprints"]);
                words.push(format!("{} used", thousands(&sequence["highest_used"])));
                text.has(&words);
            }
        }
        let remainder = &section["remainder"];
        let (low, high) = (thousands(&remainder["low"]), thousands(&remainder["high"]));
        let bound = if remainder["at_most"] == true {
            "at most "
        } else {
            ""
        };
        let figure = if low == high {
            high
        } else {
            format!("{low} to {high}")
        };
        text.has(&[format!("remainder {bound}{figure}")]);
        text.has(&["spend not read here".to_owned()]);
        for other in list(&section["may_be_one_account_with"]) {
            text.has(&[named(other)]);
        }
    }
    let spend = &section["recorded_spend"];
    let bound = if spend["at_least"] == true {
        "at least "
    } else {
        ""
    };
    text.has(&[
        format!("recorded spend {bound}{} ", thousands(&spend["amount"])),
        format!("over {} call", thousands(&section["answered"]["calls"])),
    ]);
    if let Some(reading) = section["rate_limit_endpoint"].as_object() {
        text.has(&[format!(
            "GET /rate_limit {} of ",
            thousands(&reading["used"])
        )]);
    }
    let after = &section["rate_limited"];
    text.has(&[format!("rate limited {} call", thousands(&after["calls"]))]);
    text.has(&[format!(
        "{} primary, {} secondary",
        thousands(&after["primary"]["calls"]),
        thousands(&after["secondary"]["calls"])
    )]);
    split_shown(text, &section["answered"]);
}
