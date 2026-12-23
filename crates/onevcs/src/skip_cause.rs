//! Why a required check the host reported skipped on a draft was skipped, as far as
//! the workflow it ran from can say.
//!
//! GitHub counts a skipped job as passing, and reports no reason for the skip. Two
//! skips look identical in its answer and mean opposite things to a publication: a job
//! skipped by a path filter verified everything it was going to, while a job skipped
//! *because the change was a draft* has verified nothing. So once a draft is lifted
//! early, a draft-era skip is read off the workflow file at the head commit:
//!
//! - its run must have **completed successfully** on that commit;
//! - its workflow must **not run again on `ready_for_review`**, since a run that a lift
//!   starts replaces the skip and is what the watch waits for;
//! - the job must be **found** in the file, and neither its own `if:` nor that of any
//!   job up its chain of `needs` may **depend on the change's draft state** — nor any
//!   output of those jobs a condition reads.
//!
//! Anything this cannot read or match is work not yet run, never a pass: the side a
//! wrong answer must fall on is a change left waiting, not a merge nothing verified.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::host::SkippedCheckSource;

/// What a draft-era skip of one required check is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Skip {
    /// GitHub's successful skip, kept: the job's conditions do not depend on draft
    /// state, its run completed successfully, and no lift runs its workflow again.
    Passed,
    /// Its workflow runs on `ready_for_review`, so the run a lift starts replaces this
    /// skip and decides the check. The workflow file it was read from is named.
    Replaced { workflow: String },
    /// Work that has not run, and why, naming the job.
    NotRun { because: String },
}

impl Skip {
    /// Whether the skip is kept as GitHub's verdict.
    pub(crate) fn passed(&self) -> bool {
        matches!(self, Skip::Passed)
    }
}

/// Classify the skip of the required check `check`, from where the host said it came.
pub(crate) fn classify(check: &str, source: Option<&SkippedCheckSource>) -> Skip {
    let Some(source) = source else {
        return not_run(format!(
            "the host could not tie {check:?} to a workflow run on the head commit"
        ));
    };
    let path = &source.workflow_path;
    if !source.run_completed {
        return not_run(format!(
            "the run of {path} that skipped {check:?} has not completed"
        ));
    }
    if source.run_conclusion.as_deref() != Some("success") {
        return not_run(format!(
            "the run of {path} that skipped {check:?} ended {}, not successfully",
            source
                .run_conclusion
                .as_deref()
                .unwrap_or("with no conclusion")
        ));
    }
    let Some(text) = source.workflow.as_deref() else {
        return not_run(format!("{path} was not read at the head commit"));
    };
    match workflow_skip(check, path, text) {
        Ok(skip) => skip,
        Err(because) => not_run(because),
    }
}

fn not_run(because: String) -> Skip {
    Skip::NotRun { because }
}

/// The skip as the workflow file `text`, at `path`, decides it; `Err` naming what could
/// not be read or matched.
fn workflow_skip(check: &str, path: &str, text: &str) -> Result<Skip, String> {
    let document: Value = crate::yaml::from_str(text)
        .map_err(|unread| format!("{path} could not be read as a workflow: {unread}"))?;
    let on = document
        .get("on")
        .ok_or_else(|| format!("{path} names no events it runs on"))?;
    if runs_on_ready_for_review(on)
        .ok_or_else(|| format!("which events {path} runs on could not be read"))?
    {
        return Ok(Skip::Replaced {
            workflow: path.to_owned(),
        });
    }
    let jobs = document
        .get("jobs")
        .and_then(Value::as_object)
        .ok_or_else(|| format!("{path} has no jobs this could read"))?;
    let (key, _) = job_of(jobs, check, path)?;
    let chain = chain_of(jobs, key, path)?;
    let mut conditions = Vec::new();
    for job in &chain {
        match jobs[job.as_str()].get("if") {
            None | Some(Value::Null | Value::Bool(_)) => {}
            Some(Value::String(condition)) => conditions.push((job, condition.as_str())),
            Some(_) => {
                return Err(format!(
                    "job {job:?} in {path} has a condition this could not read"
                ))
            }
        }
    }
    let leads = |job: &str| {
        if job == key {
            format!("job {job:?}")
        } else {
            format!("job {key:?} needs {job:?}, and its")
        }
    };
    for (job, condition) in &conditions {
        if mentions_draft(condition) {
            return Ok(Skip::NotRun {
                because: format!(
                    "{} condition `{}` depends on whether the change is a draft",
                    leads(job),
                    condition.trim()
                ),
            });
        }
    }
    // A condition that reads another job's outputs is only as free of draft state as
    // those outputs, and the steps that set them.
    if conditions
        .iter()
        .any(|(_, condition)| condition.contains("needs."))
    {
        for job in &chain {
            let definition = &jobs[job.as_str()];
            let read = ["outputs", "steps"]
                .iter()
                .filter_map(|field| definition.get(*field))
                .any(|value| mentions_draft(&value.to_string()));
            if read {
                return Ok(Skip::NotRun {
                    because: format!(
                        "job {key:?} is conditioned on outputs of {job:?}, which reads whether \
                         the change is a draft"
                    ),
                });
            }
        }
    }
    Ok(Skip::Passed)
}

