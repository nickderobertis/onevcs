//! Publishing through the remote host.
//!
//! The one thing substituted anywhere in this suite is the `gh` program: it decides
//! which change requests exist and what their checks say. Everything else stays
//! real — the branch is pushed with real git into a real bare origin, and when the
//! host merges a change it does so with real git against that same origin. So an
//! assertion that a change reached its base is an assertion about git.

// llmlint: ignore-file[e2e_not_mocked] the remote host's own decisioning — which
// change requests exist, what their checks say, whether a merge is allowed — is the
// one boundary an offline, credential-free gate cannot drive. `world.rs` installs a
// program that answers it as `gh`, and substitutes nothing else: origins are real
// bare repositories, checkouts are real clones, hooks are real files git runs, every
// publication is a real `git push`, and when that program merges a change it does so
// with real git against the same bare origin. An assertion here that a change reached
// its base is therefore an assertion about git.
// llmlint: ignore-file[tests_mirror_real_usage] two setup shapes here are deliberate
// and have no user-facing alternative. Writing a version 2, 3, or 4 registry document
// is the only way to drive the lazy migration — the older `onevcs` that would have
// written one does not exist — and the contract's command surface has no verb that
// edits a stored identity, so a journey that needs one classified differently writes
// it. Scripting the substituted host is likewise how a test says what GitHub reports;
// it is the external boundary, not an internal being reached around. Every assertion
// below still drives the real binary.
use predicates::prelude::*;

use crate::registry::configure_rules;
use crate::support::{documented_default_prefix, documented_trailer};
use crate::world::{token_of, worktree_of, Check, World};

/// A registered hosted repository publishing under `default_policy`.
pub struct Hosted {
    pub world: World,
    pub origin: std::path::PathBuf,
    pub checkout: std::path::PathBuf,
}

impl Hosted {
    pub fn new(default_policy: &str) -> Self {
        let world = World::new();
        let origin = world.bare_origin("hosted");
        let checkout = world.clone_of(&origin, "hosted");
        world
            .onevcs()
            .args([
                "register",
                &checkout.to_string_lossy(),
                "--origin",
                "https://github.com/acme-corp/hosted.git",
            ])
            .assert()
            .success();
        configure_rules(
            &world,
            format!("version: 3\nrules: []\ndefault: {default_policy}\n"),
        );
        world.install_fake_host(&origin);
        Self {
            world,
            origin,
            checkout,
        }
    }

    /// A session with one commit on it, ready to publish.
    pub fn change(&self, branch: &str, subject: &str) -> String {
        let assert = self
            .world
            .onevcs()
            .args(["session", "open", "hosted", "--branch", branch])
            .assert()
            .success();
        let stdout = assert.get_output().stdout.clone();
        let worktree = worktree_of(&stdout);
        self.world
            .commit_file(&worktree, "one.txt", "one\n", subject);
        token_of(&stdout)
    }

    /// Where a branch stands on the bare origin, or nothing if the origin has no such
    /// branch.
    ///
    /// Read off the origin rather than out of any clone: what makes a push a push is
    /// that the *remote* moved, and a clone's own ref says only what that clone knows.
    pub fn branch_on_origin(&self, branch: &str) -> Option<String> {
        let tip = self.world.git(
            &self.origin,
            &[
                "for-each-ref",
                "--format=%(objectname)",
                &format!("refs/heads/{branch}"),
            ],
        );
        let tip = tip.trim().to_owned();
        (!tip.is_empty()).then_some(tip)
    }

    /// Land content on the base from outside every session this fixture opened, as
    /// somebody else's change request squash-merging does.
    fn land_on_base(&self, file: &str, contents: &str, subject: &str) {
        let elsewhere = self.world.clone_of(&self.origin, "elsewhere");
        self.world.commit_file(&elsewhere, file, contents, subject);
        self.world
            .git(&elsewhere, &["push", "-q", "origin", "main"]);
    }

    pub fn origin_log(&self) -> Vec<String> {
        self.world
            .git(&self.origin, &["log", "--format=%s", "main"])
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

pub const REVIEWED: &str = "{publication: change-open, approvals: required}";
/// A policy that opens a change request and leaves it open with no approval required:
/// green checks lift its draft to ready rather than keeping it for review, which is the
/// row a journey about *lifting* a draft needs.
pub const OPEN: &str = "{publication: change-open, approvals: none}";
pub const AUTOMATED: &str = "{publication: change-auto, approvals: required}";
/// `change-auto` with the draft lifecycle off: armed on its first reading of the
/// checks, as every publication was before the lifecycle. The path a merge the host
/// holds past the watch comes from — with the lifecycle on, a draft whose checks never
/// settle is never armed at all, and stays a draft.
pub const AUTOMATED_READY: &str =
    "{publication: change-auto, approvals: required, drafts: {disabled: true}}";
/// Asks the host for the merge itself, so it is the policy that waits on whatever
/// checks the host says block one first.
pub const DIRECT: &str = "{publication: change-direct, approvals: none}";

#[test]
fn a_host_that_will_not_describe_a_change_requests_checks_still_opens_one() {
    // The credential CI runs this crate's real-backend tier under cannot read the
    // scratch repository's check runs, and GitHub refuses the *whole* `gh pr view`
    // call over it — so a build that asked for a change request's checks alongside
    // its head commit could not even open one under a token allowed to do it.
    // Worse, it only broke once a check had appeared, so the same credential opened
    // a young change request and failed on an older one. Opening asks the host for
    // the new change's head alone, which is what makes this the question about
    // opening. `change-open` then watches the checks like every change policy — its
    // draft is lifted or kept on their verdict — so a host that will not describe
    // them leaves the publication a merge path nobody could read, with the change
    // request open.
    let hosted = Hosted::new(REVIEWED);
    hosted.world.answer_malformed("checks-refused");
    let token = hosted.change("feature/checkless-host", "feat: add the thing anyway");

    hosted
        .world
        .onevcs()
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1")
        .args(["publish", &token])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("pushed, merge path unverified"))
        .stderr(predicate::str::contains("unknown rather than empty"));
    assert!(
        hosted.world.path("gh-state/pr-1.env").exists(),
        "the change request was opened under a host that would not describe its checks"
    );
    let calls = hosted.world.host_calls();
    let opened = calls
        .iter()
        .position(|call| call.starts_with("pr create "))
        .expect("the change request was opened");
    let head_read = opened
        + 1
        + calls[opened + 1..]
            .iter()
            .position(|call| call.contains("/pulls/1 "))
            .expect("the opened change's head is read");
    assert!(
        !calls[head_read + 1].contains("/check-runs"),
        "opening one must not ask for the checks alongside it: {calls:?}"
    );

    // And a host that would not say what its checks are has not said there are none,
    // so neither policy that lands a change may proceed on the strength of an answer
    // it never got. Both sources are named, with the permission that would answer
    // one of them — GitHub says only which node it declined, and an operator reading
    // that cannot tell a scope they can widen from one they cannot.
    //
    // Both, because what a publication watches follows the merge policy and not the
    // gate: `change-direct` asks for the merge itself and `change-auto` arms one the
    // host performs, and neither can tell whether that merge is gated here.
    for policy in [AUTOMATED, DIRECT] {
        let gated = Hosted::new(policy);
        gated.world.answer_malformed("checks-refused");
        let token = gated.change("feature/gated-checkless", "feat: add the gated thing");

        gated
            .world
            .onevcs()
            .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1")
            .args(["publish", &token])
            .assert()
            // 1, not 2: the push had already reached the remote, so this is a merge
            // path nobody could read rather than input nobody could parse.
            .code(1)
            .stderr(predicate::str::contains("pushed, merge path unverified"))
            .stderr(predicate::str::contains(
                "Resource not accessible by personal access token",
            ))
            .stderr(predicate::str::contains("HTTP 403"))
            .stderr(predicate::str::contains("Actions: Read"))
            .stderr(predicate::str::contains("unknown rather than empty"));
        assert_eq!(
            gated.origin_log().len(),
            1,
            "nothing may land under {policy} while the host will not say what its checks are"
        );
    }
}

#[test]
fn checks_read_through_the_actions_api_gate_a_merge_when_the_rollup_is_refused() {
    // The credential this crate's real-backend tier runs under, and the one GitHub
    // steers people toward: a fine-grained personal access token. It cannot resolve
    // a check run *at all* — there is no Checks permission to grant one, so the
    // rollup and `gh pr checks` are both out of reach — and the whole gate used to
    // stop there. The Actions API is what it can read with `Actions: Read`, and the
    // workflow jobs on the head commit are the same checks, reported the same way.
    let hosted = Hosted::new(AUTOMATED);
    hosted.world.host_checks(&[
        Check {
            name: "gate",
            status: "completed",
            conclusion: Some("success"),
            required: true,
        },
        Check {
            name: "coverage-comment",
            status: "in_progress",
            conclusion: None,
            required: false,
        },
    ]);
    hosted.world.answer_malformed("actions-only");
    let token = hosted.change("feature/actions-only", "feat: add the fine-grained thing");

    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains("merged at"));
    let subjects = hosted.origin_log();
    assert_eq!(
        subjects[0], "feat: add the fine-grained thing (#1)",
        "the change reached the base under a credential that cannot read a check run: {subjects:?}"
    );

    // Whether a check blocks is the repository's rulesets' word here, because the
    // command that reports it reads the same check runs the token may not.
    let checks = hosted.world.events_of(&token, "change-check");
    let gate = checks
        .iter()
        .find(|event| event["payload"]["name"] == "gate")
        .expect("the required check is reported");
    assert_eq!(gate["payload"]["required"], true);
    assert_eq!(gate["payload"]["conclusion"], "success");
    let optional = checks
        .iter()
        .find(|event| event["payload"]["name"] == "coverage-comment")
        .expect("the optional check is reported too");
    assert_eq!(optional["payload"]["required"], false);

    // And the log is the job's own, fetched from the Actions API by the job id that
    // listing named rather than from a details URL the token cannot read.
    let id = gate["artifacts"][0]["id"]
        .as_str()
        .expect("a settled check carries its log");
    hosted
        .world
        .onevcs()
        .args(["artifact", "cat", id])
        .assert()
        .success()
        .stdout(predicate::str::contains("the host log for check gate"));

    // Both answers came from the Actions endpoints, and not from a rollup that this
    // world refused every time it was asked. Asserted over the calls, because an
    // answer arriving proves only that something answered.
    let calls = hosted.world.host_calls();
    for wanted in CHECK_ENDPOINTS {
        assert!(
            calls
                .iter()
                .filter_map(|call| call.strip_prefix("api "))
                .filter_map(|rest| rest.split_whitespace().next())
                .any(|path| endpoint(path) == wanted),
            "the fallback reads {wanted}, and nothing asked for it: {calls:?}"
        );
    }
}

#[test]
fn the_actions_source_is_refused_rather_than_read_as_nothing_blocking() {
    // Three ways the Actions path can fail to *answer*, each of which would
    // otherwise be read as "no check blocks this merge" — which is the difference
    // between a gated merge and one that only looked gated. All three are reached
    // under the fine-grained credential, because that is the credential with no
    // second source to fall back to.
    for (shape, reason) in [
        ("actions-only-truncated", "has not been shown all of them"),
        ("actions-only-rules-not-a-list", "not a list of them"),
        (
            "actions-only-rules-unsaid",
            "does not say whether it blocks the merge",
        ),
    ] {
        let hosted = Hosted::new(AUTOMATED);
        hosted.world.host_checks(&[Check {
            name: "gate",
            status: "completed",
            conclusion: Some("success"),
            required: true,
        }]);
        hosted.world.answer_malformed(shape);
        let token = hosted.change(
            &format!("feature/{shape}"),
            &format!("feat: add the {shape} thing"),
        );

        hosted
            .world
            .onevcs()
            .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1")
            .args(["publish", &token])
            .assert()
            // 1, not 2: the push had already reached the remote, so each of these is a
            // merge path nobody could read rather than input nobody could parse.
            .code(1)
            .stderr(predicate::str::contains("pushed, merge path unverified"))
            .stderr(predicate::str::contains(reason));
        assert_eq!(
            hosted.origin_log().len(),
            1,
            "nothing may land while {shape} leaves what its checks say unknown"
        );
    }
}

#[test]
fn an_unrelated_access_refusal_does_not_discard_the_complete_check_source() {
    let hosted = Hosted::new(AUTOMATED);
    hosted.world.host_checks(&[Check {
        name: "gate",
        status: "completed",
        conclusion: Some("success"),
        required: true,
    }]);
    hosted.world.answer_malformed("misleading-refusal");
    let token = hosted.change(
        "feature/unrelated-refusal",
        "feat: preserve the complete source",
    );

    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        // 1, not 2: the push had already reached the remote, so this is a merge path
        // nobody could read rather than input nobody could parse.
        .code(1)
        .stderr(predicate::str::contains("pushed, merge path unverified"))
        .stderr(predicate::str::contains(
            "another field said Resource not accessible",
        ));
    assert!(
        hosted
            .world
            .host_calls()
            .iter()
            .all(|call| !call.contains("/actions/runs")),
        "an unrelated refusal must not silently narrow check visibility"
    );
    assert_eq!(hosted.origin_log().len(), 1);
}

