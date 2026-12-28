//! A `MemoryHost` that can also say which workflow a check came from, which
//! `onevcs-testing`'s own host cannot: it holds no workflow files.
//!
//! Shared with `onevcs`'s `tests/e2e/honesty.rs`, which drives the real publication and
//! the simulated one over it, so both suites mean the same host by it.

use std::collections::BTreeMap;

use onevcs::{
    ArtifactId, ChangeChecks, ChangeId, ChangeRequest, ChangeSpec, Check, Error, HeadActivity,
    Hosting, MergeOutcome, MergePolicy, RemoteHost, RequiredChecks, Result, Sha,
};
use onevcs_testing::{HostState, MemoryHost};

/// The workflow that does not run on `ready_for_review`; every other one does.
pub const NOT_ON_READY: &str = "docs";
/// The workflow whose runs the host fails to read.
pub const UNREADABLE: &str = "unreadable";

/// Run `run` of the required check `name`, reported by `workflow` where one is named.
pub fn run_of(name: &str, workflow: Option<&str>, conclusion: Option<&str>, run: u32) -> Check {
    let from = workflow.map_or_else(String::new, |workflow| format!("workflows/{workflow}/"));
    Check {
        name: name.to_owned(),
        status: if conclusion.is_some() {
            "completed"
        } else {
            "in_progress"
        }
        .to_owned(),
        conclusion: conclusion.map(str::to_owned),
        required: true,
        head: None,
        url: onevcs::Url::parse(&format!("https://github.com/acme-corp/{from}runs/{run}")).ok(),
        started_at: Some(format!("2026-09-30T12:{run:02}:00Z")),
        completed_at: None,
    }
}

/// A host whose first change request reports `draft`, and `after` once it is lifted.
pub fn reporting(draft: &[Check], after: &[Check]) -> MemoryHost {
    let first = ChangeId("1".to_owned());
    MemoryHost::seeded(HostState {
        checks: BTreeMap::from([(first.clone(), draft.to_vec())]),
        checks_after_lift: BTreeMap::from([(first, after.to_vec())]),
        ..HostState::default()
    })
}

/// The host behind it, answering which workflow each [`run_of`] names.
pub struct KnowsWorkflows<'a>(pub &'a MemoryHost);

impl Hosting for KnowsWorkflows<'_> {
    fn for_repo(&self, slug: &str) -> Result<Box<dyn RemoteHost>> {
        Ok(Box::new(KnowsWorkflowsHost(self.0.for_repo(slug)?)))
    }
}

struct KnowsWorkflowsHost(Box<dyn RemoteHost>);

fn workflow_of(check: &Check) -> Result<Option<String>> {
    let mut path = check.url.iter().flat_map(|url| url.path().split('/'));
    let workflow = path
        .find(|part| *part == "workflows")
        .and_then(|_| path.next());
    if workflow == Some(UNREADABLE) {
        return Err(Error::Invalid {
            reason: "the host did not answer".to_owned(),
        });
    }
    Ok(workflow.map(str::to_owned))
}

impl RemoteHost for KnowsWorkflowsHost {
    fn reruns_on_ready(&self, _: &ChangeRequest, check: &Check) -> Result<bool> {
        match workflow_of(check)? {
            Some(workflow) => Ok(workflow != NOT_ON_READY),
            None => Err(Error::Invalid {
                reason: "no workflow is behind it".to_owned(),
            }),
        }
    }
    fn same_workflow(&self, _: &ChangeRequest, one: &Check, other: &Check) -> Result<Option<bool>> {
        let (one, other) = (workflow_of(one)?, workflow_of(other)?);
        Ok(one.zip(other).map(|(one, other)| one == other))
    }

    fn authenticated_user(&self) -> Result<String> {
        self.0.authenticated_user()
    }
    fn open_change(&self, req: ChangeSpec) -> Result<ChangeRequest> {
        self.0.open_change(req)
    }
    fn find_changes(&self, head: &str, base: &str) -> Result<Vec<ChangeRequest>> {
        self.0.find_changes(head, base)
    }
    fn change_checks(&self, cr: &ChangeRequest) -> Result<ChangeChecks> {
        self.0.change_checks(cr)
    }
    fn check_log(&self, cr: &ChangeRequest, check: &Check) -> Result<ArtifactId> {
        self.0.check_log(cr, check)
    }
    fn merge(&self, cr: &ChangeRequest, policy: MergePolicy) -> Result<MergeOutcome> {
        self.0.merge(cr, policy)
    }
    fn merged_at(&self, cr: &ChangeRequest) -> Result<Option<Sha>> {
        self.0.merged_at(cr)
    }
    fn ready_for_review(&self, cr: &ChangeRequest) -> Result<()> {
        self.0.ready_for_review(cr)
    }
    fn is_draft(&self, cr: &ChangeRequest) -> Result<bool> {
        self.0.is_draft(cr)
    }
    fn required_checks_on(&self, base: &str) -> Result<RequiredChecks> {
        self.0.required_checks_on(base)
    }
    fn allows_auto_merge(&self) -> Result<bool> {
        self.0.allows_auto_merge()
    }
    fn head_activity(&self, cr: &ChangeRequest) -> Result<HeadActivity> {
        self.0.head_activity(cr)
    }
}