/// Whether a workflow's `on:` runs it when a draft is marked ready for review; `None`
/// where it could not be read.
///
/// Only `pull_request` and `pull_request_target` fire on it, and only where their
/// `types` name it: their default types are `opened`, `synchronize` and `reopened`.
fn runs_on_ready_for_review(on: &Value) -> Option<bool> {
    let names = |value: &Value| -> Option<Vec<String>> {
        match value {
            Value::String(one) => Some(vec![one.clone()]),
            Value::Array(many) => many
                .iter()
                .map(|item| item.as_str().map(str::to_owned))
                .collect(),
            _ => None,
        }
    };
    match on {
        Value::String(_) | Value::Array(_) => names(on).map(|_| false),
        Value::Object(events) => {
            let mut fires = false;
            for event in ["pull_request", "pull_request_target"] {
                match events.get(event) {
                    None | Some(Value::Null) => {}
                    Some(Value::Object(config)) => match config.get("types") {
                        None | Some(Value::Null) => {}
                        Some(types) => {
                            fires |= names(types)?.iter().any(|kind| kind == "ready_for_review");
                        }
                    },
                    Some(_) => return None,
                }
            }
            Some(fires)
        }
        _ => None,
    }
}

/// The one job whose check is `check`: its key or its `name:`.
fn job_of<'jobs>(
    jobs: &'jobs serde_json::Map<String, Value>,
    check: &str,
    path: &str,
) -> Result<(&'jobs str, &'jobs Value), String> {
    let matched: Vec<(&str, &Value)> = jobs
        .iter()
        .filter(|(key, job)| {
            job.get("name")
                .and_then(Value::as_str)
                .map_or(key.as_str() == check, |name| name == check)
        })
        .map(|(key, job)| (key.as_str(), job))
        .collect();
    match matched.as_slice() {
        [one] => Ok(*one),
        [] => Err(format!("no job in {path} reports as {check:?}")),
        _ => Err(format!("several jobs in {path} report as {check:?}")),
    }
}

/// `key` and every job up its chain of `needs`, each once.
fn chain_of(
    jobs: &serde_json::Map<String, Value>,
    key: &str,
    path: &str,
) -> Result<Vec<String>, String> {
    let mut seen = BTreeSet::new();
    let mut order = Vec::new();
    let mut waiting = vec![key.to_owned()];
    while let Some(job) = waiting.pop() {
        if !seen.insert(job.clone()) {
            continue;
        }
        let definition = jobs.get(&job).ok_or_else(|| {
            format!("job {key:?} in {path} needs {job:?}, which it does not define")
        })?;
        let needs = match definition.get("needs") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::String(one)) => vec![one.clone()],
            Some(Value::Array(many)) => many
                .iter()
                .map(|item| item.as_str().map(str::to_owned))
                .collect::<Option<Vec<String>>>()
                .ok_or_else(|| format!("what job {job:?} in {path} needs could not be read"))?,
            Some(_) => {
                return Err(format!(
                    "what job {job:?} in {path} needs could not be read"
                ))
            }
        };
        waiting.extend(needs);
        order.push(job);
    }
    Ok(order)
}

fn mentions_draft(text: &str) -> bool {
    text.to_ascii_lowercase().contains("draft")
}

/// Every check's classification, by name, from the host's answer about them: `answer`
/// is one source per check in `checks`' order, or the reason none could be read.
pub(crate) fn classify_all(
    checks: &[crate::host::Check],
    answer: Result<Vec<Option<SkippedCheckSource>>, String>,
) -> BTreeMap<String, Skip> {
    match answer {
        Ok(sources) if sources.len() == checks.len() => checks
            .iter()
            .zip(&sources)
            .map(|(check, source)| (check.name.clone(), classify(&check.name, source.as_ref())))
            .collect(),
        Ok(_) => unread(
            checks,
            "the host answered about a different number of checks",
        ),
        Err(because) => unread(checks, &because),
    }
}

fn unread(checks: &[crate::host::Check], because: &str) -> BTreeMap<String, Skip> {
    checks
        .iter()
        .map(|check| {
            (
                check.name.clone(),
                not_run(format!(
                    "where {:?} came from could not be read: {because}",
                    check.name
                )),
            )
        })
        .collect()
}