#[test]
fn explicit_complete_check_sources_read_the_rollup() {
    for source in ["auto", "status-checks"] {
        let hosted = Hosted::new(AUTOMATED);
        hosted.world.host_checks(&[Check {
            name: "gate",
            status: "completed",
            conclusion: Some("success"),
            required: true,
        }]);
        let token = hosted.change(
            &format!("feature/{source}"),
            &format!("feat: read checks through {source}"),
        );

        hosted
            .world
            .onevcs()
            .env("ONEVCS_CHECK_SOURCE", source)
            .args(["publish", &token])
            .assert()
            .success()
            .stdout(predicate::str::contains("merged at"));

        let calls = hosted.world.host_calls();
        assert!(
            calls.windows(3).any(|read| read[0].contains("/pulls/1 ")
                && read[1].contains("/check-runs?per_page")
                && read[2].contains("/status?per_page")),
            "{source} reads the commit the change request is at, then every check run and \
             commit status on it: {calls:?}"
        );
        assert!(
            calls
                .iter()
                .any(|call| call.contains("/rules/branches/main")),
            "{source} asks which of those checks block the merge: {calls:?}"
        );
        assert_eq!(hosted.origin_log().len(), 2);
    }
}

#[test]
fn an_explicit_status_check_source_never_falls_back_to_actions() {
    let hosted = Hosted::new(AUTOMATED);
    hosted.world.host_checks(&[Check {
        name: "gate",
        status: "completed",
        conclusion: Some("success"),
        required: true,
    }]);
    hosted.world.answer_malformed("actions-only");
    let token = hosted.change(
        "feature/status-checks-refused",
        "feat: require complete check visibility",
    );

    hosted
        .world
        .onevcs()
        .env("ONEVCS_CHECK_SOURCE", "status-checks")
        .args(["publish", &token])
        .assert()
        // 1, not 2: the push had already reached the remote, so this is a merge path
        // nobody could read rather than input nobody could parse.
        .code(1)
        .stderr(predicate::str::contains("pushed, merge path unverified"))
        .stderr(predicate::str::contains(
            "Resource not accessible by personal access token",
        ));
    assert!(
        hosted
            .world
            .host_calls()
            .iter()
            .all(|call| !call.contains("/actions/runs")),
        "an explicitly complete source must not narrow itself after refusal"
    );
    assert_eq!(hosted.origin_log().len(), 1);
}

/// Every endpoint reading a change request's check state through GitHub Actions is
/// allowed to reach, written the way GitHub's own reference writes it.
///
/// The list is the claim, so it is checked in rather than described: the reason a
/// fine-grained personal access token can answer `change_checks` and `check_log` is
/// that every call they issue is one such a token may make — the three Actions
/// endpoints under `Actions: Read`, and the repository's rules, which needs no
/// permission beyond the repository access every fine-grained token carries. Not one
/// of them resolves a check run, which is the permission that does not exist.
///
/// Classic branch protection is on the list because a draft's watch asks which checks
/// a merge into the base requires (`RemoteHost::required_checks_on`), and that read
/// asks both protection sources. A fine-grained token is refused the classic one, and
/// the refusal is recorded as the part of the answer it is — never a failure of the
/// read — so the rulesets it *can* read still answer.
///
/// The two pull-request reads are the change request itself — found by its head, then
/// read by its number for the commit it is at — which `Pull requests: Read`
/// answers, over REST rather than the GraphQL `gh pr` would spend.
const CHECK_ENDPOINTS: [&str; 7] = [
    "repos/{owner}/{repo}/actions/jobs/{job_id}/logs",
    "repos/{owner}/{repo}/actions/runs/{run_id}/jobs?per_page=100",
    "repos/{owner}/{repo}/actions/runs?head_sha={sha}&per_page=100",
    "repos/{owner}/{repo}/branches/{branch}/protection/required_status_checks",
    "repos/{owner}/{repo}/pulls/{pull_number}",
    "repos/{owner}/{repo}/pulls?head={owner}:{branch}&state=open&per_page=100",
    "repos/{owner}/{repo}/rules/branches/{branch}",
];

/// One `gh api` path with what varies between repositories, commits, and runs
/// written as the reference writes it, so the assertion names an endpoint rather
/// than one call to it.
fn endpoint(path: &str) -> String {
    let (route, query) = path.split_once('?').unwrap_or((path, ""));
    let mut shaped: Vec<String> = Vec::new();
    let mut previous = "";
    for segment in route.split('/') {
        shaped.push(match segment {
            "acme-corp" => "{owner}".to_owned(),
            "hosted" => "{repo}".to_owned(),
            _ if previous == "branches" => "{branch}".to_owned(),
            _ if previous == "runs" && digits(segment) => "{run_id}".to_owned(),
            _ if previous == "jobs" && digits(segment) => "{job_id}".to_owned(),
            _ if previous == "pulls" && digits(segment) => "{pull_number}".to_owned(),
            _ => segment.to_owned(),
        });
        previous = segment;
    }
    let route = shaped.join("/");
    if query.is_empty() {
        return route;
    }
    let query: Vec<String> = query
        .split('&')
        .map(|pair| match pair.split_once('=') {
            // The page size is the build's own and fixed, so it stays literal; the
            // commit is the change request's and would differ every run.
            Some(("head_sha", _)) => "head_sha={sha}".to_owned(),
            Some(("head", _)) => "head={owner}:{branch}".to_owned(),
            Some(("base", _)) => "base={branch}".to_owned(),
            _ => pair.to_owned(),
        })
        .collect();
    format!("{route}?{}", query.join("&"))
}

/// Whether a path segment is an identifier GitHub assigned rather than a fixed part
/// of the route.
fn digits(segment: &str) -> bool {
    !segment.is_empty() && segment.chars().all(|character| character.is_ascii_digit())
}

#[test]
fn reading_checks_through_actions_asks_for_nothing_that_resolves_a_check_run() {
    // The proof that this path works for a credential no machine here holds. A
    // fine-grained token's refusal is invisible from a developer's shell — the
    // credential a maintainer runs under reads the rollup happily — so what makes
    // the Actions path sufficient cannot be shown by an answer coming back. It is
    // shown by *which calls produced it*: this asserts over what the host was
    // asked, and the world above answers the check runs on a commit perfectly well, so
    // nothing here is arranged to make them absent.
    let hosted = Hosted::new(AUTOMATED);
    hosted.world.host_checks(&[Check {
        name: "gate",
        status: "completed",
        conclusion: Some("success"),
        required: true,
    }]);
    let token = hosted.change("feature/actions-reach", "feat: add the reachable thing");

    hosted
        .world
        .onevcs()
        .env("ONEVCS_CHECK_SOURCE", "actions")
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains("merged at"));

    let calls = hosted.world.host_calls();
    assert!(
        !calls.is_empty(),
        "a publication that waits for a check must have asked the host something"
    );
    for call in &calls {
        assert!(
            !call.contains("/check-runs?per_page"),
            "the rollup is what no fine-grained token can read, and {call:?} asked for it"
        );
        assert!(
            !call.starts_with("pr checks "),
            "`gh pr checks` reads the same check runs, and {call:?} ran it"
        );
        assert!(
            !call.starts_with("run view "),
            "`gh run view` addresses a job through a link only the rollup carries, \
             and {call:?} ran it"
        );
    }

    // And the endpoints it did reach, named. `api user` is who the credential is
    // rather than check state, and is the only call here that is neither.
    let mut reached: std::collections::BTreeSet<String> = calls
        .iter()
        .filter_map(|call| call.strip_prefix("api "))
        // The path is the first word; anything after it shapes the answer rather
        // than choosing what is asked for.
        .filter_map(|rest| rest.split_whitespace().next())
        .map(endpoint)
        .collect();
    assert!(
        reached.remove("user"),
        "the host is asked who is calling: {reached:?}"
    );
    // …and whether the repository is public, which every fine-grained token may read
    // (`Metadata: Read`) and which decides whether the publication is held to the
    // public boundary before anything is pushed.
    assert!(
        reached.remove("repos/{owner}/{repo}"),
        "the host is asked whether the repository is public: {reached:?}"
    );
    assert_eq!(
        reached,
        CHECK_ENDPOINTS
            .iter()
            .map(|path| (*path).to_owned())
            .collect(),
        "the check state, and its log, came from these endpoints and no others"
    );
}

#[test]
fn a_check_source_this_build_cannot_read_is_refused_where_it_is_named() {
    // The operator knob is configuration, and a misspelling of it that quietly meant
    // "try both" would look exactly like the fallback working.
    let hosted = Hosted::new(AUTOMATED);
    hosted.world.host_checks(&[Check {
        name: "gate",
        status: "completed",
        conclusion: Some("success"),
        required: true,
    }]);
    let token = hosted.change("feature/misconfigured", "feat: add the misconfigured thing");

    hosted
        .world
        .onevcs()
        .env("ONEVCS_CHECK_SOURCE", "checks")
        .args(["publish", &token])
        .assert()
        .code(2)
        .stderr(predicate::str::contains(
            "it must be \"auto\", \"status-checks\", or \"actions\"",
        ));
    assert_eq!(hosted.origin_log().len(), 1);
    // And nothing was pushed: the knob is this build's own input, so it is read
    // before the branch reaches the remote rather than half way through the watch,
    // where the refusal would read as a merge path nobody could verify.
    assert_eq!(hosted.branch_on_origin("feature/misconfigured"), None);
}

#[test]
fn a_reviewed_change_is_pushed_and_left_open() {
    let hosted = Hosted::new(REVIEWED);
    let token = hosted.change("feature/reviewed", "feat: add the reviewed thing");

    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "green at https://github.com/acme-corp/hosted/pull/1",
        ));

    // The branch is really on the origin; only the decision to open a change for it
    // came from the substituted host.
    assert_eq!(
        hosted.world.git(
            &hosted.origin,
            &["log", "-1", "--format=%s", "feature/reviewed"]
        ),
        "feat: add the reviewed thing"
    );
    // …and nothing merged: `change-open` leaves the review in the path.
    assert_eq!(hosted.origin_log().len(), 1);

    let opened = hosted.world.events_of(&token, "change-opened");
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0]["payload"]["host"], "github");
    assert_eq!(
        opened[0]["payload"]["url"],
        "https://github.com/acme-corp/hosted/pull/1"
    );
    assert!(!hosted.world.events_of(&token, "push").is_empty());
}

/// A hosted session stacked on a change below it, cut from that change's branch.
///
/// `session open --base` is what records a stack, so this is how a hosted stacked
/// change is opened: the branch below exists on the origin, and the session is cut
/// from it.
pub fn hosted_stack(hosted: &Hosted, branch: &str) -> (String, std::path::PathBuf) {
    let world = &hosted.world;
    world.git(
        &hosted.checkout,
        &["checkout", "-q", "-b", "feature/engine"],
    );
    world.commit_file(
        &hosted.checkout,
        "engine.txt",
        "the engine\n",
        "feat: write the engine",
    );
    // Two commits, because a squash of one is that one: same tree, same parent, same
    // message, same second, and therefore the same commit — which is a fast-forward
    // rather than the squash this is about.
    world.commit_file(
        &hosted.checkout,
        "engine.txt",
        "the engine\nand its governor\n",
        "feat: govern the engine",
    );
    world.git(
        &hosted.checkout,
        &["push", "-q", "origin", "feature/engine"],
    );
    world.git(&hosted.checkout, &["checkout", "-q", "main"]);

    let assert = world
        .onevcs()
        .args([
            "session",
            "open",
            "hosted",
            "--branch",
            branch,
            "--base",
            "feature/engine",
        ])
        .assert()
        .success();
    let stdout = assert.get_output().stdout.clone();
    let worktree = worktree_of(&stdout);
    world.commit_file(
        &worktree,
        "filter.txt",
        "what it relays\n",
        "feat: filter what the engine relays",
    );
    (token_of(&stdout), worktree)
}

/// Land the branch below on `main` the way a squash-merging host does.
pub fn squash_the_change_below(hosted: &Hosted, delete_it: bool) {
    let below = hosted.world.clone_of(&hosted.origin, "below");
    hosted
        .world
        .git(&below, &["merge", "--squash", "origin/feature/engine"]);
    hosted
        .world
        .git(&below, &["commit", "-q", "-m", "feat: write the engine"]);
    hosted.world.git(&below, &["push", "-q", "origin", "main"]);
    if delete_it {
        hosted.world.git(
            &below,
            &["push", "-q", "origin", "--delete", "feature/engine"],
        );
    }
}

#[test]
fn a_hosted_stack_whose_change_below_landed_opens_its_review_against_the_root() {
    // The stack's floor is gone, so the change request cannot be opened against it:
    // what the branch is compared against, replayed onto, and reviewed against all
    // move to the root together.
    let hosted = Hosted::new(REVIEWED);
    let (token, _worktree) = hosted_stack(&hosted, "feature/filter");
    squash_the_change_below(&hosted, true);

    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "kept as a draft for its user's review",
        ));

    let opened = hosted.world.events_of(&token, "change-opened");
    assert_eq!(opened.len(), 1);
    assert_eq!(
        opened[0]["payload"]["base"], "main",
        "the review targets the root the change was replayed onto: {opened:?}"
    );
    // The branch really is the root plus its own work: the change below is on the
    // origin once, as the commit that squashed it.
    assert_eq!(
        hosted
            .world
            .git(&hosted.origin, &["log", "--format=%s", "feature/filter"])
            .lines()
            .collect::<Vec<_>>(),
        vec![
            "feat: filter what the engine relays",
            "feat: write the engine",
            "chore: seed the repository",
        ]
    );
}

