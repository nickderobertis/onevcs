//! Placement and the explicit, tree-bound crossing out of a caller-owned root.

use std::collections::HashSet;

use super::sealing::Bundle;
use super::*;
use crate::provenance;

/// Where a sealed clone keeps the shared branch's tip as it stood at the open: history
/// already in shared space, which a session continuing it did not make.
const SHARED_START: &str = "refs/onevcs/sealed-start";

pub(crate) fn open(registry: &Registry, request: &SessionRequest, root: &Path) -> Result<Opening> {
    if !root.is_absolute() {
        return Err(error::invalid("sealed root must be an absolute directory"));
    }
    if request.worktree_of.is_some() {
        return Err(error::invalid(
            "sealed placement cannot reuse a shared worktree",
        ));
    }
    let bundle = request
        .resume_bundle
        .as_ref()
        .map(|path| std::fs::canonicalize(path).map_err(error::at("read resume bundle at", path)))
        .transpose()?;
    label::validate(&request.labels)?;
    if let (Some(branch), Some(proposed)) = (&request.branch, &request.branch_name) {
        return Err(both_named(branch, proposed));
    }
    let resolution = store::resolve(registry, &request.repo)?;
    let execution =
        execution_checkout(registry, &resolution, request.execution_checkout.as_deref())?;
    let _lent = lend(&execution)?;
    let base = match &request.base {
        Some(base) => base.clone(),
        None => git::default_branch(&execution, "origin")?,
    };
    let base = Ref::try_from(base).map_err(error::invalid)?;
    let token = ids::session_token();
    let prefix = branches::resolve_for(request.branch_prefix.as_deref())?;
    let bundle_branch = bundle
        .as_ref()
        .map(|path| -> Result<Ref> {
            let heads = git::checked(
                &[
                    "bundle",
                    "list-heads",
                    &git::git_path(path).to_string_lossy(),
                ],
                Some(&execution),
            )?
            .stdout;
            let branches = heads
                .lines()
                .filter_map(|line| line.split_once(" refs/heads/").map(|(_, branch)| branch))
                .collect::<Vec<_>>();
            if branches.len() != 1 {
                return Err(error::invalid("resume bundle must hold exactly one branch"));
            }
            Ref::try_from(branches[0].to_owned()).map_err(error::invalid)
        })
        .transpose()?;
    if bundle_branch.is_some() && request.branch_name.is_some() {
        return Err(error::invalid(
            "resume bundle continues its branch; branch-name proposes a new one",
        ));
    }
    if let (Some(bundle_branch), Some(branch)) = (&bundle_branch, &request.branch) {
        if **bundle_branch != *branch {
            return Err(error::invalid(
                "resume bundle does not hold the requested branch",
            ));
        }
    }
    let branch = match (&request.branch, &request.branch_name) {
        (None, None) if bundle_branch.is_some() => bundle_branch
            .clone()
            .ok_or_else(|| error::invalid("resume bundle has no branch"))?,
        (Some(branch), _) => Ref::try_from(branch.clone()).map_err(error::invalid)?,
        (None, Some(proposal)) => {
            let composed = stem(proposal, &prefix.value)?;
            first_free(registry, &resolution, &execution, proposal, &composed)?
        }
        _ => Ref::try_from(format!("{}onevcs/{token}", prefix.value)).map_err(error::invalid)?,
    };
    if branch == base {
        return Err(same_branch_and_base(&base));
    }
    let identity_name = identity_dir(&resolution.key)?;
    let identity_name = identity_name
        .file_name()
        .ok_or_else(|| error::invalid("identity has no directory name"))?;
    let run_root = root.join("onevcs").join(identity_name).join(&token);
    home::ensure_dir(&run_root)?;
    let clone = run_root.join("clone");
    let worktree = run_root.join("worktree");
    let result = (|| {
        let origin = git::remote_url(&execution, "origin")?;
        git::clone_sharing(&execution, &clone, &origin, &base)?;
        let base_commit = git::tip(&clone, &integrated_base(&clone, &base))
            .ok_or_else(|| error::invalid(format!("sealed session base {base:?} has no commit")))?;
        let shared = git::tip(&execution, &format!("refs/heads/{branch}")).is_some();
        if shared {
            git::checked(
                &[
                    "fetch",
                    "--no-tags",
                    &git::git_path(&execution).to_string_lossy(),
                    &format!("refs/heads/{branch}:{SHARED_START}"),
                ],
                Some(&clone),
            )?;
        }
        if let Some(bundle) = &bundle {
            git::checked(
                &[
                    "fetch",
                    "--no-tags",
                    &git::git_path(bundle).to_string_lossy(),
                    &format!("refs/heads/{branch}:refs/heads/{branch}"),
                ],
                Some(&clone),
            )?;
            git::worktree_add_existing(&clone, &worktree, &branch)?;
        } else if shared {
            git::update_ref(&clone, &format!("refs/heads/{branch}"), SHARED_START)?;
            git::worktree_add_existing(&clone, &worktree, &branch)?;
        } else {
            git::worktree_add(&clone, &worktree, &branch, &base_commit)?;
        }
        let record = Record {
            version: RECORD_VERSION,
            token: Token::try_from(token.clone()).map_err(error::invalid)?,
            identity: resolution.key.clone(),
            alias: resolution.alias.clone(),
            branch,
            base,
            change_base: None,
            stack_tip: None,
            worktree,
            clone,
            run_root: run_root.clone(),
            slot: None,
            sealing: Sealing::Unreleased {
                root: root.to_owned(),
                base: git::ObjectId::parse(&base_commit)
                    .ok_or_else(|| error::invalid("sealed base is not a complete object ID"))?,
                bundle: None,
            },
            execution_checkout: execution,
            publication_checkout: resolution.publication,
            state: Lifecycle::Open,
            owner_pid: std::process::id(),
            owner_started: process_started(std::process::id()),
            retried_by: None,
            labels: request.labels.clone(),
            carried: Remainder::default(),
        };
        create(&record)?;
        let mut stream = Stream::open(&token)?;
        stream.label("identity", &record.identity);
        stream.emit(
            EventKind::SessionOpened,
            object(json!({"token": token, "branch": record.branch, "sealed": true})),
        );
        Ok(Opening {
            record,
            stream,
            conflict: None,
            cut: true,
            worktree_reuse: None,
        })
    })();
    if result.is_err() {
        std::fs::remove_dir_all(&run_root)
            .map_err(error::at("remove failed sealed run at", &run_root))?;
    }
    result
}

