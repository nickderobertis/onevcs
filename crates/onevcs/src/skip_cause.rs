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
//! - the job must be **found** in the file, and nothing that decides whether it runs may
//!   be able to **depend on the change's draft state**.
//!
//! That last test admits what is known to read alike on a draft and a ready change and
//! refuses the rest, rather than looking for the draft state: a workflow can carry it by
//! more routes than a search could name. An expression may read only [`STEADY`] and
//! [`STEADY_OF_THE_CHANGE`], and a job whose outputs a condition can read may run only
//! [`PATH_FILTER_STEPS`], since any other code can read the event or ask the host.
//!
//! Anything this cannot read, match or admit is work not yet run, never a pass: the side
//! a wrong answer must fall on is a change left waiting, not a merge nothing verified.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::host::SkippedCheckSource;

/// The `github` context's properties that read alike on a draft and a ready change.
const STEADY: [&str; 13] = [
    "actor",
    "base_ref",
    "event_name",
    "head_ref",
    "ref",
    "ref_name",
    "ref_type",
    "repository",
    "repository_owner",
    "sha",
    "token",
    "triggering_actor",
    "workflow",
];

/// The fields of `github.event.pull_request` that do. `mergeable_state` is one that does
/// not: a draft's is `draft`.
const STEADY_OF_THE_CHANGE: [&str; 6] = ["base", "head", "labels", "number", "title", "user"];

/// The actions a job deciding by changed paths may run: a checkout, and path filters
/// whose outputs are the paths a change touches.
const PATH_FILTER_STEPS: [&str; 3] = [
    "actions/checkout",
    "dorny/paths-filter",
    "tj-actions/changed-files",
];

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
    match source {
        SkippedCheckSource::Unsuccessful {
            workflow_path,
            reported,
        } => not_run(format!(
            "the run of {workflow_path} that skipped {check:?} has not succeeded: the host \
             reports it {reported}"
        )),
        SkippedCheckSource::Succeeded {
            workflow_path,
            workflow,
        } => workflow_skip(check, workflow_path, workflow).unwrap_or_else(not_run),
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
    let mut reads_other_jobs = false;
    for job in &chain {
        let definition = &jobs[job.as_str()];
        match definition.get("if") {
            None | Some(Value::Null | Value::Bool(_)) => {}
            Some(Value::String(condition)) => {
                if let Some(read) = unsteady(condition) {
                    return Err(format!(
                        "{} condition `{}` reads `{read}`, which may depend on whether the \
                         change is a draft",
                        whose(key, job),
                        condition.trim()
                    ));
                }
                reads_other_jobs |= condition.to_ascii_lowercase().contains("needs");
            }
            Some(_) => {
                return Err(format!(
                    "job {job:?} in {path} has a condition this could not read"
                ))
            }
        }
        // A matrix an expression builds can come out empty, which runs nothing.
        if definition
            .get("strategy")
            .is_some_and(|strategy| strategy.to_string().contains("${{"))
        {
            return Err(format!(
                "{} matrix is computed as the workflow runs, so whether it is empty may depend \
                 on whether the change is a draft",
                whose(key, job)
            ));
        }
        if definition.get("uses").is_some() {
            return Err(format!(
                "{} work is a reusable workflow this does not read, which may depend on \
                 whether the change is a draft",
                whose(key, job)
            ));
        }
    }
    for job in chain.iter().filter(|job| job.as_str() != key) {
        let definition = &jobs[job.as_str()];
        // Such a job can fail in a run that succeeds, so its code decides what follows it.
        let may_fail = !matches!(
            definition.get("continue-on-error"),
            None | Some(Value::Null | Value::Bool(false))
        );
        let hands_outputs = reads_other_jobs && definition.get("outputs").is_some();
        if may_fail || hands_outputs {
            decides_by_paths_alone(definition, document.get("env"))
                .map_err(|because| format!("{} result {because}", whose(key, job)))?;
        }
    }
    Ok(Skip::Passed)
}

/// How a message about the check's job `key` leads into something of `job`'s, which is
/// that job or one up its `needs`.
fn whose(key: &str, job: &str) -> String {
    if job == key {
        format!("job {job:?}")
    } else {
        format!("job {key:?} needs {job:?}, and its")
    }
}