#[test]
fn a_review_opened_against_the_change_below_is_moved_onto_the_root_once_it_lands() {
    // The whole of the trap, as a stacked change actually meets it: the review is
    // opened against the branch below, that change lands and takes its branch with
    // it, and the same session is published again. The second publication is the one
    // that has to move — onto the root, with only this branch's own commits — and it
    // moves the same review there rather than leaving it against a branch the host no
    // longer has, or opening a second one beside it.
    let hosted = Hosted::new(REVIEWED);
    let _moves = hosted.world.serve_reviews("acme-corp/hosted");
    let (token, worktree) = hosted_stack(&hosted, "feature/filter");

    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "kept as a draft for its user's review",
        ));
    assert_eq!(opened_against(&hosted, &token), "feature/engine");

    squash_the_change_below(&hosted, true);
    // …and the session works on, so what it replays is ahead of what it published:
    // the commit its push may replace is the one the host has, not the one it holds.
    hosted.world.commit_file(
        &worktree,
        "filter.txt",
        "what it relays, revised\n",
        "fix: relay a little less",
    );

    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "kept as a draft for its user's review",
        ));

    let opened = hosted.world.events_of(&token, "change-opened");
    assert_eq!(opened.len(), 2, "the review, each time: {opened:?}");
    assert_eq!(
        opened[1]["payload"]["base"], "main",
        "the second is against the root the change moved onto: {opened:?}"
    );
    assert_eq!(
        opened[1]["payload"]["url"], opened[0]["payload"]["url"],
        "and it is the one review, moved: {opened:?}"
    );
    assert_eq!(hosted.world.change_request(1)["PR_BASE"], "main");
    assert_eq!(
        hosted
            .world
            .host_calls()
            .iter()
            .filter(|call| call.starts_with("pr create "))
            .count(),
        1,
        "no second review was opened beside it"
    );
    // …and it is this branch's own work over the root, with the change below on the
    // origin once, as the commit that squashed it.
    assert_eq!(
        hosted
            .world
            .git(&hosted.origin, &["log", "--format=%s", "feature/filter"])
            .lines()
            .collect::<Vec<_>>(),
        vec![
            "fix: relay a little less",
            "feat: filter what the engine relays",
            "feat: write the engine",
            "chore: seed the repository",
        ],
        "its own work, all of it, over the root the change below landed on"
    );
}

#[test]
fn a_branch_the_host_moved_under_a_replay_is_refused_without_overwriting_it() {
    // The one thing a replay must never do: a publication that rewrote its branch
    // pushes over what the host has for it, and somebody pushed to that branch in
    // between. The push replaces one commit and no other, so git declines it, nothing
    // on the host is lost, and the refusal says what happened and what lands the work
    // once the two histories are one again.
    let hosted = Hosted::new(REVIEWED);
    let (token, _worktree) = hosted_stack(&hosted, "feature/filter");
    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success();
    squash_the_change_below(&hosted, true);

    // Somebody else's commit lands on this branch while the change below is merging.
    let elsewhere = hosted.world.clone_of(&hosted.origin, "elsewhere");
    hosted.world.git(
        &elsewhere,
        &[
            "checkout",
            "-q",
            "-B",
            "feature/filter",
            "origin/feature/filter",
        ],
    );
    hosted.world.commit_file(
        &elsewhere,
        "review.txt",
        "a fix asked for in review\n",
        "fix: take the review's advice",
    );
    hosted
        .world
        .git(&elsewhere, &["push", "-q", "origin", "feature/filter"]);
    let theirs = hosted
        .world
        .git(&hosted.origin, &["rev-parse", "feature/filter"]);

    let assert = hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        // 3 is the contract's code for what the publication could not reconcile.
        .code(3)
        .stderr(predicate::str::contains(
            "\"feature/filter\" moved on the host since this run last had it at",
        ))
        .stderr(predicate::str::contains(
            "Nothing was overwritten and the branch is retained.",
        ))
        .stderr(predicate::str::contains(format!(
            "land it with `onevcs publish-branch feature/filter --repo {}`",
            hosted.checkout.display()
        )));
    // The refusal names the commit it would have replaced, which is what makes the
    // lease readable rather than a bare rejection.
    let refusal = String::from_utf8(assert.get_output().stderr.clone()).expect("stderr is UTF-8");
    assert!(
        refusal.contains("fetch feature/filter"),
        "the refusal says how to reconcile the two:\n{refusal}"
    );

    // Nothing on the host moved: their commit is still the branch, tip and content.
    assert_eq!(
        hosted
            .world
            .git(&hosted.origin, &["rev-parse", "feature/filter"]),
        theirs,
        "the host's copy of the branch is exactly what they pushed"
    );
    assert_eq!(
        hosted.world.git(
            &hosted.origin,
            &["log", "-1", "--format=%s", "feature/filter"]
        ),
        "fix: take the review's advice"
    );
    // …and the work this run replayed is retained where the session left it.
    assert!(hosted
        .world
        .git(&hosted.checkout, &["branch", "--list", "feature/filter"])
        .contains("feature/filter"));
}

#[test]
fn a_branch_deleted_on_the_host_under_a_replay_is_refused_as_the_branch_that_is_gone() {
    // The other way a lease goes stale, and it is not a branch that moved: somebody
    // deleted this one on the host while the change below was merging. git declines
    // the leased push just the same — the commit it was allowed to replace is not
    // there — and telling an operator to reconcile with what the host has would send
    // them to reconcile with nothing.
    let hosted = Hosted::new(REVIEWED);
    let (token, _worktree) = hosted_stack(&hosted, "feature/filter");
    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success();
    squash_the_change_below(&hosted, true);

    let elsewhere = hosted.world.clone_of(&hosted.origin, "elsewhere");
    hosted.world.git(
        &elsewhere,
        &["push", "-q", "origin", "--delete", "feature/filter"],
    );

    let assert = hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        // 3 is the contract's code for what the publication could not reconcile.
        .code(3)
        .stderr(predicate::str::contains(
            "\"feature/filter\" is gone from the host, which this run last had at",
        ))
        .stderr(predicate::str::contains(
            "Nothing was pushed and the branch is retained.",
        ));
    let refusal = String::from_utf8(assert.get_output().stderr.clone()).expect("stderr is UTF-8");
    assert!(
        !refusal.contains("moved on the host"),
        "a branch nobody has is not one somebody moved:\n{refusal}"
    );
    assert!(
        refusal.contains("Fetch feature/filter"),
        "the refusal says how to see the host as it stands:\n{refusal}"
    );

    // The deletion stands: nothing put the branch back.
    assert!(hosted
        .world
        .git_raw(&hosted.origin, &["rev-parse", "--verify", "feature/filter"])
        .status
        .code()
        .is_some_and(|code| code != 0));
    assert!(hosted
        .world
        .git(&hosted.checkout, &["branch", "--list", "feature/filter"])
        .contains("feature/filter"));
}

#[test]
fn a_leased_push_no_host_is_left_to_answer_for_is_reported_as_the_rejection_it_is() {
    // The answer nobody gave. git declines the ref itself — so this looks exactly
    // like a lease going stale — and then the host is not there to say where the
    // branch is, which is the one question that tells the two apart. Nothing may be
    // concluded from silence: the refusal is the rejection it is, and an operator is
    // not sent to reconcile histories that, for all this run knows, never diverged.
    let hosted = Hosted::new(REVIEWED);
    let (token, _worktree) = hosted_stack(&hosted, "feature/filter");
    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success();
    squash_the_change_below(&hosted, true);

    // The host rejects the push at the ref and is gone by the time it is asked
    // anything else — a server withdrawn mid-operation, which is what leaves this
    // run with a rejection and no way to classify it.
    hosted.world.install_pre_receive(
        &hosted.origin,
        &format!(
            "echo 'the host says no' >&2\nmv {origin} {origin}.withdrawn\nexit 1",
            origin = hosted.origin.display()
        ),
    );

    let assert = hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        // 1 is the contract's code for a verification the merge path refused.
        .code(1)
        .stderr(predicate::str::contains(
            "the publishing push of \"feature/filter\" was rejected by the merge path",
        ));
    let refusal = String::from_utf8(assert.get_output().stderr.clone()).expect("stderr is UTF-8");
    assert!(
        !refusal.contains("moved on the host") && !refusal.contains("is gone from the host"),
        "a host that answered nothing said nothing about the branch:\n{refusal}"
    );
}

#[test]
fn a_replays_push_the_merge_path_rejects_is_reported_as_the_rejection_it_is() {
    // The same leased push, declined for a reason that has nothing to do with the
    // lease: the merge path's own hook turned it down. Nothing moved on the host, so
    // the refusal is the push rejection it has always been — reading it as a branch
    // somebody else moved would send an operator to reconcile two histories that
    // never diverged.
    let hosted = Hosted::new(REVIEWED);
    let refuse_when = hosted.world.path("the-hook-refuses");
    hosted.world.install_pre_push(
        &hosted.checkout,
        &format!(
            "if [ -e {refuse} ]; then echo 'the merge path says no' >&2; exit 1; fi\nexit 0",
            refuse = refuse_when.display()
        ),
    );
    let (token, _worktree) = hosted_stack(&hosted, "feature/filter");
    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success();

    squash_the_change_below(&hosted, true);
    std::fs::write(&refuse_when, "now\n").expect("the hook's answer");

    let assert = hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        // 1 is the contract's code for a verification the merge path refused.
        .code(1)
        .stderr(predicate::str::contains(
            "the publishing push of \"feature/filter\" was rejected by the merge path",
        ));
    let refusal = String::from_utf8(assert.get_output().stderr.clone()).expect("stderr is UTF-8");
    assert!(
        !refusal.contains("moved on the host"),
        "a hook is not a branch somebody moved:\n{refusal}"
    );
}

#[test]
fn a_leased_push_the_host_refuses_is_read_from_what_git_reports_and_not_from_its_wording() {
    // The refusal that reaches the ref itself: the host declines this push under its
    // own policy, with the branch exactly where this run last saw it. git reports
    // that per ref, and the remote's own answer says the lease is current — so it is
    // the rejection it is. What it must never be decided by is the *wording*: this
    // host says "stale info" for a reason of its own, and a classification that read
    // the diagnostic as prose would send an operator to reconcile two histories that
    // never diverged. The same reading fails the other way round on a git that
    // speaks any other language.
    let hosted = Hosted::new(REVIEWED);
    let (token, _worktree) = hosted_stack(&hosted, "feature/filter");
    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success();

    squash_the_change_below(&hosted, true);
    hosted.world.install_pre_receive(
        &hosted.origin,
        "echo 'refusing: the changelog carries stale info' >&2\nexit 1",
    );

    let assert = hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        // 1 is the contract's code for a verification the merge path refused.
        .code(1)
        .stderr(predicate::str::contains(
            "the publishing push of \"feature/filter\" was rejected by the merge path",
        ));
    let refusal = String::from_utf8(assert.get_output().stderr.clone()).expect("stderr is UTF-8");
    assert!(
        !refusal.contains("moved on the host"),
        "the host's own policy is not a branch somebody moved:\n{refusal}"
    );
    assert!(
        refusal.contains("[remote rejected]"),
        "the refusal hands over git's own per-ref summary:\n{refusal}"
    );
}

/// Preserved work on a branch stacked on `feature/engine`, left in the checkout.
///
/// The change below is on the host; the branch's own work and its preserve marker
/// are committed and nothing else. What it deliberately does *not* do is push the
/// branch or land the change below: how the branch reached the host — from this
/// checkout, or from somewhere this checkout has never fetched — is exactly the
/// difference the branch-keyed replay journeys below are about.
fn preserved_stack(hosted: &Hosted, branch: &str) {
    let world = &hosted.world;
    let prefix = documented_default_prefix();
    world.git(
        &hosted.checkout,
        &["checkout", "-q", "-b", "feature/engine"],
    );
    world.commit_file(
        &hosted.checkout,
        "engine.txt",
        "the engine\n",
        "feat: write the engine",
    );
    world.commit_file(
        &hosted.checkout,
        "engine.txt",
        "the engine\nand its governor\n",
        "feat: govern the engine",
    );
    world.git(
        &hosted.checkout,
        &["push", "-q", "origin", "feature/engine"],
    );

    world.git(&hosted.checkout, &["checkout", "-q", "-b", branch]);
    world.commit_file(
        &hosted.checkout,
        "filter.txt",
        "what it relays\n",
        "feat: filter what the engine relays",
    );
    world.git(
        &hosted.checkout,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            &format!(
                "chore: preserve work on {branch}\n\n{}\n{} feature/engine",
                documented_trailer("Status", &prefix),
                documented_trailer("Change-Base", &prefix),
            ),
        ],
    );
    world.git(&hosted.checkout, &["checkout", "-q", "main"]);
}