pub(crate) fn refuse_unreleased(record: &Record) -> Result<()> {
    if record.sealing.root().is_some() && !record.sealing.is_released() {
        return Err(error::invalid(
            "not-released: release the sealed session before exporting it",
        ));
    }
    Ok(())
}

/// The commits a sealed session's branch holds that shared space did not already have.
fn own_commits(record: &Record) -> Result<Vec<git::ObjectId>> {
    let integrated = integrated_base(&record.clone, &record.base);
    let shared: Vec<&str> = record
        .sealing
        .base()
        .into_iter()
        .chain([integrated.as_str(), SHARED_START])
        .filter(|revision| git::tip(&record.clone, revision).is_some())
        .collect();
    listed(
        &record.clone,
        &format!("refs/heads/{}", record.branch),
        &shared,
    )
}

fn listed(repo: &Path, tip: &str, not: &[&str]) -> Result<Vec<git::ObjectId>> {
    git::commits_with_parents(repo, tip, not)?
        .into_iter()
        .map(|(commit, _)| {
            git::ObjectId::parse(&commit)
                .ok_or_else(|| error::invalid("git listed an incomplete commit object ID"))
        })
        .collect()
}

/// Refuse where the session holding this branch now is sealed and unreleased. A closed
/// attempt, or one a retry superseded, holds nothing: [`refuse_unreleased_commits`]
/// judges those by their commits.
pub(crate) fn refuse_unreleased_holder(
    records: &[Record],
    identity: &str,
    branch: &str,
) -> Result<()> {
    records
        .iter()
        .filter(|record| {
            record.identity == identity
                && *record.branch == *branch
                && record.state == Lifecycle::Open
                && record.retried_by.is_none()
        })
        .try_for_each(refuse_unreleased)
}