/// Whether what the job `definition` answers can only be a matter of the paths a change
/// touches, under its workflow's `env`; `Err` saying what else it may be.
fn decides_by_paths_alone(definition: &Value, env: Option<&Value>) -> Result<(), String> {
    if let Some(read) = env
        .and_then(unsteady_within)
        .or_else(|| unsteady_within(definition))
    {
        return Err(format!(
            "reads `{read}`, which may depend on whether the change is a draft"
        ));
    }
    let steps = definition
        .get("steps")
        .and_then(Value::as_array)
        .ok_or("comes from steps this could not read")?;
    let filters = |step: &Value| {
        step.get("uses")
            .and_then(Value::as_str)
            .is_some_and(|uses| {
                let action = uses.split('@').next().unwrap_or_default();
                PATH_FILTER_STEPS.contains(&action.to_ascii_lowercase().as_str())
            })
    };
    if steps.iter().all(filters) {
        Ok(())
    } else {
        Err(
            "comes from a step that is not a known path filter, whose code may read whether \
             the change is a draft"
                .to_owned(),
        )
    }
}

/// The first read in any expression under `value` that [`unsteady`] answers.
fn unsteady_within(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => text.find("${{").and_then(|at| unsteady(&text[at..])),
        Value::Array(items) => items.iter().find_map(unsteady_within),
        // An `if:` is an expression whether or not it is written inside `${{ }}`.
        Value::Object(fields) => fields.iter().find_map(|(name, field)| match field {
            Value::String(condition) if name == "if" => unsteady(condition),
            field => unsteady_within(field),
        }),
        _ => None,
    }
}

/// The first read of the `github` context in `expression` that is not known to be the
/// same on a draft and a ready change: an unlisted field, or one reached any way but by
/// its dotted name, the whole context among them.
///
/// The text is not parsed, so the word inside a string literal counts as a read too.
fn unsteady(expression: &str) -> Option<String> {
    let text = expression.to_ascii_lowercase();
    let named = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.');
    text.split(|c| !named(c))
        .filter(|read| read.split('.').next() == Some("github"))
        .find(|read| {
            let path: Vec<&str> = read.split('.').skip(1).collect();
            match path.as_slice() {
                ["event", "pull_request", field, ..] => !STEADY_OF_THE_CHANGE.contains(field),
                [property, ..] => !STEADY.contains(property),
                [] => true,
            }
        })
        .map(str::to_owned)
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
    let mut matched: Vec<(&str, &Value)> = Vec::new();
    for (key, job) in jobs {
        if !job.is_object() {
            return Err(format!(
                "job {key:?} in {path} is not a job this could read"
            ));
        }
        let reports_as = match job.get("name") {
            None | Some(Value::Null) => key.as_str(),
            Some(Value::String(name)) => name.as_str(),
            Some(_) => {
                return Err(format!(
                    "job {key:?} in {path} has a name this could not read"
                ))
            }
        };
        if reports_as == check {
            matched.push((key.as_str(), job));
        }
    }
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

/// How much a skip vouches for its check, least first: what one name keeps of several.
fn vouches_for(skip: &Skip) -> u8 {
    match skip {
        Skip::NotRun { .. } => 0,
        Skip::Replaced { .. } => 1,
        Skip::Passed => 2,
    }
}

/// Every check's classification, by name, from the host's answer about them: `answer`
/// is one source per check in `checks`' order — a check it holds no source for is one
/// the host could not tie to a run — or the reason none could be read.
///
/// Several checks can share a name — one job in each of two workflows — and a required
/// check is one name, so the name keeps the least its skips vouch for, whatever order
/// the host listed them in: any skip not run is the name's, then any a lift replaces,
/// and only a name whose every skip passed is passed.
pub(crate) fn classify_all(
    checks: &[crate::host::Check],
    answer: Result<Vec<Option<SkippedCheckSource>>, String>,
) -> BTreeMap<String, Skip> {
    match answer {
        Ok(sources) => {
            let mut by_name: BTreeMap<String, Skip> = BTreeMap::new();
            for (at, check) in checks.iter().enumerate() {
                let source = sources.get(at).and_then(Option::as_ref);
                let skip = classify(&check.name, source);
                match by_name.get(&check.name) {
                    Some(held) if vouches_for(held) <= vouches_for(&skip) => {}
                    _ => {
                        by_name.insert(check.name.clone(), skip);
                    }
                }
            }
            by_name
        }
        Err(because) => checks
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
            .collect(),
    }
}