#[test]
fn a_recovery_that_replays_a_branch_the_host_has_replaces_it_there() {
    // A branch-keyed verb replays before it publishes, so its branch reaches the host
    // rewritten just as a session's does — and the host already has this one, pushed
    // when the review was opened against the change below. It replaces exactly the
    // commit found there, and the review moves to the root.
    let hosted = Hosted::new(REVIEWED);
    let world = &hosted.world;
    preserved_stack(&hosted, "feature/recovered");
    // The host has the branch, as the review that was opened against the change below
    // left it — pushed from this very checkout, which is what makes it a copy this
    // run has seen.
    world.git(
        &hosted.checkout,
        &["push", "-q", "origin", "feature/recovered"],
    );
    squash_the_change_below(&hosted, false);

    world
        .onevcs()
        .args([
            "recover",
            "feature/recovered",
            "--repo",
            &hosted.checkout.to_string_lossy(),
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "kept as a draft for its user's review",
        ));

    assert_eq!(
        world
            .git(&hosted.origin, &["log", "--format=%s", "feature/recovered"])
            .lines()
            .collect::<Vec<_>>(),
        vec![
            "chore: attest verified recovery of preserved work",
            "chore: preserve work on feature/recovered",
            "feat: filter what the engine relays",
            "feat: write the engine",
            "chore: seed the repository",
        ],
        "the host's copy is the replayed branch: its own work, attested, over the root"
    );
}

#[test]
fn a_branch_the_host_moved_before_a_recovery_was_invoked_is_refused_without_overwriting_it() {
    // The move a branch-keyed verb never witnesses: nobody was running when the other
    // commit landed, so the only observation of the host's copy this run has is the
    // one the checkout was left holding. The verb's own fetch then sees the moved
    // branch — and a lease taken from *that* would name their commit and authorize
    // replacing it. What the push may replace is what this run had seen, so git turns
    // it down, their commit stands, and the work is retained where it was found.
    let hosted = Hosted::new(REVIEWED);
    let world = &hosted.world;
    preserved_stack(&hosted, "feature/recovered");
    world.git(
        &hosted.checkout,
        &["push", "-q", "origin", "feature/recovered"],
    );
    squash_the_change_below(&hosted, false);

    // Somebody else pushes to the branch, with nothing of this run's running.
    let elsewhere = world.clone_of(&hosted.origin, "elsewhere");
    world.git(
        &elsewhere,
        &[
            "checkout",
            "-q",
            "-B",
            "feature/recovered",
            "origin/feature/recovered",
        ],
    );
    world.commit_file(
        &elsewhere,
        "review.txt",
        "a fix asked for in review\n",
        "fix: take the review's advice",
    );
    world.git(&elsewhere, &["push", "-q", "origin", "feature/recovered"]);
    let theirs = world.git(&hosted.origin, &["rev-parse", "feature/recovered"]);
    // What this checkout was left holding, which is the only observation of the
    // host's copy this run has.
    let seen = world.git(&hosted.checkout, &["rev-parse", "origin/feature/recovered"]);

    let assert = world
        .onevcs()
        .args([
            "recover",
            "feature/recovered",
            "--repo",
            &hosted.checkout.to_string_lossy(),
        ])
        .assert()
        // 3 is the contract's code for what the publication could not reconcile.
        .code(3)
        .stderr(predicate::str::contains(
            "\"feature/recovered\" moved on the host since this run last had it at",
        ))
        .stderr(predicate::str::contains(
            "Nothing was overwritten and the branch is retained.",
        ));
    let refusal = String::from_utf8(assert.get_output().stderr.clone()).expect("stderr is UTF-8");
    assert_ne!(seen, theirs, "the two commits are the point of this");
    assert!(
        refusal.contains(&format!("at {seen} — it is at {theirs} now")),
        "the lease named the commit this run saw, and the refusal says where the host is now:\n\
         {refusal}"
    );

    // Nothing on the host moved: their commit is still the branch, tip and content.
    assert_eq!(
        world.git(&hosted.origin, &["rev-parse", "feature/recovered"]),
        theirs,
        "the host's copy of the branch is exactly what they pushed"
    );
    assert_eq!(
        world.git(
            &hosted.origin,
            &["log", "-1", "--format=%s", "feature/recovered"]
        ),
        "fix: take the review's advice"
    );
    // …and the work this run replayed is retained where it was found.
    assert!(world
        .git(&hosted.checkout, &["branch", "--list", "feature/recovered"])
        .contains("feature/recovered"));
}

#[test]
fn a_replay_of_a_branch_this_run_has_never_seen_on_the_host_is_refused_before_it_pushes() {
    // The same danger with no lease to take at all: the host has a branch of this
    // name, pushed from somewhere this checkout has never fetched, so nothing here
    // has ever observed it. A replay pushed without a lease would replace whatever
    // is there, and a lease taken from this run's own fetch would name their commit
    // and authorize exactly that. So it is refused before the gate runs, naming the
    // fetch that would give this run something to lease on.
    let hosted = Hosted::new(REVIEWED);
    let world = &hosted.world;
    preserved_stack(&hosted, "feature/recovered");
    squash_the_change_below(&hosted, false);

    let elsewhere = world.clone_of(&hosted.origin, "elsewhere");
    world.git(
        &elsewhere,
        &["checkout", "-q", "-b", "feature/recovered", "origin/main"],
    );
    world.commit_file(
        &elsewhere,
        "review.txt",
        "a fix asked for in review\n",
        "fix: take the review's advice",
    );
    world.git(&elsewhere, &["push", "-q", "origin", "feature/recovered"]);
    let theirs = world.git(&hosted.origin, &["rev-parse", "feature/recovered"]);

    let assert = world
        .onevcs()
        .args([
            "recover",
            "feature/recovered",
            "--repo",
            &hosted.checkout.to_string_lossy(),
        ])
        .assert()
        // 3 is the contract's code for what the publication could not reconcile.
        .code(3)
        .stderr(predicate::str::contains("and nothing in "))
        .stderr(predicate::str::contains(
            "has ever seen it there — so this run has no commit it can safely replace",
        ))
        .stderr(predicate::str::contains(
            "Nothing was pushed and the branch is retained.",
        ));
    let refusal = String::from_utf8(assert.get_output().stderr.clone()).expect("stderr is UTF-8");
    assert!(
        refusal.contains(&format!(
            "`git -C {} fetch origin feature/recovered`",
            hosted.checkout.display()
        )),
        "the refusal names the fetch that supplies the observation:\n{refusal}"
    );
    assert!(
        refusal.contains("onevcs recover feature/recovered --repo"),
        "…and the verb that lands it once it has one:\n{refusal}"
    );

    // Their branch is untouched, and no review was opened over it.
    assert_eq!(
        world.git(&hosted.origin, &["rev-parse", "feature/recovered"]),
        theirs,
        "the host's copy of the branch is exactly what they pushed"
    );
    assert!(!world.path("gh-state/pr-1.env").exists());
    assert!(world
        .git(&hosted.checkout, &["branch", "--list", "feature/recovered"])
        .contains("feature/recovered"));
}

#[test]
fn a_hosted_stack_the_root_independently_matches_is_answered_the_same_way() {
    // The ambiguity content equality cannot resolve, and the reason the answer is
    // safe either way: the branch below is still open, but the root already holds
    // everything it changed — landed there by somebody else, under a name of its
    // own. What a replay drops is commits whose content the root has, so the
    // branch's own work is what is left, and it is reviewed against the root.
    let hosted = Hosted::new(REVIEWED);
    let (token, _worktree) = hosted_stack(&hosted, "feature/lookalike");
    let elsewhere = hosted.world.clone_of(&hosted.origin, "elsewhere");
    hosted.world.commit_file(
        &elsewhere,
        "engine.txt",
        "the engine\nand its governor\n",
        "feat: write the engine somewhere else",
    );
    hosted
        .world
        .git(&elsewhere, &["push", "-q", "origin", "main"]);

    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "kept as a draft for its user's review",
        ));

    let opened = hosted.world.events_of(&token, "change-opened");
    assert_eq!(opened[0]["payload"]["base"], "main", "{opened:?}");
    // The branch below is untouched on the origin — nothing here closes or moves
    // somebody else's change — and this branch carries its own work over the root.
    assert_eq!(
        hosted.world.git(
            &hosted.origin,
            &["log", "-1", "--format=%s", "feature/engine"]
        ),
        "feat: govern the engine"
    );
    assert_eq!(
        hosted
            .world
            .git(&hosted.origin, &["log", "--format=%s", "feature/lookalike"])
            .lines()
            .collect::<Vec<_>>(),
        vec![
            "feat: filter what the engine relays",
            "feat: write the engine somewhere else",
            "chore: seed the repository",
        ],
        "its own work, over the root that already held what it was stacked on"
    );
}

/// The change request one publication opened, as the stream recorded it.
fn opened_against(hosted: &Hosted, token: &str) -> String {
    let opened = hosted.world.events_of(token, "change-opened");
    assert_eq!(opened.len(), 1, "one change request: {opened:?}");
    opened[0]["payload"]["base"]
        .as_str()
        .expect("a change request names its base")
        .to_owned()
}

#[test]
fn a_branch_that_left_its_recorded_stack_behind_is_merged_rather_than_replayed() {
    // The record names the tip this branch was cut from, and the branch no longer has
    // it: somebody reset it onto the root. Replaying from a commit the branch does not
    // carry is not a thing to attempt on a guess, so the sync is the merge it has
    // always been and the review is opened where the record says — even though the
    // change below has landed and a branch that still carried its commits would move.
    // The identity merges its base `always`, so that merge is taken whether or not the
    // two conflict; under `on-conflict` the clean merge is left out, and the branch is
    // still not replayed.
    let hosted = Hosted::new("{publication: change-open, approvals: required, base_merge: always}");
    let (token, worktree) = hosted_stack(&hosted, "feature/left-behind");
    squash_the_change_below(&hosted, false);
    hosted.world.git(&worktree, &["fetch", "-q", "origin"]);
    hosted
        .world
        .git(&worktree, &["reset", "--hard", "origin/main"]);
    hosted.world.commit_file(
        &worktree,
        "filter.txt",
        "what it relays\n",
        "feat: filter what the engine relays",
    );

    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "kept as a draft for its user's review",
        ));

    assert_eq!(opened_against(&hosted, &token), "feature/engine");
    // The merge is what brought the change below in, so the branch carries it by name
    // rather than replayed onto anything.
    let published = hosted.world.git(
        &hosted.origin,
        &["log", "--format=%s", "feature/left-behind"],
    );
    assert!(
        published.contains("feat: govern the engine"),
        "the branch took the change below as the merge it always takes: {published}"
    );
}

#[test]
fn a_stack_merged_with_its_own_commits_keeps_targeting_the_stack() {
    // The change below reached the root as the commits it was written as, so the root
    // holds them by name and merging it brings them in the way it always has. Nothing
    // is replayed: a replay is for content the root has under a name of its own, and
    // this is the other case.
    let hosted = Hosted::new(REVIEWED);
    let (token, _worktree) = hosted_stack(&hosted, "feature/on-a-merged-stack");
    let below = hosted.world.clone_of(&hosted.origin, "below");
    hosted.world.git(
        &below,
        &[
            "merge",
            "--no-ff",
            "origin/feature/engine",
            "-m",
            "chore: merge the engine",
        ],
    );
    hosted.world.git(&below, &["push", "-q", "origin", "main"]);

    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "kept as a draft for its user's review",
        ));

    assert_eq!(opened_against(&hosted, &token), "feature/engine");
    let published = hosted.world.git(
        &hosted.origin,
        &["log", "--format=%s", "feature/on-a-merged-stack"],
    );
    assert!(
        published.contains("feat: govern the engine"),
        "the branch kept the change below's own commits: {published}"
    );
}

#[test]
fn a_stack_that_shares_no_history_with_the_root_keeps_targeting_the_stack() {
    // Two histories with nothing in common: there is no point at which the change
    // below left the root, so there is no answer to what it changed *since* — and a
    // publication cannot decide that the root carries it. The stack stands.
    let hosted = Hosted::new(REVIEWED);
    let world = &hosted.world;
    world.git(
        &hosted.checkout,
        &["checkout", "-q", "--orphan", "feature/engine"],
    );
    world.commit_file(
        &hosted.checkout,
        "engine.txt",
        "the engine\n",
        "feat: write the engine",
    );
    world.git(
        &hosted.checkout,
        &["push", "-q", "origin", "feature/engine"],
    );
    world.git(&hosted.checkout, &["checkout", "-q", "main"]);

    let assert = world
        .onevcs()
        .args([
            "session",
            "open",
            "hosted",
            "--branch",
            "feature/unrelated",
            "--base",
            "feature/engine",
        ])
        .assert()
        .success();
    let stdout = assert.get_output().stdout.clone();
    let token = token_of(&stdout);
    world.commit_file(
        &worktree_of(&stdout),
        "filter.txt",
        "what it relays\n",
        "feat: filter what the engine relays",
    );

    world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "kept as a draft for its user's review",
        ));

    assert_eq!(opened_against(&hosted, &token), "feature/engine");
}