/// Refuse where pushing `head` out of `from` would carry an unreleased sealed session's
/// commits, whichever branch that session is on.
///
/// An attempt whose commits nothing recorded is judged only on its own branch, and by
/// elimination: it is refused unless everything the push carries is a released commit
/// or was shared when a session opened. On another branch it is passed over, since
/// refusing there would let one old record hold up every branch of the repository.
pub(crate) fn refuse_unreleased_commits(
    records: &[Record],
    identity: &str,
    branch: &str,
    from: &Path,
    base: &str,
    head: &git::ObjectId,
) -> Result<()> {
    let (released, unreleased): (Vec<&Record>, Vec<&Record>) = records
        .iter()
        .filter(|record| record.identity == identity && record.sealing.root().is_some())
        .partition(|record| record.sealing.is_released());
    if unreleased.is_empty() {
        return Ok(());
    }
    let released_commits: HashSet<&git::ObjectId> = released
        .iter()
        .filter_map(|record| record.sealing.released_commit())
        .collect();
    let carried_beyond = |shared: &[&str]| -> Result<HashSet<git::ObjectId>> {
        let shared: Vec<&str> = shared
            .iter()
            .copied()
            .filter(|revision| git::tip(from, revision).is_some())
            .collect();
        Ok(listed(from, head.as_str(), &shared)?
            .into_iter()
            .filter(|commit| !released_commits.contains(commit))
            .collect())
    };
    let origin_base = format!("origin/{base}");
    let carried = carried_beyond(&[&origin_base])?;
    if carried.is_empty() {
        return Ok(());
    }
    for record in unreleased {
        let commits = match record.sealing.closed_commits() {
            Some(commits) => Some(commits.to_vec()),
            // A clone that is gone or unreadable is an attempt with nothing recorded.
            None => own_commits(record).ok(),
        };
        let carries = match commits {
            Some(commits) => commits.iter().any(|commit| carried.contains(commit)),
            None if *record.branch == *branch => {
                let shared: Vec<&str> = released
                    .iter()
                    .copied()
                    .chain([record])
                    .filter_map(|opened| opened.sealing.base())
                    .chain([origin_base.as_str()])
                    .collect();
                !carried_beyond(&shared)?.is_empty()
            }
            None => false,
        };
        if carries {
            refuse_unreleased(record)?;
        }
    }
    Ok(())
}

fn require_sealed(record: &Record) -> Result<&str> {
    if record.state != Lifecycle::Open {
        return Err(error::invalid("sealed session is closed"));
    }
    record
        .sealing
        .base()
        .ok_or_else(|| error::invalid("session is shared; sealed placement is required"))
}

fn commit_work(record: &Record) -> Result<()> {
    crate::vcs::refuse_unfinished_merge(
        &record.worktree,
        &record.branch,
        "resolve the merge before preparing the sealed session",
    )?;
    if git::checked_out_branch(&record.worktree)? != *record.branch {
        return Err(error::invalid(
            "sealed worktree must be on its session branch",
        ));
    }
    if git::is_dirty(&record.worktree)? {
        crate::vcs::stage_preservable(&record.worktree)?;
        let trailers = provenance::configured()?;
        let message = provenance::incomplete_message("sealed session work", None, &trailers);
        git::commit(&record.worktree, &message)?;
    }
    Ok(())
}

pub(crate) fn prepare_release(token: &SessionToken) -> Result<crate::Candidate> {
    let record = load(&token.0)?;
    let _guard = lock::exclusive(&record.lease())?;
    let record = load(&token.0)?;
    let base = require_sealed(&record)?.to_owned();
    commit_work(&record)?;
    let tree = git::checked(&["rev-parse", "HEAD^{tree}"], Some(&record.worktree))?
        .stdout
        .trim()
        .to_owned();
    Ok(crate::Candidate { tree, base })
}

