//! A stack base: a branch cut from a root that carries a merge of several parent
//! branches, assembled, advanced and pushed by `onevcs stack-base` with no change
//! request.
//!
//! Every journey drives the compiled binary the way an engine will, over **a real bare
//! origin and real clones**: the parents are real branches pushed to it, every merge is
//! real git, and where a branch stands is read off the origin itself rather than out of
//! any clone. What the verb promises is mostly about history — one merge commit per
//! parent in the declared order, every push forward-only, a dropped parent's merge still
//! there — so the assertions walk the origin's own commits.
//!
//! Several of them assert an *absence* — no change request, no `pre-push` hook, no push
//! at all — and each such journey first makes the thing it says did not happen
//! observable: the program answering as `gh` records every call it is asked for, the
//! hook records each run, and an origin that refuses every ref turns a push that should
//! not have happened into a failure.

// llmlint: ignore-file[e2e_not_mocked] the remote host's own decisioning is the one
// boundary an offline, credential-free gate cannot drive, and `world.rs` installs the
// program that answers it as `gh` — here so a journey can show a stack base never asks a
// host to open a change request, and so the public-boundary journey has a destination
// the host calls public. Nothing else is substituted: the origins are real bare
// repositories, the checkouts real clones, and every merge and push real git.

#![cfg(unix)]

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::boundary::Boundary;
use crate::host::REVIEWED;
use crate::registry::configure_rules;
use crate::support::{documented_default_prefix, documented_report_version, documented_trailer};
use crate::world::World;

/// The stack base every journey assembles.
const BRANCH: &str = "stack-base/plan/node";

/// A registered hosted repository whose origin parents are pushed to, under the rules
/// file a journey names.
struct Stack {
    world: World,
    origin: PathBuf,
    checkout: PathBuf,
    /// A second clone of the origin, which is how somebody else moves a branch.
    elsewhere: PathBuf,
}

impl Stack {
    /// A hosted repository whose rules publish through a change request, so a stack
    /// base that opened one would have a host to open it on.
    fn new() -> Self {
        Self::with_rules(&format!("version: 3\nrules: []\ndefault: {REVIEWED}\n"))
    }

    /// The same, writing its provenance trailers under `prefix`.
    fn with_prefix(prefix: &str) -> Self {
        Self::with_rules(&format!(
            "version: 3\ntrailer_prefix: {prefix}\nrules: []\ndefault: {REVIEWED}\n"
        ))
    }

    fn with_rules(rules: &str) -> Self {
        let world = World::new();
        let origin = world.bare_origin("stacked");
        let checkout = world.clone_of(&origin, "stacked");
        world
            .onevcs()
            .args([
                "register",
                &checkout.to_string_lossy(),
                "--origin",
                "https://github.com/acme-corp/stacked.git",
            ])
            .assert()
            .success();
        configure_rules(&world, rules);
        world.install_fake_host(&origin);
        let elsewhere = world.clone_of(&origin, "elsewhere");
        Self {
            world,
            origin,
            checkout,
            elsewhere,
        }
    }

    /// Push a parent branch cut from the origin's root, carrying one file.
    fn parent(&self, branch: &str, file: &str, contents: &str) -> String {
        let world = &self.world;
        world.git(&self.elsewhere, &["fetch", "-q", "origin"]);
        world.git(
            &self.elsewhere,
            &["checkout", "-q", "-B", branch, "origin/main"],
        );
        world.commit_file(&self.elsewhere, file, contents, &format!("feat: {branch}"));
        world.git(&self.elsewhere, &["push", "-q", "origin", branch]);
        world.git(
            &self.elsewhere,
            &["checkout", "-q", "--detach", "origin/main"],
        );
        self.tip(branch).expect("the parent is on the origin")
    }

    /// Move a branch already on the origin on by one commit, as review feedback does.
    fn advance(&self, branch: &str, file: &str, contents: &str) -> String {
        let world = &self.world;
        world.git(&self.elsewhere, &["fetch", "-q", "origin"]);
        world.git(
            &self.elsewhere,
            &["checkout", "-q", "-B", branch, &format!("origin/{branch}")],
        );
        world.commit_file(
            &self.elsewhere,
            file,
            contents,
            &format!("fix: rework {branch}"),
        );
        world.git(&self.elsewhere, &["push", "-q", "origin", branch]);
        world.git(
            &self.elsewhere,
            &["checkout", "-q", "--detach", "origin/main"],
        );
        self.tip(branch).expect("the branch is on the origin")
    }

    /// Where the origin has `branch`, or nothing where it has no such branch.
    fn tip(&self, branch: &str) -> Option<String> {
        tip_on(&self.world, &self.origin, branch)
    }

    /// `onevcs stack-base` over `parents`, with `extra` arguments.
    fn assemble(&self, parents: &[&str], extra: &[&str]) -> std::process::Output {
        assemble(&self.world, "stacked", parents, extra)
    }

    /// The same, answering as JSON, expecting `code`.
    fn assembled(&self, parents: &[&str], code: i32) -> Value {
        let output = self.assemble(parents, &["--json"]);
        assert_eq!(
            output.status.code(),
            Some(code),
            "stack-base over {parents:?}:\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).expect("`stack-base --json` prints one object")
    }

    /// What one commit of the origin is: its parents and its whole message.
    fn commit(&self, sha: &str) -> (Vec<String>, String) {
        commit_on(&self.world, &self.origin, sha)
    }

    /// Whether `ancestor` is in `descendant`'s history on the origin.
    fn carries(&self, descendant: &str, ancestor: &str) -> bool {
        carries(&self.world, &self.origin, descendant, ancestor)
    }
}

/// `onevcs stack-base REPO --branch BRANCH --root main --parent …`, as an engine runs it.
fn assemble(world: &World, repo: &str, parents: &[&str], extra: &[&str]) -> std::process::Output {
    let mut command = world.onevcs();
    command.args(["stack-base", repo, "--branch", BRANCH, "--root", "main"]);
    for parent in parents {
        command.args(["--parent", parent]);
    }
    command.args(extra).output().expect("the binary runs")
}

fn tip_on(world: &World, origin: &Path, branch: &str) -> Option<String> {
    let tip = world.git(
        origin,
        &[
            "for-each-ref",
            "--format=%(objectname)",
            &format!("refs/heads/{branch}"),
        ],
    );
    (!tip.is_empty()).then_some(tip)
}

fn commit_on(world: &World, repo: &Path, sha: &str) -> (Vec<String>, String) {
    let parents = world.git(repo, &["show", "-s", "--format=%P", sha]);
    let message = world.git(repo, &["show", "-s", "--format=%B", sha]);
    (
        parents.split_whitespace().map(str::to_owned).collect(),
        message,
    )
}

fn carries(world: &World, repo: &Path, descendant: &str, ancestor: &str) -> bool {
    world
        .git_raw(repo, &["merge-base", "--is-ancestor", ancestor, descendant])
        .status
        .success()
}

/// The `Stack-Base` trailer the contract documents, for a merge of `parent` at `sha`.
fn trailer(prefix: &str, parent: &str, sha: &str) -> String {
    documented_trailer("Stack-Base", prefix)
        .replace("<parent>", parent)
        .replace("<sha>", sha)
}

/// Every `stack-base-assembled` event this host recorded, oldest first, read through
/// `onevcs events` over every stream there is.
fn assemblies(world: &World) -> Vec<Value> {
    // llmlint: ignore-block[tests_mirror_real_usage] no verb lists a host's streams, and an
    // assembly that answers without a conflict, or fails, hands back no session token
    // — yet what these journeys assert is that a failed call wrote *no* event on any
    // stream. Listing the directory only enumerates the tokens; every event is still
    // read through the real `onevcs events`.
    let Ok(streams) = std::fs::read_dir(world.home().join("streams")) else {
        return Vec::new();
    };
    let mut events: Vec<Value> = streams
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().to_string_lossy().into_owned();
            name.strip_suffix(".ndjson").map(str::to_owned)
        })
        .flat_map(|token| world.events_of(&token, "stack-base-assembled"))
        .collect();
    events.sort_by(|a, b| a["ts"].as_str().cmp(&b["ts"].as_str()));
    events
    // llmlint: ignore-end[tests_mirror_real_usage]
}