#[test]
fn a_stack_that_renamed_a_file_the_root_still_has_keeps_targeting_the_stack() {
    // Half of a rename is a deletion, and it is the half that says the change below
    // has not landed: the root here has the destination — somebody wrote the same
    // content under the new name — and still has the source the change below removed.
    // Comparing only what a rename is reported under would call that landed and
    // replay the branch onto a root that never took the deletion.
    let hosted = Hosted::new(REVIEWED);
    let world = &hosted.world;
    world.commit_file(
        &hosted.checkout,
        "engine.txt",
        "the engine\n",
        "feat: write the engine",
    );
    world.git(&hosted.checkout, &["push", "-q", "origin", "main"]);
    world.git(
        &hosted.checkout,
        &["checkout", "-q", "-b", "feature/engine"],
    );
    world.git(&hosted.checkout, &["mv", "engine.txt", "motor.txt"]);
    world.git(
        &hosted.checkout,
        &["commit", "-q", "-m", "refactor: rename the engine"],
    );
    world.git(
        &hosted.checkout,
        &["push", "-q", "origin", "feature/engine"],
    );
    world.git(&hosted.checkout, &["checkout", "-q", "main"]);

    let assert = world
        .onevcs()
        .args([
            "session",
            "open",
            "hosted",
            "--branch",
            "feature/renaming",
            "--base",
            "feature/engine",
        ])
        .assert()
        .success();
    let stdout = assert.get_output().stdout.clone();
    let token = token_of(&stdout);
    world.commit_file(
        &worktree_of(&stdout),
        "filter.txt",
        "what it relays\n",
        "feat: filter what the engine relays",
    );

    // The root gains the destination on its own, and keeps the source.
    let elsewhere = world.clone_of(&hosted.origin, "elsewhere");
    world.commit_file(
        &elsewhere,
        "motor.txt",
        "the engine\n",
        "feat: write the motor somewhere else",
    );
    world.git(&elsewhere, &["push", "-q", "origin", "main"]);

    world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "kept as a draft for its user's review",
        ));

    assert_eq!(opened_against(&hosted, &token), "feature/engine");
    let published = world.git(&hosted.origin, &["log", "--format=%s", "feature/renaming"]);
    assert!(
        published.contains("refactor: rename the engine"),
        "the branch kept the change below it, deletion and all: {published}"
    );
}

#[test]
fn the_command_line_gives_a_change_request_its_body_as_text_or_as_a_file() {
    // Both forms of the same option, because they are the same option: a body is
    // multi-line prose, and the file is how one that was actually drafted arrives.
    let hosted = Hosted::new(REVIEWED);
    let typed = hosted.change("feature/typed-body", "feat: add the typed thing");

    hosted
        .world
        .onevcs()
        .args(["publish", &typed, "--body", "One line, as typed."])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "kept as a draft for its user's review",
        ));
    assert_eq!(hosted.world.change_request_body(1), "One line, as typed.");

    let drafted = "## What\n\nA body with headings, blank lines, and a trailing newline.\n\n\
                   ## Why\n\nBecause `--body` is not where Markdown survives.\n";
    let file = hosted.world.path("drafted-body.md");
    std::fs::write(&file, drafted).expect("a drafted body");
    let from_file = hosted.change("feature/filed-body", "feat: add the filed thing");

    hosted
        .world
        .onevcs()
        .args([
            "publish",
            &from_file,
            "--body-file",
            &file.to_string_lossy(),
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "kept as a draft for its user's review",
        ));
    // Whole and unaltered: the file's own bytes are what the host was given.
    assert_eq!(hosted.world.change_request_body(2), drafted);

    // A path that is not there names itself rather than the option, and the session
    // is still there to publish afterwards.
    let missing = hosted.change("feature/missing-body", "feat: add the unbodied thing");
    hosted
        .world
        .onevcs()
        .args([
            "publish",
            &missing,
            "--body-file",
            &hosted.world.path("nobody-wrote-this.md").to_string_lossy(),
        ])
        .assert()
        .code(2)
        .stderr(predicate::str::contains(
            "cannot read the change request's body from",
        ))
        .stderr(predicate::str::contains("nobody-wrote-this.md"));
    assert!(
        !hosted.world.path("gh-state/pr-3.env").exists(),
        "a body that could not be read opens no change request"
    );
}

#[test]
fn naming_the_body_twice_is_refused_by_name_before_anything_is_published() {
    let hosted = Hosted::new(REVIEWED);
    let token = hosted.change("feature/two-bodies", "feat: add the twice-described thing");
    let file = hosted.world.path("drafted-body.md");
    std::fs::write(&file, "The body that was drafted.\n").expect("a drafted body");

    // Two bodies is a caller that meant one of them. Refused by name, and the
    // refusal names the invocation that keeps each one rather than diagnosing.
    hosted
        .world
        .onevcs()
        .args([
            "publish",
            &token,
            "--body",
            "The body that was typed.",
            "--body-file",
            &file.to_string_lossy(),
        ])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("--body and --body-file"))
        .stderr(predicate::str::contains(format!(
            "onevcs publish {token} --body-file {}",
            file.display()
        )))
        .stderr(predicate::str::contains(format!(
            "onevcs publish {token} --body TEXT"
        )));

    // Nothing was published: no change request was opened and the branch never
    // reached the origin, so the refusal is one an operator can simply re-run past.
    assert!(
        !hosted.world.path("gh-state/pr-1.env").exists(),
        "a refused publication opens no change request"
    );
    assert!(
        !hosted
            .world
            .git_raw(
                &hosted.origin,
                &["rev-parse", "--verify", "refs/heads/feature/two-bodies"]
            )
            .status
            .success(),
        "a refused publication pushes nothing"
    );

    hosted
        .world
        .onevcs()
        .args(["publish", &token, "--body-file", &file.to_string_lossy()])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "kept as a draft for its user's review",
        ));
    // The file's own bytes, its trailing newline included.
    assert_eq!(
        hosted.world.change_request_body(1),
        "The body that was drafted.\n"
    );
}

#[test]
fn an_automated_change_merges_once_every_required_check_is_green() {
    let hosted = Hosted::new(AUTOMATED);
    hosted.world.host_checks(&[
        Check {
            name: "gate",
            status: "completed",
            conclusion: Some("success"),
            required: true,
        },
        Check {
            name: "coverage-comment",
            status: "in_progress",
            conclusion: None,
            required: false,
        },
    ]);
    let token = hosted.change("feature/automated", "feat: add the automated thing");

    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains("merged at"));

    // The merge is real git against the real origin.
    let subjects = hosted.origin_log();
    assert_eq!(
        subjects[0], "feat: add the automated thing (#1)",
        "{subjects:?}"
    );

    // Every check transition is reported, carrying whether it blocks the merge and
    // — once it has concluded — its log as an artifact.
    let checks = hosted.world.events_of(&token, "change-check");
    let gate = checks
        .iter()
        .find(|event| event["payload"]["name"] == "gate")
        .expect("the required check is reported");
    assert_eq!(gate["payload"]["required"], true);
    assert_eq!(gate["payload"]["status"], "completed");
    assert_eq!(gate["payload"]["conclusion"], "success");
    let id = gate["artifacts"][0]["id"]
        .as_str()
        .expect("a settled check carries its log");
    hosted
        .world
        .onevcs()
        .args(["artifact", "cat", id])
        .assert()
        .success()
        .stdout(predicate::str::contains("the host log for check gate"));

    // An optional check that never settled neither held nor failed the merge, and
    // is still reported as the non-blocking check it is.
    let optional = checks
        .iter()
        .find(|event| event["payload"]["name"] == "coverage-comment")
        .expect("the optional check is reported too");
    assert_eq!(optional["payload"]["required"], false);
    assert!(optional["artifacts"]
        .as_array()
        .expect("an array")
        .is_empty());

    assert!(!hosted.world.events_of(&token, "change-merged").is_empty());
    assert!(!hosted.world.events_of(&token, "merge-completed").is_empty());
    assert!(!hosted.world.events_of(&token, "merge-queued").is_empty());
}

/// A branch that already carries work, given one more commit through a second
/// session on the same name — which is what a retry of a dispatched piece of work
/// looks like from here.
fn more_work(hosted: &Hosted, branch: &str, file: &str, subject: &str) -> String {
    let assert = hosted
        .world
        .onevcs()
        .args(["session", "open", "hosted", "--branch", branch])
        .assert()
        .success();
    let stdout = assert.get_output().stdout.clone();
    hosted
        .world
        .commit_file(&worktree_of(&stdout), file, "more\n", subject);
    token_of(&stdout)
}

/// A change request the host already holds for a branch, opened at the commit that
/// branch was at before this run added anything.
///
/// Opened by a publication rather than seeded, because that is how one gets there:
/// an earlier run put the branch up for review, and the retry below is asked to
/// land it after doing more work. `change-open` narrows the repository's own policy,
/// which a per-run policy may do, and it reads no checks at all — so every reading
/// of the rollup counted afterwards belongs to the publication under test.
fn already_open(hosted: &Hosted, branch: &str, subject: &str) {
    let token = hosted.change(branch, subject);
    hosted
        .world
        .onevcs()
        .args(["publish", &token, "--policy", "change-open"])
        .assert()
        .success();
}

#[test]
// llmlint: ignore[expensive_tests_stay_behind_their_own_edge] it replaces a journey that was already here, and what it drives is a whole publication — `publish.rs`, `git.rs`, `host.rs` and the `gh` double together — so an edge of its own would be no narrower than this tier's; it is one publication of about two seconds.
fn a_branch_its_own_pre_push_hook_deletes_is_watched_and_merged_at_the_commit_that_was_pushed() {
    // The other side of watching a commit: the publication has to know which one it
    // pushed. It no longer asks the tree afterwards — the tree may have moved, or lost
    // the branch altogether — but names the commit it pinned, screened and pushed, so
    // the watch is about exactly that commit and never widened back to "whatever checks
    // this change request has".
    //
    // Driven the way an operator would hit it: the repository's own `pre-push` hook
    // takes the branch out from under the publication while accepting the push.
    let hosted = Hosted::new(DIRECT);
    hosted.world.install_pre_push(
        &hosted.checkout,
        "git update-ref -d refs/heads/feature/vanishing",
    );
    hosted.world.host_checks(&[Check {
        name: "gate",
        status: "completed",
        conclusion: Some("success"),
        required: true,
    }]);
    let token = hosted.change("feature/vanishing", "feat: add the vanishing thing");

    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains("merged at"));
    let pushed = hosted
        .branch_on_origin("feature/vanishing")
        .expect("the push reached the origin");
    let opened = std::fs::read_to_string(hosted.world.path("gh-state/pr-1.env"))
        .expect("a change request was opened");
    assert!(
        opened.contains(&format!("PR_HEAD_SHA={pushed}")),
        "the change request is watched at the commit that was pushed: {opened}"
    );
    assert_eq!(hosted.origin_log().len(), 2, "the pushed commit merged");
}

#[test]
fn a_publication_never_answers_from_a_check_the_host_left_on_the_head_it_replaced() {
    // The defect this guards against, driven end to end: a required check that
    // concluded **red on the commit this branch used to be at**, read by a
    // publication moments after it pushed a new one. GitHub attaches a head's checks
    // when it processes the push rather than when the push returns, so for the first
    // seconds the change request still answers with the previous head's verdict —
    // and a publication that read it ended the work on a check that had not run on
    // anything it pushed.
    let hosted = Hosted::new(DIRECT);
    hosted.world.install_pre_push(&hosted.checkout, "exit 0");
    already_open(&hosted, "feature/retried", "feat: add the thing");
    let replaced = hosted
        .branch_on_origin("feature/retried")
        .expect("the first publication pushed the branch");

    // What the host says about that earlier head: the check failed.
    hosted.world.host_checks(&[Check {
        name: "gate",
        status: "completed",
        conclusion: Some("failure"),
        required: true,
    }]);
    hosted
        .world
        .host_log("gate", "the run on the head that was replaced\n");
    let token = more_work(
        &hosted,
        "feature/retried",
        "two.txt",
        "fix: repair the thing",
    );

    // …and what it says once it has noticed the push: a green check on the commit
    // that was actually pushed. Both take effect from the second reading of the
    // rollup, which is the smallest moment a watch can observe moving.
    hosted.world.host_notices_the_push_after(1);
    hosted.world.host_checks_after(
        1,
        &[Check {
            name: "gate",
            status: "completed",
            conclusion: Some("success"),
            required: true,
        }],
    );

    hosted
        .world
        .onevcs()
        .env("ONEVCS_CHECKS_POLL_SECONDS", "1")
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "60")
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains("merged at"));

    let pushed = hosted
        .branch_on_origin("feature/retried")
        .expect("the retry pushed the branch again");
    assert_ne!(pushed, replaced, "the retry pushed a commit of its own");
    assert_eq!(
        hosted.origin_log().len(),
        2,
        "the change landed once the host answered about what was pushed"
    );

    // It waited rather than answering at once, and the answer it waited past never
    // reached the stream: a check on a head this run replaced is not this
    // publication's verdict and is not its evidence either.
    let rollups = hosted
        .world
        .host_calls()
        .iter()
        .filter(|call| call.contains("/check-runs?per_page"))
        .count();
    assert!(
        rollups >= 2,
        "the publication read the host again rather than acting on the first answer: {rollups}"
    );
    let checks = hosted.world.events_of(&token, "change-check");
    assert!(
        checks
            .iter()
            .all(|event| event["payload"]["conclusion"] != "failure"),
        "the replaced head's red check is not reported as this publication's: {checks:?}"
    );
    assert!(
        checks
            .iter()
            .any(|event| event["payload"]["conclusion"] == "success"),
        "the check on the pushed commit is: {checks:?}"
    );
}

