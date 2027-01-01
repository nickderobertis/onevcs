//! `onevcs status` of a branch with an open change request, over the stand-in for GitHub.

use serde_json::{json, Value};

use crate::support::Host;

const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";

/// Each check: its name, its status and its conclusion, as GitHub's GraphQL spells them, and
/// whether it is a commit status rather than a check run.
type Checked = (&'static str, &'static str, Option<&'static str>, bool);

const CHECKS: [Checked; 6] = [
    ("gate", "COMPLETED", Some("SUCCESS"), false),
    ("docs", "COMPLETED", Some("SKIPPED"), false),
    ("slow", "IN_PROGRESS", None, false),
    ("lint", "COMPLETED", Some("FAILURE"), false),
    ("vendor", "ERROR", None, true),
    ("preview", "PENDING", None, true),
];

/// The branch's change request as both of GitHub's interfaces tell it: open, a draft, with
/// [`CHECKS`] on its head, a ruleset requiring `gate` and a classic rule requiring `vendor`.
pub fn open(host: &Host) -> (String, String) {
    let branch = &host.history.undecided[0];
    let repo = branch.repository.trim_start_matches("github.com/");
    let number: u64 = branch
        .change_url
        .rsplit('/')
        .next()
        .expect("a number")
        .parse()
        .expect("a number");
    let at = |id: usize| format!("2026-10-01T00:00:0{id}Z");
    let context = |(id, (name, status, conclusion, posted)): (usize, &Checked)| match posted {
        true => json!({"__typename": "StatusContext", "context": name, "state": status,
            "targetUrl": format!("https://ci.example.invalid/{name}"), "createdAt": at(id)}),
        false => json!({"__typename": "CheckRun", "databaseId": id, "name": name,
            "status": status, "conclusion": conclusion, "startedAt": at(id),
            "completedAt": conclusion.map(|_| at(id)),
            "detailsUrl": format!("https://github.com/{repo}/actions/runs/1/job/1")}),
    };
    let whole = |nodes: Value| json!({"pageInfo": {"hasNextPage": false}, "nodes": nodes});
    let pull = |owner: &str, number: u64, draft: bool, contexts: Vec<Value>| {
        json!({
            "url": format!("https://github.com/{repo}/pull/{number}"), "number": number,
            "isDraft": draft, "headRefOid": HEAD, "headRepositoryOwner": {"login": owner},
            "commits": {"nodes": [{"commit": {
                "statusCheckRollup": {"contexts": whole(json!(contexts))}}}]},
        })
    };
    host.github.says(
        &format!("open from {}", branch.branch),
        &json!({"data": {"rateLimit": {"cost": 1}, "repository": {
            "defaultBranchRef": {"name": "main"},
            "rulesets": whole(json!([{
                "target": "BRANCH", "enforcement": "ACTIVE",
                "conditions": {"refName": {"include": ["~DEFAULT_BRANCH"], "exclude": []}},
                "rules": whole(json!([{"type": "REQUIRED_STATUS_CHECKS", "parameters": {
                    "requiredStatusChecks": [{"context": "gate"}]}}])),
            }])),
            "branchProtectionRules": whole(json!([{
                "databaseId": 1, "pattern": "main", "requiredStatusCheckContexts": ["vendor"]}])),
            // A fork's branch of the same name is somebody else's, and is newer here.
            "pullRequests": whole(json!([
                pull("somebody-else", number + 1, false, Vec::new()),
                pull("synthetic", number, true, CHECKS.iter().enumerate().map(context).collect()),
            ])),
        }}}),
    );

    // The same change request, as the REST reads tell it.
    let rest = json!({"html_url": branch.change_url, "number": number, "draft": true,
        "title": "feat: it", "body": "", "state": "open",
        "head": {"sha": HEAD}, "base": {"ref": "main"}});
    let head = branch.branch.replace('/', "%2F");
    let listing =
        format!("repos/{repo}/pulls?head=synthetic%3A{head}&base=main&state=open&per_page=100");
    host.github.says(&listing, &json!([rest]));
    host.github
        .says(&format!("repos/{repo}/pulls/{number}"), &rest);
    // GitHub lists the runs of a commit newest first, and its statuses oldest first.
    let listed = || CHECKS.iter().enumerate();
    let runs: Vec<Value> = listed()
        .rev()
        .filter(|(_, (.., posted))| !posted)
        .map(|(id, (name, status, conclusion, _))| {
            json!({"id": id, "name": name, "status": status.to_lowercase(), "head_sha": HEAD,
                "conclusion": conclusion.map(str::to_lowercase), "started_at": at(id)})
        })
        .collect();
    host.github.says(
        &format!("repos/{repo}/commits/{HEAD}/check-runs?per_page=100"),
        &json!({"total_count": runs.len(), "check_runs": runs}),
    );
    let posted: Vec<Value> = listed()
        .filter(|(_, (.., posted))| *posted)
        .map(|(id, (name, state, ..))| {
            json!({"context": name, "state": state.to_lowercase(), "created_at": at(id)})
        })
        .collect();
    host.github.says(
        &format!("repos/{repo}/commits/{HEAD}/status?per_page=100"),
        &json!({"sha": HEAD, "total_count": posted.len(), "statuses": posted}),
    );
    host.github.says(
        &format!("repos/{repo}/rules/branches/main"),
        &json!([{"type": "required_status_checks",
            "parameters": {"required_status_checks": [{"context": "gate"}]}}]),
    );
    host.github.says(
        &format!("repos/{repo}/branches/main/protection/required_status_checks"),
        &json!({"contexts": ["vendor"]}),
    );
    (branch.branch.clone(), branch.change_url.clone())
}

#[test]
fn a_branch_with_an_open_change_request_is_reported_from_one_request() {
    let host = Host::small();
    let (branch, url) = open(&host);

    // As every build before this one read it, and as one is still read where the one query is
    // refused: one REST request after another.
    host.github.refuses_graphql(true);
    let before = host.json(host.home(), &["status", &branch]);
    let asked = host.github.asked();
    assert_eq!(asked.len(), 7, "one refused, and six: {asked:?}");
    host.github.refuses_graphql(false);

    for reference in [&branch, &url] {
        let now = host.json(host.home(), &["status", reference]);
        let asked = host.github.asked();
        assert_eq!(asked, [format!("api open from {branch}")], "one request");
        for section in ["publication", "checks", "branch", "next"] {
            assert_eq!(now[section], before[section], "{reference}: {section}");
        }
        assert_eq!(now["publication"]["state"], "open", "{now}");
        assert_eq!(now["publication"]["change_url"], *url, "{now}");
        assert_eq!(now["publication"]["held_as_draft"], true, "{now}");
        let required: Vec<&str> = now["checks"]["checks"]
            .as_array()
            .expect("the checks")
            .iter()
            .filter(|check| check["required"] == true)
            .filter_map(|check| check["name"].as_str())
            .collect();
        assert_eq!(required, ["gate", "vendor"], "{now}");
        assert_eq!(now["checks"]["checks"].as_array().expect("checks").len(), 6);
    }

    // An answer that is a part of it is no answer: more change requests than its page holds, or
    // more rulesets, so that what the base requires is not all there. Each is read the old way.
    for pages in ["pullRequests", "rulesets"] {
        let asked_for = format!("open from {branch}");
        let more = format!("/data/repository/{pages}/pageInfo/hasNextPage");
        let whole = host.github.amends(&asked_for, &more, json!(true));
        let now = host.json(host.home(), &["status", &branch]);
        assert_eq!(now, before, "{pages}: what the REST reads answer");
        let asked = host.github.asked();
        assert_eq!(asked.len(), 7, "{pages}: one in part, and six: {asked:?}");
        host.github.amends(&asked_for, &more, whole);
    }

    // A branch with nothing open is still one request, and says so.
    let other = &host.history.undecided[1];
    let none = host.json(host.home(), &["status", &other.branch]);
    assert_eq!(
        none["publication"]["state"], "closed-without-landing",
        "{none}"
    );
    assert_eq!(host.github.asked().len(), 1);
}