pub(crate) fn release_session(
    token: &SessionToken,
    tree: &str,
    message: &crate::ReleaseMessage,
) -> Result<crate::Released> {
    let record = load(&token.0)?;
    let _guard = lock::exclusive(&record.lease())?;
    let record = load(&token.0)?;
    let base = require_sealed(&record)?;
    if record.sealing.is_released() {
        return Err(error::invalid("sealed session is already released"));
    }
    if message.subject.trim().is_empty()
        || message.subject.contains(['\n', '\r', '\0'])
        || message
            .body
            .as_deref()
            .is_some_and(|body| body.contains('\0'))
    {
        return Err(error::invalid(
            "release subject must be one nonempty line and message must contain no NUL",
        ));
    }
    commit_work(&record)?;
    let actual = git::checked(&["rev-parse", "HEAD^{tree}"], Some(&record.worktree))?
        .stdout
        .trim()
        .to_owned();
    if actual != tree {
        return Err(error::invalid(
            "candidate-changed: prepare and screen the current candidate before releasing",
        ));
    }
    let full_message = match &message.body {
        Some(body) if !body.is_empty() => format!("{}\n\n{body}", message.subject),
        _ => message.subject.clone(),
    };
    let commit = git::checked(
        &["commit-tree", &actual, "-p", base, "-m", &full_message],
        Some(&record.worktree),
    )?
    .stdout
    .trim()
    .to_owned();
    // Bundle traversal starts at only the new commit. Fetch negotiation against the
    // domain clone could otherwise send extra objects from its intermediate history.
    let export_ref = "refs/onevcs/sealed-release";
    git::update_ref(&record.clone, export_ref, &commit)?;
    let bundle = record.run_root.join("release.bundle");
    git::checked(
        &[
            "-c",
            "pack.window=0",
            "bundle",
            "create",
            &git::git_path(&bundle).to_string_lossy(),
            export_ref,
            &format!("^{base}"),
        ],
        Some(&record.clone),
    )?;
    let _lent = lend(&record.execution_checkout)?;
    git::checked(
        &[
            "fetch",
            "--no-tags",
            &git::git_path(&bundle).to_string_lossy(),
            &format!("{export_ref}:refs/heads/{}", record.branch),
        ],
        Some(&record.execution_checkout),
    )?;
    git::checked(&["reset", "--hard", &commit], Some(&record.worktree))?;
    let root = record
        .sealing
        .root()
        .ok_or_else(|| error::invalid("session is shared"))?
        .to_owned();
    let base = git::ObjectId::parse(base)
        .ok_or_else(|| error::invalid("sealed base is not a complete object ID"))?;
    let released = git::ObjectId::parse(&commit)
        .ok_or_else(|| error::invalid("release commit is not a complete object ID"))?;
    update(&token.0, |stored| {
        stored.sealing = Sealing::Released {
            root,
            base,
            commit: released,
        }
    })?;
    Ok(crate::Released {
        branch: record.branch.to_string(),
        commit,
        tree: actual,
    })
}

pub(crate) fn close(record: &Record) -> Result<Record> {
    let _guard = lock::exclusive(&record.lease())?;
    let record = &load(&record.token)?;
    if record.state == Lifecycle::Closed && !record.run_root.exists() {
        return Ok(record.clone());
    }
    let occupants = occupants(record);
    if !occupants.is_empty() {
        return Err(occupied(record, &occupants));
    }
    let mut stream = Stream::open(&record.token)?;
    let mut bundled = None;
    if !record.sealing.is_released() {
        commit_work(record)?;
        let root = record
            .sealing
            .root()
            .ok_or_else(|| error::invalid("sealed session has no root"))?;
        let bundles = root.join("onevcs/bundles");
        home::ensure_dir(&bundles)?;
        let flattened = record.branch.replace('/', "-");
        let path = bundles.join(format!("{flattened}.bundle"));
        git::checked(
            &[
                "bundle",
                "create",
                &git::git_path(&path).to_string_lossy(),
                &format!("refs/heads/{}", record.branch),
            ],
            Some(&record.clone),
        )?;
        bundled = Some(Bundle {
            commits: Some(own_commits(record)?),
            path,
        });
    } else if record.worktree.is_dir() {
        let handed = preserve_and_hand_back(record, &mut stream)?;
        if !handed.copied {
            return Err(error::invalid(
                "execution checkout refused the released branch; sealed run retained",
            ));
        }
    }
    std::fs::remove_dir_all(&record.run_root)
        .map_err(error::at("remove sealed run at", &record.run_root))?;
    stream.emit(
        EventKind::SessionClosed,
        object(json!({
            "token": record.token,
            "sealed_bundle": bundled.as_ref().map(|bundle| &bundle.path),
        })),
    );
    update(&record.token, |stored| {
        stored.state = Lifecycle::Closed;
        if let Sealing::Unreleased { bundle, .. } = &mut stored.sealing {
            *bundle = bundled;
        }
    })
}