#[test]
fn a_credential_that_reads_only_actions_also_waits_for_the_commit_that_was_pushed() {
    // The same defect on the narrower source, which is the one CI runs under: a
    // fine-grained token cannot resolve a check run at all, so it reads GitHub
    // Actions — and the jobs it finds are the jobs on whatever head the host has,
    // which moments after a push is still the head this run replaced. It has its own
    // way of going stale, too: the commit the Actions API is *asked* about used to
    // be the one read when the change request was found, so a build that kept it
    // would go on asking about a replaced commit for as long as it watched.
    let hosted = Hosted::new(DIRECT);
    hosted.world.install_pre_push(&hosted.checkout, "exit 0");
    hosted.world.answer_malformed("actions-only");
    already_open(&hosted, "feature/narrowed", "feat: add the thing");
    hosted.world.host_checks(&[Check {
        name: "gate",
        status: "completed",
        conclusion: Some("failure"),
        required: true,
    }]);
    let token = more_work(
        &hosted,
        "feature/narrowed",
        "two.txt",
        "fix: repair the thing",
    );
    hosted.world.host_notices_the_push_after(1);
    hosted.world.host_checks_after(
        1,
        &[Check {
            name: "gate",
            status: "completed",
            conclusion: Some("success"),
            required: true,
        }],
    );

    hosted
        .world
        .onevcs()
        .env("ONEVCS_CHECKS_POLL_SECONDS", "1")
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "60")
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains("merged at"));
    assert_eq!(
        hosted.origin_log().len(),
        2,
        "the change landed once the Actions API answered about what was pushed"
    );

    // Through the narrower source, and only it: the rollup was refused, so a
    // journey that had quietly read it would be proving nothing about the
    // credential CI runs under.
    let calls = hosted.world.host_calls();
    assert!(
        calls.iter().any(|call| call.contains("/actions/runs")),
        "the checks were read through the Actions API: {calls:?}"
    );
    let checks = hosted.world.events_of(&token, "change-check");
    assert!(
        checks
            .iter()
            .all(|event| event["payload"]["conclusion"] != "failure"),
        "the replaced head's red job is not reported as this publication's: {checks:?}"
    );
    assert!(
        checks
            .iter()
            .any(|event| event["payload"]["conclusion"] == "success"),
        "the job on the pushed commit is: {checks:?}"
    );
}

#[test]
fn a_publication_whose_checks_all_name_another_commit_waits_and_says_so() {
    // The same host, which never notices the push at all. There is no answer about
    // the commit that was pushed, and "no answer" must not read as either of the two
    // things it used to be indistinguishable from: the previous head's verdict, or a
    // change request nothing blocks. The bound ends it, naming the commit nothing has
    // been reported on.
    let hosted = Hosted::new(DIRECT);
    hosted.world.install_pre_push(&hosted.checkout, "exit 0");
    already_open(&hosted, "feature/unnoticed", "feat: add the thing");
    hosted.world.host_checks(&[Check {
        name: "gate",
        status: "completed",
        conclusion: Some("failure"),
        required: true,
    }]);
    let token = more_work(&hosted, "feature/unnoticed", "two.txt", "fix: repair it");

    let assert = hosted
        .world
        .onevcs()
        .env("ONEVCS_CHECKS_POLL_SECONDS", "1")
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1")
        .args(["publish", &token])
        .assert()
        // The contract's code for the host's checks not answering in time.
        .code(1)
        .stderr(predicate::str::contains("is attached to some other commit"))
        .stderr(predicate::str::contains("concluded failure").not());
    let pushed = hosted
        .branch_on_origin("feature/unnoticed")
        .expect("the branch reached the origin");
    assert!(
        crate::publish_branch::stderr_of(&assert).contains(&pushed),
        "the bound names the commit nothing has been reported on: {}",
        crate::publish_branch::stderr_of(&assert)
    );
    assert_eq!(hosted.origin_log().len(), 1, "nothing may have merged");
}

#[test]
fn a_check_run_that_names_no_commit_is_consulted_and_given_none() {
    // A check run whose record does not say which commit it ran against is a check
    // that does not say — consulted exactly as one was before the field existed, and
    // recorded with no commit rather than with the one this build asked about.
    let hosted = Hosted::new(AUTOMATED);
    hosted.world.host_checks(&[Check {
        name: "gate",
        status: "completed",
        conclusion: Some("success"),
        required: true,
    }]);
    hosted.world.answer_malformed("checks-headless");
    let token = hosted.change("feature/headless", "feat: add the headless thing");

    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains("merged at"));
    let checks = hosted.world.events_of(&token, "change-check");
    assert!(!checks.is_empty(), "the check was reported");
    assert!(
        checks
            .iter()
            .all(|check| check["payload"].get("head").is_none()),
        "and with no commit: {checks:?}"
    );
    assert_eq!(hosted.origin_log().len(), 2);
}

#[test]
fn a_commit_the_host_says_a_check_is_attached_to_is_not_taken_on_trust() {
    // The commit a check carries is host-supplied text arriving at a trust boundary,
    // and what this crate does with it is compare it against the commit a
    // publication pushed. Taken on trust, anything that is not a commit hash matches
    // nothing — and so reads as the one state it must never be confused with: "the
    // host has said nothing about your commit yet". The publication then acts on
    // silence, and nothing that follows from that is right: run without the refusal
    // this journey pins, its `change-auto` half armed the host's own auto-merge and
    // reported the change **merged** while this crate believed nothing had been
    // reported about the commit it had just pushed.
    //
    // Once per source, because each spells the commit on a record of its own and
    // neither is reachable from the other: a check run carries its own `head_sha`, and
    // so does a workflow run, which is the only one a fine-grained credential ever sees.
    for (shape, field) in [
        ("head-not-a-commit", "head_sha"),
        ("actions-only-run-head-not-a-commit", "head_sha"),
    ] {
        let hosted = Hosted::new(AUTOMATED);
        hosted.world.host_checks(&[Check {
            name: "gate",
            status: "completed",
            conclusion: Some("success"),
            required: true,
        }]);
        hosted.world.answer_malformed(shape);
        let token = hosted.change(
            &format!("feature/{shape}"),
            &format!("feat: add the {shape} thing"),
        );

        hosted
            .world
            .onevcs()
            .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1")
            .args(["publish", &token])
            .assert()
            // 1 rather than 2, for the reason every other unreadable merge path here
            // is one: the push had already reached the remote.
            .code(1)
            .stderr(predicate::str::contains("pushed, merge path unverified"))
            .stderr(predicate::str::contains(format!(
                "as the {field} of a check, and that is not a commit hash"
            )))
            // Quoting what the host actually said, because "the host answered
            // wrongly" without the answer sends somebody to read the API by hand.
            .stderr(predicate::str::contains("the tip of"))
            // Refused where it arrived rather than waited out: this is the sentence
            // the bound would have ended with had the value been taken on trust, and
            // it names the wrong problem.
            .stderr(predicate::str::contains("is attached to some other commit").not());
        assert_eq!(
            hosted.origin_log().len(),
            1,
            "nothing may land while {shape} leaves the commit its checks are about undecidable"
        );
    }
}

#[test]
fn a_failing_required_check_stops_the_publication_and_names_it() {
    let hosted = Hosted::new(AUTOMATED);
    hosted.world.host_checks(&[Check {
        name: "gate",
        status: "completed",
        conclusion: Some("failure"),
        required: true,
    }]);
    hosted
        .world
        .host_log("gate", "the required check found a regression\n");
    let token = hosted.change("feature/red", "feat: add the red thing");

    let assert = hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        // The contract's code for the host's checks refusing.
        .code(1)
        .stderr(predicate::str::contains(
            "required check \"gate\" concluded failure",
        ));
    assert_eq!(hosted.origin_log().len(), 1, "nothing may have merged");

    // The stream names the check and its log carries the evidence.
    let checks = hosted.world.events_of(&token, "change-check");
    let gate = &checks[0];
    assert_eq!(gate["payload"]["conclusion"], "failure");
    let id = gate["artifacts"][0]["id"].as_str().expect("a stored log");
    hosted
        .world
        .onevcs()
        .args(["artifact", "cat", id])
        .assert()
        .success()
        .stdout(predicate::str::contains("found a regression"));

    // …and the refusal itself carries both pointers, because whatever is dispatched
    // next reads *this* and not the stream: where the check is on the host, so a
    // person can open it, and the artifact this watch already stored the whole log
    // as, with the command that prints it. Handed the word `checks-failed` alone, a
    // retry has to rediscover both.
    let refusal = crate::publish_branch::stderr_of(&assert);
    assert!(
        refusal.contains("https://github.com/acme-corp/hosted/actions/runs/1/job/1"),
        "the refusal says where the check that refused it is on the host: {refusal}"
    );
    assert!(
        refusal.contains(&format!("artifact {id}")),
        "the refusal names the log this watch already stored: {refusal}"
    );
    let printed = refusal
        .split('`')
        .find(|span| span.starts_with("onevcs "))
        .unwrap_or_else(|| panic!("the refusal names no command: {refusal}"))
        .to_owned();
    hosted
        .world
        .onevcs()
        .args(printed.split_whitespace().skip(1))
        .assert()
        .success()
        .stdout(predicate::str::contains("found a regression"));
}

#[test]
fn a_red_matrix_check_whose_name_carries_whitespace_still_yields_its_log() {
    // Every GitHub matrix job is named with whitespace — `check (macos-latest)`,
    // `test-os (windows-latest)` — and this build refused such a name before it asked
    // the host anything, then reported its own refusal as the host declining. So every
    // matrix check on every change request this crate published was recorded with no
    // log, and whatever was dispatched next held a check name and a URL and no
    // diagnosis. The name is not an argument to `gh`: it is matched against the names
    // the host itself reported, and a job's *id* is what a log is asked for by.
    let hosted = Hosted::new(AUTOMATED);
    let name = "check (macos-latest)";
    hosted.world.host_checks(&[Check {
        name,
        status: "completed",
        conclusion: Some("failure"),
        required: true,
    }]);
    // A real matrix job's log is long, and the diagnosis is the last thing in it. This
    // one is the line a sibling repository burned three CI rounds not reading.
    let long: String = (0..400)
        .map(|line| format!("     Compiling crate-number-{line} v0.1.0 — fine\n"))
        .collect();
    hosted.world.host_log(
        name,
        &format!("{long}warning: 994/1207 tests were not run due to test failure\n"),
    );
    let token = hosted.change("feature/matrixed", "feat: add the matrixed thing");

    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .code(1)
        .stderr(predicate::str::contains(format!(
            "required check {name:?} concluded failure"
        )))
        // The tail of the log, on the refusal whatever is dispatched next reads —
        // still the end of it, and still bounded.
        .stderr(predicate::str::contains(
            "warning: 994/1207 tests were not run due to test failure",
        ))
        .stderr(predicate::str::contains("earlier output omitted"))
        .stderr(predicate::str::contains("crate-number-0 ").not())
        // And no warning, because nothing refused the name: this is the sentence a
        // matrix check used to be recorded with.
        .stderr(predicate::str::contains("is recorded without its log").not());
    assert_eq!(hosted.origin_log().len(), 1, "nothing may have merged");

    // The whole log is the artifact the check's own event carries.
    let checks = hosted.world.events_of(&token, "change-check");
    let settled = checks
        .iter()
        .find(|event| event["payload"]["status"] == "completed")
        .expect("the check settled");
    assert_eq!(settled["payload"]["name"], name);
    let id = settled["artifacts"][0]["id"]
        .as_str()
        .expect("a settled check whose name carries whitespace carries its log");
    hosted
        .world
        .onevcs()
        .args(["artifact", "cat", id])
        .assert()
        .success()
        .stdout(predicate::str::contains("crate-number-0 "))
        .stdout(predicate::str::contains(
            "warning: 994/1207 tests were not run due to test failure",
        ));
}

/// One job's log the way a real one arrives: with the colour its steps printed,
/// which is what `gh` will not hand over unless it is asked to.
const COLOURED_LOG: &str = "\u{1b}[0;32mthe gate passed\u{1b}[0m\n";

#[test]
fn a_check_log_that_carries_terminal_escape_sequences_is_stored_as_the_log_itself() {
    let hosted = Hosted::new(AUTOMATED);
    hosted.world.host_checks(&[Check {
        name: "gate",
        status: "completed",
        conclusion: Some("success"),
        required: true,
    }]);
    hosted.world.host_log("gate", COLOURED_LOG);
    hosted.world.guard_terminal_escapes();
    let token = hosted.change("feature/coloured", "feat: add the coloured thing");

    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains("merged at"));

    let checks = hosted.world.events_of(&token, "change-check");
    let id = checks[0]["artifacts"][0]["id"]
        .as_str()
        .expect("a settled check carries its log");
    let stored = std::fs::read_to_string(hosted.world.home().join("artifacts").join(id))
        .expect("the stored artifact");
    // Escape sequences and all: an operator holds this beside the run on GitHub.
    assert_eq!(
        stored, COLOURED_LOG,
        "the artifact is the check's own log, unaltered"
    );
}

