//! Several repositories' facts from GitHub, asked as one GraphQL query: one alias
//! `v<index>` per repository whose visibility is asked, and one `r<index>` per repository
//! asked what a merge into its default branch requires.
//!
//! What a merge requires is read off the branch itself, so GitHub decides which rulesets
//! and which one classic rule apply, as its REST reads of the same branch do.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::error::{invalid, Result};
use crate::gh;
use crate::host::{ProtectionSource, RequiredChecks};
use crate::host_query::RepositorySlug;
use crate::ops::RequiredChecksAnswer;
use crate::standings::github::{nodes, ruled_contexts, texts};

use super::Visibility;

/// `viewerCanAdminister` because GitHub answers a credential without administration
/// rights a `null` classic rule and no error, exactly as it answers one that may read
/// protection about a branch that has none.
const REQUIRED_FIELDS: &str = "fragment Required on Repository { viewerCanAdminister \
defaultBranchRef { name rules(first: 100) { pageInfo { hasNextPage } nodes { type parameters { \
... on RequiredStatusChecksParameters { requiredStatusChecks { context } } } } } \
branchProtectionRule { requiredStatusCheckContexts } } }";

/// What GitHub says of each repository, in the order asked. An `Err` is a question that
/// got no answer about any of them; one repository's own failure is its own entry.
pub(crate) fn ask(
    visibility_of: &[RepositorySlug],
    required_checks_of: &[RepositorySlug],
) -> Result<(Vec<Result<Visibility>>, Vec<RequiredChecksAnswer>)> {
    let page = gh::graphql_page(&query(visibility_of, required_checks_of)?)?;
    let visibilities = (0..visibility_of.len())
        .map(|at| visibility(&page, &format!("v{at}")))
        .collect();
    let required = (0..required_checks_of.len())
        .map(|at| {
            required_checks(&page, &format!("r{at}")).unwrap_or_else(|failed| {
                RequiredChecksAnswer::Unreadable {
                    reason: failed.to_string(),
                }
            })
        })
        .collect();
    Ok((visibilities, required))
}

fn query(
    visibility_of: &[RepositorySlug],
    required_checks_of: &[RepositorySlug],
) -> Result<String> {
    let mut text = String::from("query {");
    let asked = [
        ("v", visibility_of, "visibility"),
        ("r", required_checks_of, "...Required"),
    ];
    for (alias, slugs, selection) in asked {
        for (at, slug) in slugs.iter().enumerate() {
            let (owner, name) = slug
                .as_str()
                .split_once('/')
                .ok_or_else(|| invalid(format!("{slug:?} does not name one repository")))?;
            // A JSON string is a GraphQL string literal, so no slug can reach outside its own.
            text.push_str(&format!(
                " {alias}{at}: repository(owner: {}, name: {}) {{ {selection} }}",
                Value::from(owner),
                Value::from(name),
            ));
        }
    }
    text.push_str(" }");
    if !required_checks_of.is_empty() {
        text.push(' ');
        text.push_str(REQUIRED_FIELDS);
    }
    Ok(text)
}

/// The errors GitHub reports at or below `alias`, each with its path past the alias. One
/// naming no path is about the whole query, so it is every alias's.
fn errors<'a>(page: &'a Value, alias: &str) -> Vec<(Vec<&'a str>, &'a Value)> {
    let listed = page.get("errors").and_then(Value::as_array);
    listed
        .into_iter()
        .flatten()
        .filter_map(|error| {
            let Some(path) = error.get("path").and_then(Value::as_array) else {
                return Some((Vec::new(), error));
            };
            let mut path = path.iter().filter_map(Value::as_str);
            (path.next() == Some(alias)).then(|| (path.collect(), error))
        })
        .collect()
}

fn said(error: &Value) -> String {
    let message = error.get("message").and_then(Value::as_str);
    message.map_or_else(|| error.to_string(), str::to_owned)
}

/// Whether `error` is GitHub's answer about the repository — it is not there, or not this
/// credential's to read — rather than a part of the query it failed to answer.
fn refuses(error: &Value) -> bool {
    matches!(
        error.get("type").and_then(Value::as_str),
        Some("NOT_FOUND" | "FORBIDDEN")
    )
}

fn visibility(page: &Value, alias: &str) -> Result<Visibility> {
    match page
        .pointer(&format!("/data/{alias}/visibility"))
        .and_then(Value::as_str)
    {
        Some("PUBLIC") => return Ok(Visibility::Public),
        Some("PRIVATE" | "INTERNAL") => return Ok(Visibility::Private),
        _ => {}
    }
    match errors(page, alias).first() {
        Some((_, error)) if !refuses(error) => Err(gh::Unanswered {
            said: "GitHub's GraphQL API failed to answer about one repository".to_owned(),
            detail: said(error),
            rate_limit: None,
        }
        .into_error()),
        Some((_, error)) => Err(invalid(said(error))),
        None => Err(invalid(
            "GitHub answered about a repository without its visibility",
        )),
    }
}

/// What a merge into the default branch of `alias` requires, read as
/// [`RemoteHost::required_checks_on`](crate::RemoteHost::required_checks_on) reads it:
/// the rulesets' refusal is the whole read's, and classic protection's is recorded beside
/// what the rulesets said.
fn required_checks(page: &Value, alias: &str) -> Result<RequiredChecksAnswer> {
    let errors = errors(page, alias);
    let of_classic =
        |path: &[&str]| path.starts_with(&["defaultBranchRef", "branchProtectionRule"]);
    if let Some((_, error)) = errors.iter().find(|(path, _)| !of_classic(path)) {
        return Err(invalid(said(error)));
    }
    let repository = page
        .pointer(&format!("/data/{alias}"))
        .filter(|found| found.is_object())
        .ok_or_else(|| invalid("GitHub answered the question without one of its repositories"))?;
    let branch = repository
        .get("defaultBranchRef")
        .filter(|found| found.is_object())
        .ok_or_else(|| invalid("the repository has no default branch to merge into"))?;
    let base = branch
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("GitHub answered a default branch without its name"))?;
    let rules = branch
        .get("rules")
        .ok_or_else(|| invalid("GitHub answered a default branch without its rules"))?;
    if rules.pointer("/pageInfo/hasNextPage") != Some(&Value::Bool(false)) {
        return Err(invalid(format!(
            "{base:?} has more rules than one page of the read, so what a merge into it \
             requires cannot be read whole"
        )));
    }
    let mut checks = BTreeSet::new();
    for rule in nodes(rules, "rules")? {
        checks.extend(ruled_contexts(rule)?);
    }
    let mut unconsulted = BTreeMap::new();
    let may_read = repository.get("viewerCanAdminister") == Some(&Value::Bool(true));
    match branch
        .get("branchProtectionRule")
        .filter(|rule| !rule.is_null())
    {
        Some(rule) => checks.extend(texts(
            rule.get("requiredStatusCheckContexts"),
            &format!("the contexts the protection rule for {base:?} requires"),
        )?),
        None => {
            let refusal = match errors.first() {
                Some((_, error)) => Some(said(error)),
                None if may_read => None,
                None => Some(
                    "this credential does not administer the repository, and GitHub shows its \
                     classic branch protection to no other"
                        .to_owned(),
                ),
            };
            if let Some(refusal) = refusal {
                unconsulted.insert(ProtectionSource::BranchProtection, refusal);
            }
        }
    }
    Ok(RequiredChecksAnswer::Answered {
        base: base.to_owned(),
        checks: RequiredChecks {
            checks,
            unconsulted,
        },
    })
}