/// The `{branch, head}` objects a request's parents travel as.
fn parents_of(named: &[(&str, &str)]) -> Value {
    Value::Array(
        named
            .iter()
            .map(|(branch, head)| serde_json::json!({"branch": branch, "head": head}))
            .collect(),
    )
}

#[test]
fn a_first_call_creates_the_base_a_second_advances_it_and_a_third_pushes_nothing() {
    let stack = Stack::new();
    let world = &stack.world;
    let prefix = documented_default_prefix();
    let a = stack.parent("feature/a", "a.txt", "a\n");
    let c = stack.parent("feature/c", "c.txt", "c\n");
    let root = stack.tip("main").expect("the root");
    assert_eq!(stack.tip(BRANCH), None, "the premise: no stack base yet");

    // Created: cut from the root, one merge commit per parent in the declared order,
    // and pushed as a new ref.
    let created = stack.assembled(&["feature/a", "feature/c"], 0);
    assert_eq!(created["outcome"]["kind"], "created", "{created}");
    let first = stack.tip(BRANCH).expect("the stack base is on the origin");
    assert_eq!(created["head"], first.as_str());
    assert_eq!(created["branch"], BRANCH);
    assert_eq!(
        created["parents"],
        parents_of(&[("feature/a", &a), ("feature/c", &c)])
    );
    let (tip_parents, tip_message) = stack.commit(&first);
    let [merged_a, c_head] = tip_parents.as_slice() else {
        panic!("the tip merges the last parent: {tip_parents:?}");
    };
    assert_eq!(c_head, &c, "the last merge brings in the second parent");
    assert!(
        tip_message.contains(&trailer(&prefix, "feature/c", &c)),
        "{tip_message}"
    );
    let (below, below_message) = stack.commit(merged_a);
    assert_eq!(
        below,
        vec![root.clone(), a.clone()],
        "the first merge is of the first parent, onto the root itself"
    );
    assert!(
        below_message.contains(&trailer(&prefix, "feature/a", &a)),
        "{below_message}"
    );

    // Advanced: the parent gained a commit, so it is merged and pushed forward-only.
    let a2 = stack.advance("feature/a", "a.txt", "a, reworked\n");
    let advanced = stack.assembled(&["feature/a", "feature/c"], 0);
    assert_eq!(advanced["outcome"]["kind"], "advanced", "{advanced}");
    let second = stack.tip(BRANCH).expect("the stack base");
    assert_eq!(advanced["head"], second.as_str());
    assert!(
        stack.carries(&second, &first),
        "the push is forward-only: the previous head is an ancestor of the new one"
    );
    let (parents, message) = stack.commit(&second);
    assert_eq!(parents, vec![first.clone(), a2.clone()]);
    assert!(
        message.contains(&trailer(&prefix, "feature/a", &a2)),
        "{message}"
    );

    // Unchanged: nothing new. The origin now refuses every ref it is offered, so a call
    // that pushed would come back as a refusal rather than as an answer.
    world.install_pre_receive(&stack.origin, "exit 1");
    let unchanged = stack.assembled(&["feature/a", "feature/c"], 0);
    assert_eq!(unchanged["outcome"]["kind"], "unchanged", "{unchanged}");
    assert_eq!(unchanged["head"], second.as_str());
    assert_eq!(stack.tip(BRANCH).as_deref(), Some(second.as_str()));

    // No call opened a change request, though the policy would have opened one for a
    // publication — and the host is one this world records every call to.
    let calls = world.host_calls();
    assert!(
        !calls.iter().any(|call| call.contains("pr create")),
        "a stack base opens no change request: {calls:#?}"
    );

    // One event per call, at integrate, carrying what each answered.
    let recorded = assemblies(world);
    let outcomes: Vec<&str> = recorded
        .iter()
        .map(|event| event["payload"]["outcome"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(outcomes, ["created", "advanced", "unchanged"]);
    for (event, head) in recorded.iter().zip([&first, &second, &second]) {
        assert_eq!(event["phase"], "integrate", "{event}");
        let payload = &event["payload"];
        assert_eq!(payload["branch"], BRANCH);
        assert_eq!(payload["root"], "main");
        assert_eq!(payload["head"], head.as_str());
        let mut keys: Vec<&String> = payload
            .as_object()
            .expect("a payload is an object")
            .keys()
            .collect();
        keys.sort();
        assert_eq!(keys, ["branch", "head", "outcome", "parents", "root"]);
    }
    assert_eq!(
        recorded[1]["payload"]["parents"],
        parents_of(&[("feature/a", &a2), ("feature/c", &c)])
    );

    // The human rendering names the outcome too.
    let output = stack.assemble(&["feature/a", "feature/c"], &[]);
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).starts_with("unchanged: stack base"));
}