#[test]
fn a_gh_that_has_not_heard_of_the_escape_flag_is_asked_again_without_it() {
    // The other generation of the same program, and the one a workstation still
    // has: asking for the flag unconditionally would address nothing on it.
    let hosted = Hosted::new(AUTOMATED);
    hosted.world.host_checks(&[Check {
        name: "gate",
        status: "completed",
        conclusion: Some("success"),
        required: true,
    }]);
    hosted.world.host_log("gate", "the gate passed\n");
    hosted.world.reject_the_escape_flag();
    let token = hosted.change("feature/older-gh", "feat: add the older thing");

    hosted
        .world
        .onevcs()
        // The Actions API is the other of the two calls that fetch a log, and the
        // only one a fine-grained token can make.
        .env("ONEVCS_CHECK_SOURCE", "actions")
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains("merged at"));

    let checks = hosted.world.events_of(&token, "change-check");
    let id = checks[0]["artifacts"][0]["id"]
        .as_str()
        .expect("a settled check carries its log");
    let stored = std::fs::read_to_string(hosted.world.home().join("artifacts").join(id))
        .expect("the stored artifact");
    assert_eq!(stored, "the gate passed\n");

    // And it was asked for in that order: with the flag, then again without it. A
    // flag a `gh` does not know is rejected while it parses its arguments, before
    // it asks GitHub anything, which is why this way round costs one request on
    // either generation.
    let asked: Vec<String> = hosted
        .world
        .host_calls()
        .into_iter()
        .filter(|call| call.contains("/logs"))
        .collect();
    assert_eq!(asked.len(), 2, "the log was asked for twice: {asked:?}");
    assert!(
        asked[0].contains("--allow-escape-sequences"),
        "the flag is asked for first: {asked:?}"
    );
    assert!(
        !asked[1].contains("--allow-escape-sequences"),
        "and dropped only once this gh said it did not know it: {asked:?}"
    );
}

#[test]
fn a_required_check_that_never_settles_is_bounded_rather_than_waited_on_forever() {
    let hosted = Hosted::new(AUTOMATED_READY);
    hosted.world.host_checks(&[Check {
        name: "gate",
        status: "in_progress",
        conclusion: None,
        required: true,
    }]);
    let token = hosted.change("feature/pending", "feat: add the pending thing");

    hosted
        .world
        .onevcs()
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1")
        .args(["publish", &token])
        .assert()
        .code(1)
        // The bound is not a silent stop: it says what it was waiting for — the checks,
        // which settle before any merge is asked for — and which check it was still
        // waiting on.
        .stderr(predicate::str::contains(
            "had not settled its required checks",
        ))
        .stderr(predicate::str::contains("still unsettled: \"gate\""));
    assert_eq!(hosted.origin_log().len(), 1);
}

#[test]
fn a_change_that_is_already_open_is_adopted_rather_than_duplicated() {
    let hosted = Hosted::new(REVIEWED);
    let token = hosted.change("feature/twice", "feat: add the thing once");
    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success();

    // Publishing the same branch again finds the open change rather than opening a
    // second one for the same head and base.
    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains("/pull/1"));
    assert!(
        !hosted.world.path("gh-state/pr-2.env").exists(),
        "a second change request must not be opened for one head and base"
    );
}

#[test]
fn a_branch_whose_content_already_landed_opens_no_change_request() {
    // The session's work reached the base under *another* change request while this
    // session still held the branch, so the branch has commits and no diff. The
    // change request that used to open for it could never merge: an empty diff skips
    // every path-filtered required check, and the host blocks on checks that will
    // not run.
    let hosted = Hosted::new(REVIEWED);
    let token = hosted.change("feature/already-landed", "feat: add the thing");
    hosted.land_on_base(
        "one.txt",
        "one\n",
        "feat: add the thing (via another change)",
    );

    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "nothing to publish: the base already carries this branch's content",
        ));

    assert!(
        !hosted.world.path("gh-state/pr-1.env").exists(),
        "no change request may be opened for a head with nothing to merge"
    );
    assert!(
        !hosted
            .world
            .host_calls()
            .iter()
            .any(|call| call.starts_with("pr create")),
        "the host was never asked to open one: {:?}",
        hosted.world.host_calls()
    );
    assert_eq!(
        hosted.origin_log().len(),
        2,
        "the base is the seed plus the change that really landed, and nothing else"
    );
}

#[test]
fn a_change_the_host_holds_is_watched_until_it_lands_and_reports_the_commit() {
    // Native auto-merge: the host takes the change and lands it when its own
    // required check settles, on its own clock. The publication does not settle at
    // "queued" and walk away — a node that did that left a change blocked with
    // nobody alive to report it — so it stays live and watches the host until the
    // merge, and answers with the commit the host says the change reached its base
    // at.
    //
    // The gate is `pre-push` rather than `checks` deliberately: what drives the
    // watching is the *merge policy*, not what the policy names as its
    // verification. This journey would have observed nothing at all before.
    let hosted = Hosted::new("{publication: change-auto, approvals: required}");
    hosted.world.install_pre_push(&hosted.checkout, "exit 0");
    hosted.world.host_checks(&[Check {
        name: "gate",
        status: "in_progress",
        conclusion: None,
        required: true,
    }]);
    // The check settles green while the publication is watching it, which is the
    // only shape this can be proved in: a check that was already green would be
    // landed by the arming call and never watched at all.
    hosted.world.host_checks_after(
        1,
        &[Check {
            name: "gate",
            status: "completed",
            conclusion: Some("success"),
            required: true,
        }],
    );
    let token = hosted.change("feature/held", "feat: add the held thing");

    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains("merged at"));

    // The merge is real git against the real origin, performed by the host.
    let subjects = hosted.origin_log();
    assert_eq!(subjects.len(), 2, "{subjects:?}");
    assert_eq!(subjects[0], "feat: add the held thing (#1)", "{subjects:?}");

    // And the commit it reports is the host's own answer about where the change
    // landed, not a commit this run built.
    let merged = hosted.world.events_of(&token, "change-merged");
    let sha = merged[0]["payload"]["sha"]
        .as_str()
        .expect("the merge names the commit it landed as");
    assert_eq!(
        sha,
        hosted
            .world
            .git(&hosted.origin, &["rev-parse", "main"])
            .trim(),
        "the reported commit is where the base now stands"
    );
    // It watched: the check was reported moving, and both of its states are on the
    // stream.
    let checks = hosted.world.events_of(&token, "change-check");
    let states: Vec<&str> = checks
        .iter()
        .map(|event| event["payload"]["status"].as_str().expect("a status"))
        .collect();
    assert_eq!(states, vec!["in_progress", "completed"], "{checks:?}");
}

#[test]
fn a_merge_the_host_reports_is_recorded_on_the_branch_under_the_configured_prefix() {
    // A branch that landed is an ancestor of nothing afterwards — publication
    // squashes — so whether it landed can only be *inferred* from what the base
    // happens to carry, and a base that came by the same content some other way is
    // indistinguishable. The one answer that is not an inference is a landing that
    // was recorded, so the moment the host reports the merge the commit it merged at
    // is written onto the branch as a provenance trailer.
    //
    // Under this host's own configured prefix, like every other trailer this crate
    // reads and writes: a repository spelling its provenance differently must read
    // its own landings and not somebody else's.
    let hosted = Hosted::new("{publication: change-auto, approvals: required}");
    configure_rules(
        &hosted.world,
        "version: 2\ntrailer_prefix: Orchestrator-\nrules: []\n\
         default: {publication: change-auto, approvals: required}\n",
    );
    hosted.world.install_pre_push(&hosted.checkout, "exit 0");
    hosted.world.host_checks(&[Check {
        name: "gate",
        status: "completed",
        conclusion: Some("success"),
        required: true,
    }]);
    let token = hosted.change("feature/recorded", "feat: add the recorded thing");

    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains("merged at"));

    let sha = hosted
        .world
        .git(&hosted.origin, &["rev-parse", "main"])
        .trim()
        .to_owned();
    // The record reached the checkout that keeps the branch: the repository the
    // publication worked in goes with its run root, and a record only that one
    // carried would be gone with it.
    let recorded = hosted.world.git(
        &hosted.checkout,
        &["log", "--format=%B", "-1", "feature/recorded"],
    );
    assert!(
        recorded.contains(&format!(
            "{} {sha}",
            documented_trailer("Landed-Commit", "Orchestrator-")
        )),
        "the branch must record where it landed, under the configured prefix: {recorded:?}"
    );
    // It records and nothing more: the branch's content is exactly what merged, so
    // the base still carries everything the branch has.
    assert_eq!(
        hosted
            .world
            .git(
                &hosted.checkout,
                &["diff", "--name-only", "origin/main", "feature/recorded"]
            )
            .trim(),
        "",
        "recording a landing must not change what the branch holds"
    );

    // A merge this run asked for itself is recorded the same way: what writes the
    // trailer is the host reporting the merge, not which policy asked for it.
    let direct = Hosted::new(DIRECT);
    direct.world.host_checks(&[Check {
        name: "gate",
        status: "completed",
        conclusion: Some("success"),
        required: true,
    }]);
    let token = direct.change("feature/directed", "feat: add the directed thing");
    direct
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains("merged at"));
    let sha = direct
        .world
        .git(&direct.origin, &["rev-parse", "main"])
        .trim()
        .to_owned();
    let recorded = direct.world.git(
        &direct.checkout,
        &["log", "--format=%B", "-1", "feature/directed"],
    );
    assert!(
        recorded.contains(&format!(
            "{} {sha}",
            documented_trailer("Landed-Commit", &documented_default_prefix())
        )),
        "a direct merge records its landing too: {recorded:?}"
    );
}

#[test]
fn a_branch_carrying_a_landing_record_is_never_published_under_it() {
    // A landing record's subject is short, and every other subject here is over the
    // limit — so the record is the one candidate that *fits*. Synthesis has to skip
    // it anyway: it says what became of a change rather than what the change is, and
    // a publication titled by it would land under "chore: record the landing of ...".
    // Skipping leaves nothing that fits, which is the honest answer — ask for a title.
    //
    // The branch is built in the state a landing leaves it in rather than by landing
    // one: a second publication of a branch that really landed has to merge the base
    // it advanced, and that merge commit's own subject is short enough to be picked
    // first, so the record would never be reached and this would prove nothing.
    let direct = Hosted::new(DIRECT);
    let branch = "feature/landed-long";
    direct
        .world
        .git(&direct.checkout, &["checkout", "-q", "-b", branch, "main"]);
    direct
        .world
        .commit_file(&direct.checkout, "one.txt", "one\n", LONG_SUBJECT);
    // Exactly what `record_landing` writes: an empty commit whose message carries the
    // landing trailer under this host's prefix.
    let landed_at = direct
        .world
        .git(&direct.origin, &["rev-parse", "main"])
        .trim()
        .to_owned();
    let record = format!(
        "chore: record the landing of {branch}\n\n{} {landed_at}",
        documented_trailer("Landed-Commit", &documented_default_prefix())
    );
    direct.world.git(
        &direct.checkout,
        &["commit", "-q", "--allow-empty", "-m", &record],
    );
    direct
        .world
        .git(&direct.checkout, &["checkout", "-q", "main"]);

    direct
        .world
        .onevcs()
        .args([
            "publish-branch",
            branch,
            "--repo",
            &direct.checkout.to_string_lossy(),
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "no commit subject on branch \"feature/landed-long\" fits the 120-character limit",
        ));

    // Nothing landed at all, and in particular nothing landed under the record.
    let log = direct.origin_log();
    assert!(
        !log.iter()
            .any(|subject| subject.starts_with("chore: record the landing of")),
        "a landing record must never become a publication's subject: {log:?}"
    );
}

/// A subject over `SUBJECT_LIMIT`, so the only candidate short enough to publish
/// under is the landing record — which is the case the skip is about.
const LONG_SUBJECT: &str = "feat: add the thing and then keep describing it at such length that no publication could hold this subject inside its limit";

#[test]
fn a_landing_the_checkout_will_not_take_is_a_warning_rather_than_a_failed_publication() {
    // The record is a footnote to a merge that has already happened. A checkout that
    // will not take the branch — this one has it checked out, and git refuses to
    // fetch into a branch somebody is standing on — leaves nothing outside the run
    // carrying it, and that is worth saying. It is not worth reporting the merge as
    // having failed: the change is on the base either way, and a publication that
    // answered "failed" would send somebody to land work that is already landed.
    let hosted = Hosted::new("{publication: change-auto, approvals: required}");
    hosted.world.install_pre_push(&hosted.checkout, "exit 0");
    hosted.world.host_checks(&[Check {
        name: "gate",
        status: "completed",
        conclusion: Some("success"),
        required: true,
    }]);
    let token = hosted.change("feature/standing-on", "feat: add the stood-on thing");
    hosted.world.git(
        &hosted.checkout,
        &["checkout", "-q", "-b", "feature/standing-on"],
    );

    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains("merged at"))
        .stderr(predicate::str::contains("the landing was not recorded"));
    assert_eq!(
        hosted.origin_log().len(),
        2,
        "the change reached the base whatever became of the record of it"
    );

    // The other way it can fail, and the same answer: the repository's own
    // `commit-msg` hook turns the landing commit's message down. A repository is
    // entitled to refuse a message nothing asked it about; it is not entitled to
    // undo a merge that has already happened.
    let refusing = Hosted::new("{publication: change-auto, approvals: required}");
    refusing.world.install_commit_msg(
        &refusing.checkout,
        "grep -q 'record the landing' \"$1\" && exit 1; exit 0",
    );
    refusing
        .world
        .install_pre_push(&refusing.checkout, "exit 0");
    refusing.world.host_checks(&[Check {
        name: "gate",
        status: "completed",
        conclusion: Some("success"),
        required: true,
    }]);
    let token = refusing.change("feature/unmessageable", "feat: add the unmessageable thing");

    refusing
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains("merged at"))
        .stderr(predicate::str::contains("the landing was not recorded"));
    assert_eq!(refusing.origin_log().len(), 2);
}

