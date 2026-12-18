//! Splitting a window's calls by what a caller asks to see.

use std::collections::{BTreeMap, BTreeSet};

use onevcs_usage::{Ci, Kind, Outcome, Record};
use serde::Serialize;
use serde_json::{Map, Value as Json};

use super::window::{self, Spend};
use super::Dimension;

/// The label a run's calls carry, naming the run.
const RUN_LABEL: &str = "onepipeline.run_id";

/// One CI job instance: every field of [`Ci`] but the runner's system, together.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub(super) struct JobInstance {
    pub repository: String,
    pub workflow: String,
    pub job: String,
    pub run_id: String,
    pub run_attempt: String,
    pub instance: String,
}

impl From<&Ci> for JobInstance {
    fn from(ci: &Ci) -> Self {
        Self {
            repository: ci.repository.clone(),
            workflow: ci.workflow.clone(),
            job: ci.job.clone(),
            run_id: ci.run_id.clone(),
            run_attempt: ci.run_attempt.clone(),
            instance: ci.instance.clone(),
        }
    }
}

/// What a call answers one dimension with.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(untagged)]
pub(super) enum Value {
    Text(String),
    Job(JobInstance),
    /// The call carries nothing for it: no label, no session, no CI job.
    Absent,
}

fn value(dimension: &Dimension, call: &Record) -> Value {
    let optional = |text: Option<&String>| text.map_or(Value::Absent, |t| Value::Text(t.clone()));
    let text = |text: &str| Value::Text(text.to_owned());
    match dimension {
        Dimension::Machine => text(&call.machine),
        Dimension::ManagerSession => optional(call.manager_session.as_ref()),
        Dimension::Ci => call
            .ci
            .as_ref()
            .map_or(Value::Absent, |ci| Value::Job(ci.into())),
        Dimension::Tool => text(&call.tool),
        Dimension::Caller => text(&call.caller),
        Dimension::Kind => text(match call.kind {
            Kind::Rest => "rest",
            Kind::Graphql => "graphql",
        }),
        Dimension::Route => text(&call.route),
        Dimension::Repository => optional(call.repository.as_ref()),
        Dimension::Outcome => text(match call.outcome {
            Outcome::Answered => "answered",
            Outcome::Refused => "refused",
            Outcome::RateLimited => "rate-limited",
            Outcome::Unanswered => "unanswered",
            Outcome::Cached => "cached",
        }),
        Dimension::Label(key) => optional(call.labels.get(key.as_str())),
    }
}

/// How many calls, and what they cost.
#[derive(Debug, Clone, Copy, Serialize)]
pub(super) struct Tally {
    pub calls: usize,
    pub spend: u64,
    pub spend_at_least: bool,
}

impl Tally {
    fn of(calls: &[&Record]) -> Self {
        let Spend { amount, at_least } = window::spend(calls.iter().copied());
        Self {
            calls: calls.len(),
            spend: amount,
            spend_at_least: at_least,
        }
    }
}

/// The calls that agree on every dimension asked for.
#[derive(Debug, Clone, Serialize)]
pub(super) struct Group {
    pub by: Map<String, Json>,
    #[serde(skip)]
    pub values: Vec<Value>,
    #[serde(flatten)]
    pub tally: Tally,
}

/// One dimension's split of the same calls.
#[derive(Debug, Clone, Serialize)]
pub(super) struct Table {
    #[serde(serialize_with = "as_text")]
    pub dimension: Dimension,
    pub rows: Vec<Row>,
}

fn as_text<S: serde::Serializer>(dimension: &Dimension, to: S) -> Result<S::Ok, S::Error> {
    to.collect_str(dimension)
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct Row {
    pub value: Value,
    #[serde(flatten)]
    pub tally: Tally,
    /// The row's part of the table's calls, from 0 to 1.
    pub share: f64,
    /// Of a manager session: its own calls, and those of each run it launched.
    #[serde(flatten)]
    pub session: Option<SessionSplit>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct SessionSplit {
    pub own: Tally,
    pub runs: Vec<Run>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct Run {
    pub run_id: String,
    #[serde(flatten)]
    pub tally: Tally,
}

/// One set of calls, split every way asked for.
#[derive(Debug, Clone, Serialize)]
pub(super) struct Split {
    #[serde(flatten)]
    pub tally: Tally,
    pub groups: Vec<Group>,
    pub tables: Vec<Table>,
}

impl Split {
    pub fn new(calls: &[&Record], by: &[Dimension]) -> Self {
        let groups = partition(calls, |call| {
            by.iter().map(|dimension| value(dimension, call)).collect()
        });
        let tables = by.iter().map(|dimension| table(calls, dimension)).collect();
        Self {
            tally: Tally::of(calls),
            groups: groups
                .into_iter()
                .map(|(values, calls): (Vec<Value>, _)| Group {
                    by: by
                        .iter()
                        .zip(&values)
                        .map(|(dimension, value)| {
                            (
                                dimension.to_string(),
                                serde_json::to_value(value).unwrap_or(Json::Null),
                            )
                        })
                        .collect(),
                    values,
                    tally: Tally::of(&calls),
                })
                .collect(),
            tables,
        }
    }
}

fn table(calls: &[&Record], dimension: &Dimension) -> Table {
    let rows = partition(calls, |call| value(dimension, call))
        .into_iter()
        .map(|(value, group)| Row {
            session: (*dimension == Dimension::ManagerSession && value != Value::Absent)
                .then(|| session_split(&group)),
            value,
            tally: Tally::of(&group),
            share: group.len() as f64 / calls.len().max(1) as f64,
        })
        .collect();
    Table {
        dimension: dimension.clone(),
        rows,
    }
}

fn session_split(calls: &[&Record]) -> SessionSplit {
    let mut own = Vec::new();
    let mut runs = Vec::new();
    for (run, calls) in partition(calls, |call| call.labels.get(RUN_LABEL).cloned()) {
        match run {
            None => own = calls,
            Some(run_id) => runs.push(Run {
                run_id,
                tally: Tally::of(&calls),
            }),
        }
    }
    SessionSplit {
        own: Tally::of(&own),
        runs,
    }
}

/// `calls` by what `key` answers, the largest group first and ties by key.
fn partition<'r, K: Ord>(
    calls: &[&'r Record],
    key: impl Fn(&Record) -> K,
) -> Vec<(K, Vec<&'r Record>)> {
    let mut groups: BTreeMap<K, Vec<&Record>> = BTreeMap::new();
    for call in calls {
        groups.entry(key(call)).or_default().push(call);
    }
    let mut groups: Vec<_> = groups.into_iter().collect();
    groups.sort_by_key(|(_, calls)| std::cmp::Reverse(calls.len()));
    groups
}

/// `by` with each dimension once, or the defaults where nothing is asked for.
pub(super) fn dimensions(by: &[Dimension]) -> Vec<Dimension> {
    if by.is_empty() {
        return Dimension::DEFAULTS.to_vec();
    }
    let mut seen = BTreeSet::new();
    by.iter()
        .filter(|dimension| seen.insert((*dimension).clone()))
        .cloned()
        .collect()
}