#[test]
fn a_conflict_is_left_in_a_session_and_the_same_request_finishes_the_base_once_it_is_committed() {
    let stack = Stack::new();
    let world = &stack.world;
    let prefix = documented_default_prefix();
    let one = stack.parent("feature/one", "shared.txt", "one\n");
    let two = stack.parent("feature/two", "shared.txt", "two\n");
    let three = stack.parent("feature/three", "three.txt", "three\n");
    let parents = ["feature/one", "feature/two", "feature/three"];

    let output = stack.assemble(&parents, &["--json", "--label", "run=r1"]);
    assert_eq!(
        output.status.code(),
        Some(3),
        "a conflict exits 3: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let conflicted: Value = serde_json::from_slice(&output.stdout).expect("one JSON object");
    let outcome = &conflicted["outcome"];
    assert_eq!(outcome["kind"], "conflicted", "{conflicted}");
    let token = outcome["session"].as_str().expect("the session").to_owned();
    let records = world.events_of(&token, "stack-base-assembled");
    assert_eq!(
        records.last().expect("conflicted assembly record")["labels"]["significance"],
        "blocker"
    );
    assert_eq!(
        outcome["conflict"]["paths"],
        serde_json::json!(["shared.txt"])
    );
    assert_eq!(outcome["conflict"]["base_commit"], two.as_str());
    assert_eq!(stack.tip(BRANCH), None, "nothing was pushed");

    // The session is open on the branch with the merge of the second parent in
    // progress, before the third is merged — and it carries the labels asked for.
    let opened = world.events_of(&token, "session-opened");
    let worktree = PathBuf::from(
        opened[0]["payload"]["worktree"]
            .as_str()
            .expect("the session's worktree"),
    );
    assert_eq!(world.git(&worktree, &["rev-parse", "MERGE_HEAD"]), two);
    assert_eq!(
        world.git(&worktree, &["rev-parse", "--abbrev-ref", "HEAD"]),
        BRANCH
    );
    assert!(!carries(world, &worktree, "HEAD", &three));
    let holders = world
        .onevcs()
        .args([
            "session", "holders", "stacked", "--label", "run=r1", "--json",
        ])
        .output()
        .expect("the binary runs");
    assert!(
        String::from_utf8_lossy(&holders.stdout).contains(&token),
        "{}",
        String::from_utf8_lossy(&holders.stdout)
    );

    // Asked again before anybody resolves it, the same request resumes that session and
    // answers the same conflict — here as a person reads it, naming the session and
    // where to resolve it.
    let again = stack.assemble(&parents, &[]);
    assert_eq!(again.status.code(), Some(3));
    let stdout = String::from_utf8_lossy(&again.stdout);
    assert!(
        stdout.starts_with("conflicted: stack base") && stdout.contains(&token),
        "{stdout}"
    );
    let stderr = String::from_utf8_lossy(&again.stderr);
    assert!(
        stderr.contains(&format!("resolve the conflict in {}", worktree.display())),
        "{stderr}"
    );

    // Staged and not committed is still a merge in progress: refused as a sync conflict
    // naming the commit that concludes it, and the session keeps the resolution.
    std::fs::write(worktree.join("shared.txt"), "one and two\n").expect("a resolution");
    world.git(&worktree, &["add", "-A"]);
    let staged = stack.assemble(&parents, &[]);
    assert_eq!(staged.status.code(), Some(3));
    let stderr = String::from_utf8_lossy(&staged.stderr);
    assert!(stderr.contains("every conflict staged"), "{stderr}");
    assert!(stderr.contains("commit --no-edit"), "{stderr}");
    assert_eq!(world.git(&worktree, &["rev-parse", "MERGE_HEAD"]), two);
    assert_eq!(stack.tip(BRANCH), None, "nothing was pushed");

    // The worker commits, as `git` concludes a merge.
    world.git(&worktree, &["commit", "-q", "--no-edit"]);

    let advanced = stack.assembled(&parents, 0);
    assert_eq!(advanced["outcome"]["kind"], "advanced", "{advanced}");
    let records = world.events_of(&token, "stack-base-assembled");
    assert_eq!(
        records.last().expect("resolved assembly record")["labels"]["significance"],
        "progress"
    );

    let head = stack.tip(BRANCH).expect("the stack base is on the origin");
    assert_eq!(advanced["head"], head.as_str());
    for parent in [&one, &two, &three] {
        assert!(stack.carries(&head, parent), "the base carries {parent}");
    }
    let (tip_parents, _) = stack.commit(&head);
    assert_eq!(tip_parents[1], three, "the third parent is merged last");
    let (_, resolved) = stack.commit(&tip_parents[0]);
    assert!(
        resolved.contains(&trailer(&prefix, "feature/two", &two)),
        "the merge the worker concluded keeps the trailer it was begun with: {resolved}"
    );

    // Both answers are recorded on the one session's stream: the request resumed it.
    let recorded: Vec<String> = world
        .events_of(&token, "stack-base-assembled")
        .iter()
        .map(|event| {
            event["payload"]["outcome"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        })
        .collect();
    assert_eq!(recorded, ["conflicted", "conflicted", "advanced"]);
}

#[test]
fn a_request_no_assembly_could_honour_is_refused_with_nothing_opened_or_pushed() {
    let stack = Stack::new();
    let world = &stack.world;
    stack.parent("feature/a", "a.txt", "a\n");
    stack.parent("feature/c", "c.txt", "c\n");
    let refusals: [(&str, &str, &[&str], &str); 8] = [
        (
            "feature/base",
            "main",
            &["feature/a", "feature/c"],
            "is not in the stack-base namespace",
        ),
        (
            BRANCH,
            "main",
            &["feature/a", "feature/nowhere"],
            "parent \"feature/nowhere\" is not a branch on the origin",
        ),
        (
            BRANCH,
            "trunk",
            &["feature/a", "feature/c"],
            "root \"trunk\" is not a branch on the origin",
        ),
        (
            "stack-base/..bad",
            "main",
            &["feature/a", "feature/c"],
            "is not a valid branch name",
        ),
        (
            BRANCH,
            "main",
            &["feature/a", BRANCH],
            "is also named as its own root or parent",
        ),
        (
            BRANCH,
            BRANCH,
            &["feature/a", "feature/c"],
            "is also named as its own root or parent",
        ),
        (
            BRANCH,
            "main",
            &["main", "feature/a"],
            "named as both the root and a parent",
        ),
        (
            BRANCH,
            "main",
            &["feature/a", "feature/a"],
            "is named twice",
        ),
    ];
    let before = world.git(&stack.origin, &["for-each-ref"]);
    for (branch, root, parents, says) in refusals {
        let mut command = world.onevcs();
        command.args(["stack-base", "stacked", "--branch", branch, "--root", root]);
        for parent in parents {
            command.args(["--parent", parent]);
        }
        let output = command.output().expect("the binary runs");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{says}: {stderr}");
        assert!(stderr.contains(says), "{says}: {stderr}");
        assert!(
            stderr.contains("nothing was assembled or pushed"),
            "{stderr}"
        );
    }
    assert_eq!(world.git(&stack.origin, &["for-each-ref"]), before);
    assert!(assemblies(world).is_empty(), "a refusal emits nothing");
    // llmlint: ignore-block[tests_mirror_real_usage] the claim is that no session was
    // ever opened, and the one verb that lists sessions, `session holders`, forgets a
    // record whose owner has exited and whose run root nothing is in — so its empty
    // answer could not tell a session opened and let go from none. A session's record
    // is its open's first write, so an empty directory proves none was ever written.
    let sessions = std::fs::read_dir(world.sessions_dir())
        .map(|entries| entries.count())
        .unwrap_or(0);
    assert_eq!(sessions, 0, "a refused request opens no session");
    // llmlint: ignore-end[tests_mirror_real_usage]
}

#[test]
fn a_push_the_origin_declines_fails_and_leaves_the_branch_where_it_was() {
    let stack = Stack::new();
    let world = &stack.world;
    stack.parent("feature/a", "a.txt", "a\n");
    stack.parent("feature/c", "c.txt", "c\n");
    stack.assembled(&["feature/a", "feature/c"], 0);
    let first = stack.tip(BRANCH).expect("the stack base");
    let recorded = assemblies(world).len();

    let a2 = stack.advance("feature/a", "a.txt", "a, reworked\n");
    world.install_pre_receive(&stack.origin, "exit 1");
    let output = stack.assemble(&["feature/a", "feature/c"], &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("declined stack base"), "{stderr}");
    assert!(stderr.contains("never force-pushed"), "{stderr}");
    assert_eq!(stack.tip(BRANCH).as_deref(), Some(first.as_str()));
    assert_eq!(
        assemblies(world).len(),
        recorded,
        "a failed call emits nothing"
    );
    // The merge that could not be pushed was not handed back as the branch.
    assert_eq!(
        world.git(
            &stack.checkout,
            &["rev-parse", &format!("refs/heads/{BRANCH}")]
        ),
        first
    );

    // Once the origin takes pushes again, the same request makes the same merge.
    std::fs::remove_file(stack.origin.join("hooks/pre-receive")).expect("the hook goes");
    let advanced = stack.assembled(&["feature/a", "feature/c"], 0);
    assert_eq!(advanced["outcome"]["kind"], "advanced", "{advanced}");
    let second = stack.tip(BRANCH).expect("the stack base");
    assert_eq!(stack.commit(&second).0, vec![first, a2]);
}

#[test]
fn the_roots_new_head_is_merged_first_and_a_dropped_parent_stays_in_the_history() {
    let stack = Stack::with_prefix("Acme-");
    let world = &stack.world;
    let a = stack.parent("feature/a", "a.txt", "a\n");
    stack.parent("feature/c", "c.txt", "c\n");
    stack.parent("feature/d", "d.txt", "d\n");
    let created = stack.assembled(&["feature/a", "feature/c", "feature/d"], 0);
    assert_eq!(created["outcome"]["kind"], "created");
    let first = stack.tip(BRANCH).expect("the stack base");
    // The merge of `feature/a`, under the configured prefix rather than the default.
    let merged_a = world.git(
        &stack.origin,
        &[
            "log",
            "--format=%H",
            "--grep",
            &trailer("Acme-", "feature/a", &a),
            "--fixed-strings",
            BRANCH,
        ],
    );
    assert_eq!(merged_a.lines().count(), 1, "one merge of feature/a");

    // `feature/a` lands as a squash onto the root, and `feature/c` is reworked.
    world.git(&stack.elsewhere, &["fetch", "-q", "origin"]);
    world.git(
        &stack.elsewhere,
        &["checkout", "-q", "-B", "main", "origin/main"],
    );
    world.commit_file(&stack.elsewhere, "a.txt", "a\n", "feat: feature/a (#1)");
    world.git(&stack.elsewhere, &["push", "-q", "origin", "main"]);
    world.git(
        &stack.elsewhere,
        &["checkout", "-q", "--detach", "origin/main"],
    );
    let root = stack.tip("main").expect("the root");
    let c2 = stack.advance("feature/c", "c.txt", "c, reworked\n");

    let advanced = stack.assembled(&["feature/c", "feature/d"], 0);
    assert_eq!(advanced["outcome"]["kind"], "advanced", "{advanced}");
    let second = stack.tip(BRANCH).expect("the stack base");
    assert!(stack.carries(&second, &first), "forward-only");
    // Newest first: the reworked parent, merged over the root's new head, merged over
    // the previous base.
    let (tip_parents, tip_message) = stack.commit(&second);
    assert_eq!(tip_parents[1], c2);
    assert!(tip_message.contains(&trailer("Acme-", "feature/c", &c2)));
    let (root_merge, root_message) = stack.commit(&tip_parents[0]);
    assert_eq!(root_merge, vec![first.clone(), root.clone()]);
    assert!(
        root_message.contains(&trailer("Acme-", "main", &root)),
        "the root's merge carries the trailer too: {root_message}"
    );
    // …and the dropped parent was neither merged again nor unmerged.
    assert!(stack.carries(&second, &merged_a));
    assert_eq!(
        world
            .git(
                &stack.origin,
                &[
                    "log",
                    "--format=%H",
                    "--grep",
                    "Stack-Base: feature/a@",
                    "--fixed-strings",
                    BRANCH,
                ],
            )
            .lines()
            .count(),
        1
    );

    let unchanged = stack.assembled(&["feature/c", "feature/d"], 0);
    assert_eq!(unchanged["outcome"]["kind"], "unchanged", "{unchanged}");
    assert_eq!(stack.tip(BRANCH).as_deref(), Some(second.as_str()));

    // One parent is no stack base: refused before anything is opened, merged or pushed,
    // and recorded nowhere.
    let before = world.git(&stack.origin, &["for-each-ref"]);
    let recorded = assemblies(world).len();
    let refused = stack.assemble(&["feature/d"], &[]);
    assert_eq!(refused.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(stderr.contains("at least two parents"), "{stderr}");
    assert!(
        stderr.contains("nothing was assembled or pushed"),
        "{stderr}"
    );
    assert_eq!(world.git(&stack.origin, &["for-each-ref"]), before);
    assert_eq!(assemblies(world).len(), recorded, "a refusal emits nothing");
}

#[test]
fn a_stack_base_push_never_runs_the_pre_push_hook() {
    let stack = Stack::new();
    let world = &stack.world;
    stack.parent("feature/a", "a.txt", "a\n");
    stack.parent("feature/c", "c.txt", "c\n");
    // The repository's merge path: a hook that records each run and refuses.
    let ran = world.path("pre-push-ran");
    world.install_pre_push(
        &stack.checkout,
        &format!("echo ran >> {}\nexit 1", ran.display()),
    );

    let created = stack.assembled(&["feature/a", "feature/c"], 0);
    assert_eq!(created["outcome"]["kind"], "created");
    stack.advance("feature/a", "a.txt", "a, reworked\n");
    let advanced = stack.assembled(&["feature/a", "feature/c"], 0);
    assert_eq!(advanced["outcome"]["kind"], "advanced");
    assert_eq!(
        stack.tip(BRANCH),
        advanced["head"].as_str().map(str::to_owned)
    );
    assert!(!ran.exists(), "neither push ran the pre-push hook");

    // …and it is a hook git does run on an ordinary push from this checkout.
    world.git(&stack.checkout, &["checkout", "-q", "-b", "ordinary"]);
    let pushed = world.git_raw(&stack.checkout, &["push", "-q", "origin", "ordinary"]);
    assert!(
        !pushed.status.success(),
        "the hook refuses an ordinary push"
    );
    assert!(ran.exists(), "and records that it ran");
}

/// A parent pushed while the assembly's fetch runs is merged at the head it was pushed
/// at, rather than failing the assembly.
///
/// On a host whose sessions push and fetch one checkout at once, a push from the
/// registered checkout moves its `origin/<parent>` itself, inside the window between
/// the fetch reading that ref and writing it — which failed `stack-base` with `cannot
/// lock ref ... is at <pushed> but expected <read>`. The push is put in that window
/// rather than raced for: a `reference-transaction` hook in the checkout pushes the
/// parent's next commit from the checkout once the fetch's prune of a branch origin
/// deleted has committed, which git does after reading every ref and before writing any.
#[test]
fn a_parent_pushed_during_the_assemblys_fetch_is_merged_at_its_pushed_head() {
    let stack = Stack::new();
    let world = &stack.world;
    let checkout = &stack.checkout;
    stack.parent("feature/a", "a.txt", "a\n");
    let c = stack.parent("feature/c", "c.txt", "c\n");
    // A branch the checkout tracks and origin then deletes, so the fetch prunes first.
    stack.parent("feature/gone", "gone.txt", "gone\n");
    world.git(checkout, &["fetch", "-q", "origin"]);
    world.git(
        &stack.elsewhere,
        &["push", "-q", "origin", "--delete", "feature/gone"],
    );
    // origin's `feature/a` moves on past what the checkout tracks, and the checkout
    // holds — on a local branch, its tracking ref untouched — the commit somebody in it
    // pushes next.
    let a2 = stack.advance("feature/a", "a.txt", "a, reworked\n");
    world.git(
        checkout,
        &["fetch", "-q", "--refmap=", "origin", "refs/heads/feature/a"],
    );
    world.git(checkout, &["checkout", "-q", "-b", "rework", "FETCH_HEAD"]);
    world.commit_file(
        checkout,
        "a.txt",
        "a, reworked again\n",
        "fix: rework a again",
    );
    let a3 = world.git(checkout, &["rev-parse", "HEAD"]);
    world.git(checkout, &["checkout", "-q", "main"]);
    assert_ne!(
        world.git(checkout, &["rev-parse", "refs/remotes/origin/feature/a"]),
        a2,
        "the premise: the fetch has origin/feature/a to update"
    );

    let pushed = world.path("pushed-during-the-fetch");
    world.install_hook(
        checkout,
        "reference-transaction",
        &format!(
            "[ \"$1\" = committed ] || exit 0\n\
             [ \"$(pwd -P)\" = {checkout:?} ] || exit 0\n\
             grep -q ' refs/remotes/origin/feature/gone$' || exit 0\n\
             mkdir {pushed:?} 2>/dev/null || exit 0\n\
             git push -q origin rework:feature/a\n",
            checkout = checkout.display().to_string(),
            pushed = pushed.display().to_string(),
        ),
    );

    let created = stack.assembled(&["feature/a", "feature/c"], 0);
    assert!(
        pushed.is_dir(),
        "the premise: the parent was pushed inside the assembly's fetch"
    );
    assert_eq!(created["outcome"]["kind"], "created", "{created}");
    assert_eq!(
        stack.tip("feature/a").as_deref(),
        Some(a3.as_str()),
        "the push landed"
    );
    assert_eq!(
        created["parents"],
        parents_of(&[("feature/a", &a3), ("feature/c", &c)]),
        "the parent is merged at the head pushed during the fetch"
    );
    let head = stack.tip(BRANCH).expect("the stack base is on the origin");
    assert_eq!(created["head"], head.as_str());
    assert!(stack.carries(&head, &a3) && stack.carries(&head, &c));
}

#[test]
fn a_stack_base_the_public_boundary_refuses_is_not_pushed_and_neutral_parents_are() {
    let host = Boundary::with_private(&[]);
    let world = &host.world;
    let elsewhere = world.clone_of(&host.origin, "elsewhere");
    let push = |branch: &str, file: &str, contents: &str| {
        world.git(&elsewhere, &["checkout", "-q", "-B", branch, "origin/main"]);
        world.commit_file(&elsewhere, file, contents, "docs: add an example");
        world.git(&elsewhere, &["push", "-q", "origin", branch]);
    };
    push("feature/term", "a.md", "from quietharbor\n");
    push("feature/plain", "b.md", "a generic example\n");
    push("feature/other", "c.md", "another generic example\n");

    let before = host.origin_refs();
    let recorded = assemblies(world).len();
    let refused = assemble(world, "openwidget", &["feature/term", "feature/plain"], &[]);
    host.refused(&refused, "an added line", &before, "stack-base");
    assert_eq!(assemblies(world).len(), recorded, "a refusal emits nothing");

    let published = assemble(
        world,
        "openwidget",
        &["feature/plain", "feature/other"],
        &[],
    );
    host.published(&published, &before, "a stack base of neutral parents");
    // The refused call left nothing behind for this one to continue: the branch it
    // merged and could not push was put back, so this is still the base's creation and
    // it carries nothing of the parent the boundary turned down.
    assert!(
        String::from_utf8_lossy(&published.stdout).starts_with("created: stack base"),
        "{}",
        String::from_utf8_lossy(&published.stdout)
    );
    let head = tip_on(world, &host.origin, BRANCH).expect("the stack base is on the origin");
    let term = tip_on(world, &host.origin, "feature/term").expect("the refused parent");
    assert!(!carries(world, &host.origin, &head, &term));
}

#[test]
// llmlint: ignore[expensive_tests_stay_behind_their_own_edge] the regression is the stack base push's own, beside every other stack-base journey, and it reads `stack_base.rs`, `git.rs` and the boundary together, so an edge of its own would be no narrower than this tier's; it is one assembly of about a second.
fn a_commit_made_as_the_stack_base_push_starts_never_reaches_the_origin() {
    // Neutral parents, and a commit naming a private repository made on the stack base
    // as its push starts. The origin takes exactly the commit that was screened.
    let host = Boundary::with_private(&[]);
    let world = &host.world;
    let elsewhere = world.clone_of(&host.origin, "elsewhere");
    for (branch, file) in [("feature/plain", "b.md"), ("feature/other", "c.md")] {
        world.git(&elsewhere, &["checkout", "-q", "-B", branch, "origin/main"]);
        world.commit_file(
            &elsewhere,
            file,
            "a generic example\n",
            "docs: add an example",
        );
        world.git(&elsewhere, &["push", "-q", "origin", branch]);
    }
    let racing = crate::racing::RacingCommit::new(
        world,
        BRANCH,
        "raced.md",
        "ported from hiddenco/quietharbor\n",
    );
    let mut command = world.onevcs();
    command.args([
        "stack-base",
        "openwidget",
        "--branch",
        BRANCH,
        "--root",
        "main",
        "--parent",
        "feature/plain",
        "--parent",
        "feature/other",
        "--json",
    ]);
    racing.around(&mut command);
    let output = command.output().expect("the binary runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let raced = racing.raced();
    let answered: Value = serde_json::from_slice(&output.stdout).expect("one object");
    let head = tip_on(world, &host.origin, BRANCH).expect("the stack base is on the origin");
    assert_eq!(
        answered["head"],
        head.as_str(),
        "the answer names what was uploaded"
    );
    assert_ne!(head, raced, "the raced commit is not what the origin took");
    assert!(
        !crate::racing::origin_has(world, &host.origin, &raced),
        "the commit no screen read was never uploaded"
    );
}

#[test]
fn a_host_that_never_saw_the_stack_base_advances_it_from_the_origin_alone() {
    let stack = Stack::new();
    stack.parent("feature/a", "a.txt", "a\n");
    stack.parent("feature/c", "c.txt", "c\n");
    stack.assembled(&["feature/a", "feature/c"], 0);
    let first = stack.tip(BRANCH).expect("the stack base");
    let c2 = stack.advance("feature/c", "c.txt", "c, reworked\n");

    // Another host: a state root of its own and a checkout cloned from the origin, which
    // has never had a session, a record or an event about the branch.
    let other = World::new();
    let checkout = other.clone_of(&stack.origin, "other-host");
    other
        .onevcs()
        .args(["register", &checkout.to_string_lossy()])
        .assert()
        .success();
    assert!(!other.home().join("streams").exists() || assemblies(&other).is_empty());

    let output = assemble(
        &other,
        &checkout.to_string_lossy(),
        &["feature/a", "feature/c"],
        &["--json"],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let advanced: Value = serde_json::from_slice(&output.stdout).expect("one JSON object");
    assert_eq!(advanced["outcome"]["kind"], "advanced", "{advanced}");
    let second = stack.tip(BRANCH).expect("the stack base");
    assert!(stack.carries(&second, &first), "forward-only");
    assert!(stack.carries(&second, &c2));
}

#[test]
fn recoverable_status_and_retirement_read_a_stack_base_as_one_and_offer_it_no_landing_verb() {
    let stack = Stack::with_prefix("Acme-");
    let world = &stack.world;
    let a = stack.parent("feature/a", "a.txt", "a\n");
    let c = stack.parent("feature/c", "c.txt", "c\n");
    stack.assembled(&["feature/a", "feature/c"], 0);
    let checkout = stack.checkout.to_string_lossy().into_owned();

    // The premise: the assembly's session handed the branch back to the checkout, where
    // nothing on the origin side of it names that commit — the shape `recoverable` lists
    // as unpublished work. And a plain branch of the same shape is listed, so the
    // report's silence about the stack base is a decision rather than a blind spot.
    assert!(!world
        .git(
            &stack.checkout,
            &["for-each-ref", &format!("refs/heads/{BRANCH}")]
        )
        .is_empty());
    assert!(world
        .git(
            &stack.checkout,
            &["for-each-ref", &format!("refs/remotes/origin/{BRANCH}")]
        )
        .is_empty());
    world.git(&stack.checkout, &["checkout", "-q", "-b", "feature/plain"]);
    world.commit_file(
        &stack.checkout,
        "plain.txt",
        "plain\n",
        "feat: a plain change",
    );
    world.git(&stack.checkout, &["checkout", "-q", "main"]);

    for extra in [&[][..], &["--all"][..]] {
        let assert = world
            .onevcs()
            .args(["recoverable", "--repo", &checkout, "--json"])
            .args(extra)
            .assert()
            .success();
        let rows: Vec<Value> =
            serde_json::from_slice(&assert.get_output().stdout).expect("one JSON array");
        let branches: Vec<&str> = rows
            .iter()
            .filter_map(|row| row["branch"]["branch"].as_str())
            .collect();
        assert!(branches.contains(&"feature/plain"), "{extra:?}: {rows:#?}");
        assert!(!branches.contains(&BRANCH), "{extra:?}: {rows:#?}");
    }

    // `status` names it a stack base, with its parents, and no landing verb.
    let assert = world
        .onevcs()
        .args(["status", BRANCH, "--json"])
        .assert()
        .success();
    let report: Value = serde_json::from_slice(&assert.get_output().stdout).expect("one object");
    assert_eq!(report["version"], documented_report_version());
    assert_eq!(
        report["branch"]["stack_base"]["parents"],
        parents_of(&[("feature/a", &a), ("feature/c", &c)])
    );
    assert!(report["next"].get("command").is_none(), "{report:#}");
    let because = report["next"]["because"].as_str().expect("a reason");
    assert!(because.contains("is a stack base"), "{because}");
    let human = world.onevcs().args(["status", BRANCH]).assert().success();
    let human = String::from_utf8_lossy(&human.get_output().stdout).into_owned();
    assert!(human.contains("stack base: merges feature/a@"), "{human}");
    for verb in ["publish-branch", "onevcs recover "] {
        assert!(!human.contains(verb), "{human}");
    }

    // The retirement pass keeps it for the work it holds beyond the root, and neither
    // offers it a landing verb nor lists it as superseded work awaiting a decision.
    let assert = world
        .onevcs()
        .args([
            "retire-finished",
            "--repo",
            &checkout,
            "--dry-run",
            "--json",
        ])
        .assert()
        .success();
    let pass: Value = serde_json::from_slice(&assert.get_output().stdout).expect("one object");
    let examined = pass["examined"].as_array().expect("every branch examined");
    let ours = examined
        .iter()
        .find(|entry| entry["branch"] == BRANCH)
        .unwrap_or_else(|| panic!("the pass examines the stack base: {pass:#}"));
    assert_eq!(ours["class"], "keep", "{ours:#}");
    assert_eq!(ours["reason"], "unmerged-unique-commits", "{ours:#}");
    let assert = world
        .onevcs()
        .args(["retire-finished", "--repo", &checkout, "--dry-run"])
        .assert()
        .success();
    let rendered = String::from_utf8_lossy(&assert.get_output().stdout).into_owned();
    for line in rendered.lines().filter(|line| line.contains(BRANCH)) {
        assert!(!line.contains("superseded"), "{line}");
        assert!(!line.contains("publish-branch"), "{line}");
        assert!(!line.contains("recover"), "{line}");
    }
}

/// `onevcs recoverable --repo CHECKOUT --json`, with `extra`.
fn recoverable_rows(world: &World, checkout: &str, extra: &[&str]) -> Vec<Value> {
    let assert = world
        .onevcs()
        .args(["recoverable", "--repo", checkout, "--json"])
        .args(extra)
        .assert()
        .success();
    serde_json::from_slice(&assert.get_output().stdout).expect("one JSON array")
}

/// `onevcs status REFERENCE --json`.
fn status_of(world: &World, reference: &str) -> Value {
    let assert = world
        .onevcs()
        .args(["status", reference, "--json"])
        .assert()
        .success();
    serde_json::from_slice(&assert.get_output().stdout).expect("one object")
}

#[test]
fn a_change_a_session_cut_on_a_stack_base_is_judged_against_it_by_recoverable_and_status() {
    let stack = Stack::new();
    let world = &stack.world;
    stack.parent("feature/a", "a.txt", "a\n");
    stack.parent("feature/c", "c.txt", "c\n");
    stack.assembled(&["feature/a", "feature/c"], 0);
    let checkout = stack.checkout.to_string_lossy().into_owned();
    let open = |branch: &str, base: &str| {
        let assert = world
            .onevcs()
            .args([
                "session", "open", "stacked", "--branch", branch, "--base", base,
            ])
            .assert()
            .success();
        let stdout = &assert.get_output().stdout;
        (
            crate::world::token_of(stdout),
            crate::world::worktree_of(stdout),
        )
    };

    // Two changes drafted on the stack base by real sessions, the way an engine drafts a
    // node depending on both parents. The child commits work of its own; the twin is cut
    // at the base's very head and commits nothing, so its head *is* the base's newest
    // `Stack-Base` merge. Beside them, the control: a session cut on the root that
    // commits nothing — a branch with no work beyond its base, by the root's rule.
    let (child, tree) = open("feature/child", BRANCH);
    world.commit_file(&tree, "child.txt", "child\n", "feat: the child");
    let (twin, twin_tree) = open("feature/twin", BRANCH);
    let (idle, _) = open("feature/idle", "main");
    assert_eq!(
        world.git(&twin_tree, &["rev-parse", "HEAD"]),
        stack.tip(BRANCH).expect("the stack base is on the origin"),
        "the twin shares the stack base's head"
    );

    let judged = |when: &str, ahead: u64| {
        // `recoverable`: the child is listed against the stack base its session
        // recorded, with the landing verb every unpublished branch gets; the twin, like
        // the idle control, holds nothing beyond its base and is in neither report; and
        // the stack base itself is never a row.
        for extra in [&[][..], &["--all"][..]] {
            let rows = recoverable_rows(world, &checkout, extra);
            let row = rows
                .iter()
                .find(|row| row["branch"]["branch"] == "feature/child")
                .unwrap_or_else(|| panic!("{when} {extra:?}: the child is listed: {rows:#?}"));
            assert_eq!(row["branch"]["base"], BRANCH, "{when} {extra:?}: {row:#}");
            assert_eq!(
                (&row["recover_command"][1], &row["recover_command"][2]),
                (
                    &Value::from("publish-branch"),
                    &Value::from("feature/child")
                ),
                "{when} {extra:?}: {row:#}"
            );
            for quiet in ["feature/twin", "feature/idle", BRANCH] {
                assert!(
                    rows.iter().all(|row| row["branch"]["branch"] != quiet),
                    "{when} {extra:?}: {quiet} is not listed: {rows:#?}"
                );
            }
        }

        // `status` measures the child against the same base: by its own commits ahead of
        // the stack base, not the parents' merges ahead of the root, and offered a landing.
        let report = status_of(world, "feature/child");
        assert_eq!(report["branch"]["base"], BRANCH, "{when}: {report:#}");
        assert_eq!(report["branch"]["ahead"], ahead, "{when}: {report:#}");
        assert_eq!(
            report["publication"]["state"], "unpublished",
            "{when}: {report:#}"
        );
        assert!(
            report["branch"].get("stack_base").is_none(),
            "{when}: {report:#}"
        );
        let command = report["next"]["command"].as_str().unwrap_or_default();
        assert!(
            command == format!("onevcs publish {child}")
                || command.starts_with("onevcs publish-branch feature/child "),
            "{when}: the child is offered a landing: {report:#}"
        );

        // …and the twin exactly as the idle control: no work beyond its base, the same
        // publication answer, and the same next step, naming its own branch and base.
        let report = status_of(world, "feature/twin");
        let control = status_of(world, "feature/idle");
        assert_eq!(report["branch"]["base"], BRANCH, "{when}: {report:#}");
        assert_eq!(control["branch"]["base"], "main", "{when}: {control:#}");
        assert_eq!(report["branch"]["ahead"], 0, "{when}: {report:#}");
        assert_eq!(control["branch"]["ahead"], 0, "{when}: {control:#}");
        assert_eq!(
            report["publication"]["state"], "nothing-to-publish",
            "{when}: {report:#}"
        );
        assert_eq!(report["publication"], control["publication"], "{when}");
        assert!(
            report["branch"].get("stack_base").is_none(),
            "{when}: {report:#}"
        );
        let expected: Value = serde_json::from_str(
            &serde_json::to_string(&control["next"])
                .expect("serializes")
                .replace("feature/idle", "feature/twin")
                .replace(&idle, &twin)
                .replace(" main ", &format!(" {BRANCH} ")),
        )
        .expect("still JSON");
        assert_eq!(report["next"], expected, "{when}");
    };
    judged("while each session is open", 1);

    // The sessions end without publishing, which hands each branch back to the
    // checkout; each is still judged against the base its session recorded.
    for token in [&child, &twin, &idle] {
        world
            .onevcs()
            .args(["session", "close", token])
            .assert()
            .success();
    }
    judged("once each session is closed", 1);

    // The stack base itself, at the twin's head, is still one.
    let report = status_of(world, BRANCH);
    assert!(report["branch"]["stack_base"].is_object(), "{report:#}");

    // The base advances after review, and the child merges it forward: it is still
    // ordinary work ahead of its stack base, and the twin, now behind it, still holds
    // nothing beyond it.
    stack.advance("feature/a", "a.txt", "a, reworked\n");
    stack.assembled(&["feature/a", "feature/c"], 0);
    world.git(&stack.checkout, &["fetch", "-q", "origin"]);
    world.git(&stack.checkout, &["checkout", "-q", "feature/child"]);
    world.git(
        &stack.checkout,
        &[
            "merge",
            "-q",
            "--no-ff",
            "--no-edit",
            &format!("origin/{BRANCH}"),
        ],
    );
    world.git(&stack.checkout, &["checkout", "-q", "main"]);
    // Its own commit and the merge.
    judged("after the child merged the advanced stack base forward", 2);
}

#[test]
fn the_landing_recoverable_offers_a_closed_child_opens_its_change_against_the_stack_base() {
    let stack = Stack::new();
    let world = &stack.world;
    stack.parent("feature/a", "a.txt", "a\n");
    stack.parent("feature/c", "c.txt", "c\n");
    stack.assembled(&["feature/a", "feature/c"], 0);
    let checkout = stack.checkout.to_string_lossy().into_owned();
    let root = stack.tip("main").expect("the root is on the origin");
    let base_head = stack.tip(BRANCH).expect("the stack base is on the origin");

    // A session cuts the child on the stack base, commits its own work, and ends without
    // publishing, which hands the branch back to the checkout as preserved work.
    let assert = world
        .onevcs()
        .args([
            "session",
            "open",
            "stacked",
            "--branch",
            "feature/child",
            "--base",
            BRANCH,
        ])
        .assert()
        .success();
    let stdout = &assert.get_output().stdout;
    let (token, tree) = (
        crate::world::token_of(stdout),
        crate::world::worktree_of(stdout),
    );
    world.commit_file(&tree, "child.txt", "child\n", "feat: the child");
    world
        .onevcs()
        .args(["session", "close", &token])
        .assert()
        .success();

    // The command `recoverable` offers for it, run exactly as offered.
    let rows = recoverable_rows(world, &checkout, &[]);
    let row = rows
        .iter()
        .find(|row| row["branch"]["branch"] == "feature/child")
        .unwrap_or_else(|| panic!("the child is listed: {rows:#?}"));
    assert_eq!(row["branch"]["base"], BRANCH, "{row:#}");
    let argv: Vec<String> = row["recover_command"]
        .as_array()
        .expect("an argv")
        .iter()
        .map(|arg| arg.as_str().expect("a string").to_owned())
        .collect();
    assert_eq!(
        argv[..3],
        ["onevcs", "publish-branch", "feature/child"],
        "{row:#}"
    );
    let output = world
        .onevcs()
        .args(&argv[1..])
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1")
        .output()
        .expect("the binary runs");
    let said = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    // Its change request targets the stack base the session recorded, never the root.
    let calls = world.host_calls();
    let opened: Vec<&String> = calls
        .iter()
        .filter(|call| call.starts_with("pr create "))
        .collect();
    assert_eq!(opened.len(), 1, "one change request: {calls:#?}\n{said}");
    assert!(
        opened[0].contains(&format!("--base {BRANCH}")),
        "the change request targets the stack base: {}\n{said}",
        opened[0]
    );
    assert!(
        !opened[0].contains("--base main"),
        "and not the root: {}",
        opened[0]
    );

    // What it proposes is the child's own work alone, and nothing reached the root: the
    // parents' work is not landed under the child's change.
    let head = stack
        .tip("feature/child")
        .unwrap_or_else(|| panic!("the child was pushed\n{said}"));
    let diff = world.git(
        &stack.origin,
        &["diff", "--name-only", &format!("{BRANCH}...{head}")],
    );
    assert_eq!(diff, "child.txt", "a child-only diff\n{said}");
    assert!(
        stack.carries(&head, &base_head),
        "drafted on the stack base"
    );
    assert_eq!(
        stack.tip("main").as_deref(),
        Some(root.as_str()),
        "no parent work landed on the root\n{said}"
    );
    assert_eq!(
        stack.tip(BRANCH).as_deref(),
        Some(base_head.as_str()),
        "and the stack base itself did not move\n{said}"
    );
}

#[test]
fn a_host_holding_no_record_of_the_assembly_classifies_the_stack_base_by_its_name() {
    let stack = Stack::new();
    let a = stack.parent("feature/a", "a.txt", "a\n");
    let c = stack.parent("feature/c", "c.txt", "c\n");
    stack.assembled(&["feature/a", "feature/c"], 0);

    // Another host, with a state root of its own: no session, no stream, no record of
    // any assembly. Its checkout tracks the root alone, and takes the stack base as a
    // local branch with no remote-tracking ref beside it — so nothing on this host but
    // the branch's name says what it is, and by ancestry it is unpublished work.
    let other = World::new();
    let checkout = other.path("other-host");
    other.git(
        &other.path(""),
        &[
            "clone",
            "-q",
            "--single-branch",
            "--branch",
            "main",
            &stack.origin.to_string_lossy(),
            &checkout.to_string_lossy(),
        ],
    );
    other.git(
        &checkout,
        &["fetch", "-q", "origin", &format!("{BRANCH}:{BRANCH}")],
    );
    assert!(other
        .git(
            &checkout,
            &["for-each-ref", &format!("refs/remotes/origin/{BRANCH}")]
        )
        .is_empty());
    other.git(&checkout, &["checkout", "-q", "-b", "feature/plain"]);
    other.commit_file(&checkout, "plain.txt", "plain\n", "feat: a plain change");
    other.git(&checkout, &["checkout", "-q", "main"]);
    other
        .onevcs()
        .args([
            "register",
            &checkout.to_string_lossy(),
            "--origin",
            "https://github.com/acme-corp/stacked.git",
        ])
        .assert()
        .success();
    assert!(
        assemblies(&other).is_empty(),
        "this host recorded no assembly"
    );
    let repo = checkout.to_string_lossy().into_owned();

    // A session on this host cuts a change at the stack base's head and commits nothing.
    // Its checkout holds the base only as a local branch, so no `origin` ref reaches the
    // twin's head: what says it holds no work is the base its session recorded.
    let assert = other
        .onevcs()
        .args([
            "session",
            "open",
            "other-host",
            "--branch",
            "feature/twin",
            "--base",
            BRANCH,
        ])
        .assert()
        .success();
    let twin = crate::world::token_of(&assert.get_output().stdout);
    other
        .onevcs()
        .args(["session", "close", &twin])
        .assert()
        .success();
    assert_eq!(
        other.git(&checkout, &["rev-parse", "feature/twin"]),
        other.git(&checkout, &["rev-parse", BRANCH]),
        "the twin was handed back at the stack base's head"
    );
    let report = status_of(&other, "feature/twin");
    assert_eq!(report["branch"]["base"], BRANCH, "{report:#}");
    assert_eq!(
        report["publication"]["state"], "nothing-to-publish",
        "{report:#}"
    );

    for extra in [&[][..], &["--all"][..]] {
        let assert = other
            .onevcs()
            .args(["recoverable", "--repo", &repo, "--json"])
            .args(extra)
            .assert()
            .success();
        let rows: Vec<Value> =
            serde_json::from_slice(&assert.get_output().stdout).expect("one JSON array");
        let branches: Vec<&str> = rows
            .iter()
            .filter_map(|row| row["branch"]["branch"].as_str())
            .collect();
        assert!(branches.contains(&"feature/plain"), "{extra:?}: {rows:#?}");
        assert!(!branches.contains(&BRANCH), "{extra:?}: {rows:#?}");
        assert!(!branches.contains(&"feature/twin"), "{extra:?}: {rows:#?}");
    }

    let assert = other
        .onevcs()
        .args(["status", BRANCH, "--json"])
        .assert()
        .success();
    let report: Value = serde_json::from_slice(&assert.get_output().stdout).expect("one object");
    assert_eq!(
        report["branch"]["stack_base"]["parents"],
        parents_of(&[("feature/a", &a), ("feature/c", &c)]),
        "{report:#}"
    );
    assert!(report["next"].get("command").is_none(), "{report:#}");

    let assert = other
        .onevcs()
        .args(["retire-finished", "--repo", &repo, "--dry-run"])
        .assert()
        .success();
    let rendered = String::from_utf8_lossy(&assert.get_output().stdout).into_owned();
    for line in rendered.lines().filter(|line| line.contains(BRANCH)) {
        assert!(!line.contains("superseded"), "{line}");
        assert!(!line.contains("publish-branch"), "{line}");
    }
}

/// A session cut on the stack base with one commit, published as a draft: change
/// request 1, into the stack base. Answers the session's token and worktree.
fn drafted_child(stack: &Stack) -> (String, PathBuf) {
    let world = &stack.world;
    stack.parent("feature/a", "a.txt", "a\n");
    stack.parent("feature/c", "c.txt", "c\n");
    stack.assembled(&["feature/a", "feature/c"], 0);
    let assert = world
        .onevcs()
        .args([
            "session",
            "open",
            "stacked",
            "--branch",
            "feature/child",
            "--base",
            BRANCH,
        ])
        .assert()
        .success();
    let stdout = &assert.get_output().stdout;
    let (token, tree) = (
        crate::world::token_of(stdout),
        crate::world::worktree_of(stdout),
    );
    world.commit_file(&tree, "child.txt", "child\n", "feat: the child");
    world
        .onevcs()
        .args(["publish", &token, "--draft"])
        .assert()
        .success();
    assert_eq!(world.change_request(1)["PR_BASE"], BRANCH);
    (token, tree)
}

/// How many change requests the host was asked to open, by anybody.
fn opened(world: &World) -> usize {
    world
        .host_calls()
        .iter()
        .filter(|call| call.starts_with("pr create "))
        .count()
}

/// `onevcs publish TOKEN --draft --body-file BODY`, answering its output.
fn republished(world: &World, token: &str, body: &str) -> std::process::Output {
    let file = world.path("description.md");
    std::fs::write(&file, body).expect("a description");
    world
        .onevcs()
        .args([
            "publish",
            token,
            "--draft",
            "--body-file",
            &file.to_string_lossy(),
        ])
        .output()
        .expect("the binary runs")
}

fn said(output: &std::process::Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn a_draft_moved_onto_another_parent_is_moved_back_and_described_rather_than_opened_again() {
    let stack = Stack::new();
    let world = &stack.world;
    let _reviews = world.serve_reviews("acme-corp/stacked");
    let (token, tree) = drafted_child(&stack);

    // Somebody moves the draft onto one of the stack's parents on the host, and the
    // session carries on and publishes again with its description.
    world.person_retargets(1, "feature/a");
    world.commit_file(
        &tree,
        "child.txt",
        "child\nagain\n",
        "feat: more of the child",
    );
    let output = republished(world, &token, "The child, described.\n");
    assert!(output.status.success(), "{}", said(&output));

    // One change request from the head, on the stack base the session resolves, with
    // the description this publication gave it.
    assert_eq!(opened(world), 1, "{:#?}", world.host_calls());
    let change = world.change_request(1);
    assert_eq!(change["PR_BASE"], BRANCH, "{change:?}");
    assert_eq!(world.change_request_body(1), "The child, described.\n");
    let moved = world.events_of(&token, "change-retargeted");
    assert_eq!(moved.len(), 1, "{moved:#?}");
    assert_eq!(moved[0]["payload"]["from"], "feature/a");
    assert_eq!(moved[0]["payload"]["to"], BRANCH);
    assert_eq!(moved[0]["payload"]["body_written"], true);

    // And reading it back names that one change request.
    let shown = world
        .onevcs()
        .args(["change", "show", &token, "--json"])
        .assert()
        .success();
    let shown: Value = serde_json::from_slice(&shown.get_output().stdout).expect("one object");
    assert_eq!(shown["id"], "1", "{shown:#}");
    assert_eq!(shown["base"], BRANCH, "{shown:#}");
}

#[test]
fn a_head_with_two_open_change_requests_is_refused_by_both_names_and_nothing_is_opened() {
    let stack = Stack::new();
    let world = &stack.world;
    let _reviews = world.serve_reviews("acme-corp/stacked");
    let (token, tree) = drafted_child(&stack);

    // Somebody opens a second change request from the same head, into a parent.
    world.on_the_host(&[
        "pr",
        "create",
        "--repo",
        "acme-corp/stacked",
        "--head",
        "feature/child",
        "--base",
        "feature/a",
        "--title",
        "feat: the child, again",
        "--body",
        "",
    ]);
    assert_eq!(world.change_request(2)["PR_HEAD"], "feature/child");
    let before = opened(world);
    let pushed = stack.tip("feature/child");

    world.commit_file(
        &tree,
        "child.txt",
        "child\nagain\n",
        "feat: more of the child",
    );
    let output = republished(world, &token, "The child, described.\n");
    let text = said(&output);
    assert!(!output.status.success(), "{text}");
    for url in [
        "https://github.com/acme-corp/stacked/pull/1",
        "https://github.com/acme-corp/stacked/pull/2",
    ] {
        assert!(text.contains(url), "the refusal names {url}: {text}");
    }
    assert_eq!(opened(world), before, "nothing was opened: {text}");
    assert_eq!(world.change_request(1)["PR_BASE"], BRANCH);
    assert_eq!(world.change_request(2)["PR_BASE"], "feature/a");
    assert_eq!(
        stack.tip("feature/child"),
        pushed,
        "a draft over duplicates is refused before anything is pushed: {text}"
    );

    // A publication that lifts its draft meets the same refusal after its push.
    let output = world
        .onevcs()
        .args(["publish", &token])
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1")
        .output()
        .expect("the binary runs");
    let text = said(&output);
    assert!(!output.status.success(), "{text}");
    assert!(
        text.contains("https://github.com/acme-corp/stacked/pull/1")
            && text.contains("https://github.com/acme-corp/stacked/pull/2"),
        "{text}"
    );
    assert_eq!(opened(world), before, "nothing was opened: {text}");
}

#[test]
fn a_host_that_refuses_moving_the_draft_back_refuses_the_publication_and_nothing_is_opened() {
    let stack = Stack::new();
    let world = &stack.world;
    let _reviews = world.serve_reviews("acme-corp/stacked");
    let (token, tree) = drafted_child(&stack);
    world.person_retargets(1, "feature/a");
    world.refuse_to_retarget();

    world.commit_file(
        &tree,
        "child.txt",
        "child\nagain\n",
        "feat: more of the child",
    );
    let output = republished(world, &token, "The child, described.\n");
    let text = said(&output);
    assert!(!output.status.success(), "{text}");
    assert!(
        text.contains("https://github.com/acme-corp/stacked/pull/1")
            && text.contains("refused moving it onto")
            && text.contains("cannot be changed"),
        "the refusal names the change and what the host said: {text}"
    );
    assert_eq!(opened(world), 1, "nothing else was opened: {text}");
    assert_eq!(world.change_request(1)["PR_BASE"], "feature/a");
    assert!(world.events_of(&token, "change-retargeted").is_empty());
}

#[test]
fn publish_branch_moves_a_head_s_change_back_onto_its_stack_base_rather_than_opening_another() {
    let stack = Stack::new();
    let world = &stack.world;
    let _reviews = world.serve_reviews("acme-corp/stacked");
    let (token, tree) = drafted_child(&stack);
    world.commit_file(
        &tree,
        "child.txt",
        "child\nagain\n",
        "feat: more of the child",
    );
    world
        .onevcs()
        .args(["session", "close", &token])
        .assert()
        .success();
    world.person_retargets(1, "feature/a");

    let output = world
        .onevcs()
        .args(["publish-branch", "feature/child", "--repo"])
        .arg(&stack.checkout)
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1")
        .output()
        .expect("the binary runs");
    let text = said(&output);

    assert_eq!(opened(world), 1, "{:#?}\n{text}", world.host_calls());
    assert_eq!(world.change_request(1)["PR_BASE"], BRANCH, "{text}");
    let moved: Vec<String> = world
        .host_calls()
        .into_iter()
        .filter(|call| call.contains("pulls/1") && call.contains(&format!("base={BRANCH}")))
        .collect();
    assert_eq!(
        moved.len(),
        1,
        "one write moved it back: {moved:#?}\n{text}"
    );
}