#[test]
fn a_change_the_host_never_lands_ends_at_the_bound_and_names_what_was_pending() {
    // The other side of the journey above, and the reason the bound may not be a
    // silent stop: the check never settles, the host never merges, and the
    // publication has to say so — naming the check it was still being held for, so
    // whoever routes the failure can tell "CI said no" from "nobody answered".
    let hosted = Hosted::new(AUTOMATED_READY);
    hosted.world.install_pre_push(&hosted.checkout, "exit 0");
    hosted.world.host_checks(&[Check {
        name: "gate",
        status: "in_progress",
        conclusion: None,
        required: true,
    }]);
    let token = hosted.change("feature/queued", "feat: add the queued thing");

    hosted
        .world
        .onevcs()
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1")
        .args(["publish", &token])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("checks unsettled"))
        .stderr(predicate::str::contains("still unsettled: \"gate\""));
    assert_eq!(
        hosted.origin_log().len(),
        1,
        "the host has not landed it, and nothing pretended otherwise"
    );
    // The change request is still open and still held: giving up watching is not
    // withdrawing the merge.
    assert!(!hosted.world.events_of(&token, "merge-queued").is_empty());
    assert!(hosted.world.events_of(&token, "change-merged").is_empty());
}

#[test]
fn a_red_required_check_ends_an_auto_merge_publication_and_quotes_the_log() {
    // A change the host is holding whose required check then concludes red. The
    // host will never land it, so watching for a merge would run to the bound and
    // report the wrong thing: the failure is the check, and it is named, with a
    // bounded excerpt of what it printed — the diagnosis used to be reachable only
    // by fetching the artifact by hand.
    let hosted = Hosted::new("{publication: change-auto, approvals: required}");
    hosted.world.install_pre_push(&hosted.checkout, "exit 0");
    hosted.world.host_checks(&[Check {
        name: "gate",
        status: "in_progress",
        conclusion: None,
        required: true,
    }]);
    hosted.world.host_checks_after(
        1,
        &[Check {
            name: "gate",
            status: "completed",
            conclusion: Some("failure"),
            required: true,
        }],
    );
    // A real CI log is long, and the excerpt is bounded — taken from the *end*,
    // because a job prints its setup first and its diagnosis last. What was cut is
    // marked, so nobody reads an excerpt as a short log.
    let long: String = (0..400)
        .map(|line| format!("     Compiling crate-number-{line} v0.1.0 — fine\n"))
        .collect();
    hosted
        .world
        .host_log("gate", &format!("{long}error: the regression is here\n"));
    let token = hosted.change("feature/reddened", "feat: add the reddening thing");

    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .code(1)
        .stderr(predicate::str::contains(
            "required check \"gate\" concluded failure",
        ))
        .stderr(predicate::str::contains("error: the regression is here"))
        .stderr(predicate::str::contains("earlier output omitted"))
        .stderr(predicate::str::contains("crate-number-0 ").not());
    assert_eq!(hosted.origin_log().len(), 1, "nothing may have merged");

    // The whole log is still the artifact; the excerpt is a pointer to it.
    let checks = hosted.world.events_of(&token, "change-check");
    let settled = checks
        .iter()
        .find(|event| event["payload"]["status"] == "completed")
        .expect("the check settled");
    let id = settled["artifacts"][0]["id"]
        .as_str()
        .expect("a settled check carries its log");
    hosted
        .world
        .onevcs()
        .args(["artifact", "cat", id])
        .assert()
        .success()
        .stdout(predicate::str::contains("crate-number-0 "));
}

#[test]
fn an_auto_merge_the_host_takes_and_never_performs_is_bounded_and_says_the_checks_were_fine() {
    // The third thing a bound can mean, and the one that used to read exactly like
    // the other two: every required check settled green, the host took the merge,
    // and the change simply never landed. Naming the pending checks would be a lie
    // here — there are none — so the bound says which of the three it was, because
    // "CI is still running", "the repository declares nothing blocking", and "the
    // host took it and did nothing" are three different next moves.
    let hosted = Hosted::new("{publication: change-auto, approvals: required}");
    hosted.world.install_pre_push(&hosted.checkout, "exit 0");
    hosted.world.host_checks(&[Check {
        name: "gate",
        status: "completed",
        conclusion: Some("success"),
        required: true,
    }]);
    hosted.world.accept_merges_without_performing_them();
    let token = hosted.change("feature/accepted", "feat: add the accepted thing");

    hosted
        .world
        .onevcs()
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1")
        .args(["publish", &token])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("checks unsettled"))
        .stderr(predicate::str::contains(
            "every required check it declared had settled",
        ));
    assert_eq!(hosted.origin_log().len(), 1, "the host never landed it");
}

#[test]
fn a_repository_that_disallows_auto_merge_reports_the_hosts_refusal() {
    let hosted = Hosted::new("{publication: change-auto, approvals: required}");
    hosted.world.install_pre_push(&hosted.checkout, "exit 0");
    std::fs::write(hosted.world.path("gh-state/auto-merge-unavailable"), "")
        .expect("the host refuses auto-merge");
    let token = hosted.change("feature/no-auto", "feat: add the thing");

    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        // 1, not 2: the push had already reached the remote, so this is a merge path
        // nobody could read rather than input nobody could parse.
        .code(1)
        .stderr(predicate::str::contains("pushed, merge path unverified"))
        .stderr(predicate::str::contains("Auto-merge is not enabled"));
    assert_eq!(hosted.origin_log().len(), 1);
}

#[test]
fn a_branch_the_hooks_gate_rejects_never_reaches_a_change_request() {
    let hosted = Hosted::new("{publication: change-open, approvals: required}");
    hosted.world.install_pre_push(
        &hosted.checkout,
        "echo 'the gate rejected this' >&2; exit 1",
    );
    let token = hosted.change("feature/ungated", "feat: add the thing");

    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("rejected by the merge path"));

    // The gate stands between the branch and the host: no ref, no change request.
    assert!(hosted
        .world
        .git_raw(
            &hosted.origin,
            &["rev-parse", "--verify", "feature/ungated"]
        )
        .status
        .code()
        .is_some_and(|code| code != 0));
    assert!(hosted.world.events_of(&token, "change-opened").is_empty());
    assert!(!hosted.world.path("gh-state/pr-1.env").exists());
}

#[test]
fn a_local_identity_cannot_be_asked_to_open_a_change_request() {
    let world = World::new();
    let origin = world.bare_origin("localish");
    let checkout = world.clone_of(&origin, "localish");
    world
        .onevcs()
        .args(["register", &checkout.to_string_lossy()])
        .assert()
        .success();
    configure_rules(
        &world,
        "version: 1\nrules: []\n\
         default: {publication: change-open, approvals: required}\n",
    );

    let assert = world
        .onevcs()
        .args(["session", "open", "localish", "--branch", "feature/nowhere"])
        .assert()
        .success();
    let token = token_of(&assert.get_output().stdout);
    let worktree = worktree_of(&assert.get_output().stdout);
    world.commit_file(&worktree, "one.txt", "one\n", "feat: add the thing");

    world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("is not a hosted repository"))
        .stderr(predicate::str::contains(
            "local identity publishes with local-direct",
        ));
    // Refused before anything is pushed. An identity with no host is a policy nobody
    // can honour, so putting the branch on a remote first would be work done for a
    // publication that cannot happen — and the refusal would arrive with the branch
    // already there, reading as a merge path nobody could verify.
    assert_eq!(
        world.git(
            &origin,
            &[
                "for-each-ref",
                "--format=%(objectname)",
                "refs/heads/feature/nowhere",
            ],
        ),
        "",
        "nothing reached the origin"
    );
}

#[test]
fn a_check_named_the_way_an_option_is_spelled_still_yields_its_log() {
    let hosted = Hosted::new(AUTOMATED);
    // A host is free to name a check anything, `-x` included, and this build used to
    // read that as a name it could not address — on the premise that the program
    // fetching the log would take it for an option of its own. It never sees it: a
    // check's name is matched against the names the host itself reported, and the
    // job's *id* is what the log is then asked for by.
    hosted.world.host_checks(&[Check {
        name: "-x",
        status: "completed",
        conclusion: Some("success"),
        required: true,
    }]);
    hosted
        .world
        .host_log("-x", "the oddly named job printed this\n");
    let token = hosted.change("feature/oddly-named", "feat: add the oddly gated thing");

    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains("merged at"))
        // Nothing refused the name, so nothing is recorded logless and nothing is
        // said about it on stderr.
        .stderr(predicate::str::contains("is recorded without its log").not());

    let checks = hosted.world.events_of(&token, "change-check");
    let reported = checks
        .iter()
        .find(|event| event["payload"]["name"] == "-x")
        .expect("the oddly named check is still reported");
    let id = reported["artifacts"][0]["id"]
        .as_str()
        .expect("the oddly named check carries its log");
    hosted
        .world
        .onevcs()
        .args(["artifact", "cat", id])
        .assert()
        .success()
        .stdout(predicate::str::contains("the oddly named job printed this"));
}

#[test]
fn a_repository_that_declares_no_required_check_is_not_read_as_having_passed() {
    // The shape of an unprotected repository: its checks run and pass, and nothing
    // declares any of them blocking. That is the answer, not a failure to answer —
    // `gh pr checks --required` says so in as many words — and the publication then
    // waits for the required check nobody declared rather than merging on the
    // strength of a check that vouches for nothing.
    let hosted = Hosted::new(AUTOMATED);
    hosted.world.host_checks(&[Check {
        name: "advisory",
        status: "completed",
        conclusion: Some("success"),
        required: false,
    }]);
    let token = hosted.change("feature/unprotected", "feat: add the unprotected thing");

    hosted
        .world
        .onevcs()
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1")
        .args(["publish", &token])
        .assert()
        .code(1)
        .stderr(predicate::str::contains(
            "the host declared no required check on it at all",
        ));
    assert_eq!(hosted.origin_log().len(), 1);

    // It was still reported, carrying the host's own answer about whether it blocks.
    let checks = hosted.world.events_of(&token, "change-check");
    assert_eq!(checks[0]["payload"]["name"], "advisory");
    assert_eq!(checks[0]["payload"]["required"], false);
}

#[test]
fn a_change_request_the_host_reports_no_checks_on_is_bounded_rather_than_merged() {
    // A change request whose checks have not appeared yet — the first seconds of
    // every real one. Nothing is asked about which of them block the merge, because
    // there are none to ask about.
    let hosted = Hosted::new(AUTOMATED);
    hosted.world.host_checks(&[]);
    let token = hosted.change("feature/checkless", "feat: add the checkless thing");

    hosted
        .world
        .onevcs()
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1")
        .args(["publish", &token])
        .assert()
        .code(1)
        .stderr(predicate::str::contains(
            "the host declared no required check on it at all",
        ));
    assert_eq!(hosted.origin_log().len(), 1);
    assert!(hosted.world.events_of(&token, "change-check").is_empty());
}

#[test]
fn a_check_whose_job_the_host_will_not_name_is_recorded_rather_than_undoing_the_merge() {
    // The log of a check is not the check: a host that reports the check and then
    // will not say where it ran leaves the publication standing, and says why there
    // is no log on stderr rather than in an artifact that would read as the log.
    // Two ways it can decline, because they are two different answers and an
    // operator has to be told which one: the check run names no address at all, or
    // its details URL is not a job of this repository's Actions — a run's page, a
    // third-party CI's own job page, another repository's job, or a job page whose run or
    // job is not a number. The log is asked for by the job its own details URL names, so
    // none is answered by searching for some other run of that name.
    let not_a_job = "names no job of acme-corp/hosted's GitHub Actions";
    for (shape, reason) in [
        ("no-job", "reports no job for check"),
        ("jobless-link", not_a_job),
        ("foreign-job", not_a_job),
        ("other-repository-job", not_a_job),
        ("unnumbered-run", not_a_job),
        ("unnumbered-job", not_a_job),
    ] {
        let hosted = Hosted::new(AUTOMATED);
        hosted.world.host_checks(&[Check {
            name: "gate",
            status: "completed",
            conclusion: Some("success"),
            required: true,
        }]);
        hosted.world.answer_malformed(shape);
        let token = hosted.change(
            &format!("feature/{shape}"),
            &format!("feat: add the {shape} thing"),
        );

        hosted
            .world
            .onevcs()
            .args(["publish", &token])
            .assert()
            .success()
            .stdout(predicate::str::contains("merged at"))
            .stderr(predicate::str::contains("could not produce a log"))
            .stderr(predicate::str::contains(reason));

        assert!(
            hosted
                .world
                .host_calls()
                .iter()
                .all(|call| !call.contains("/actions/jobs/")),
            "{shape}: no job's log was asked for"
        );
        let checks = hosted.world.events_of(&token, "change-check");
        assert!(
            checks[0]["artifacts"]
                .as_array()
                .expect("an array")
                .is_empty(),
            "{shape}: a log the host would not produce is no artifact: {}",
            checks[0]
        );
    }
}
