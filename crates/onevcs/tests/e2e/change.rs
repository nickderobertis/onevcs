//! A session's own change request, after it exists: opened as a draft the session
//! holds, read back, described, and readied — the way a worker in a session
//! worktree types it.
//!
//! Everything here drives the compiled binary against real git and a real bare
//! origin, through the same substituted `gh` every hosted journey in this suite
//! uses. The host is what records what each call was given, so what a description
//! reached is asserted off the host's own record rather than off what was typed.

// llmlint: ignore-file[e2e_not_mocked] the remote host's own decisioning — which
// change requests exist, whether one is a draft, what its description is — is the one
// boundary an offline, credential-free gate cannot drive, and `world.rs` installs a
// program that answers it as `gh`. Nothing else is substituted: the origin is a real
// bare repository, the session a real clone and worktree, and every publication a real
// `git push`.

use predicates::prelude::*;
use serde_json::Value;

use crate::host::{hosted_stack, squash_the_change_below, Hosted, DIRECT, OPEN, REVIEWED};
use crate::lifecycle::local_direct;
use crate::publish_branch::stderr_of;

/// A description of the shape a closeout writes: several lines of Markdown, a
/// blank line, and a trailing newline — the bytes that have to survive whole.
const EVIDENCE: &str = "## What\n\nThe work, and the CI run at https://ci.example/run/7 that \
                        proves it.\n\n## Why\n\nBecause the reviewer reads this.\n";

/// What `onevcs change show TOKEN --json` answers, as the object a consumer parses.
fn shown(hosted: &Hosted, token: &str) -> Value {
    let assert = hosted
        .world
        .onevcs()
        .args(["change", "show", token, "--json"])
        .assert()
        .success();
    serde_json::from_slice(&assert.get_output().stdout)
        .expect("`onevcs change show --json` prints one JSON value")
}

/// What `onevcs status TOKEN --json` answers.
fn status(hosted: &Hosted, token: &str) -> Value {
    let assert = hosted
        .world
        .onevcs()
        .args(["status", token, "--json"])
        .assert()
        .success();
    serde_json::from_slice(&assert.get_output().stdout).expect("one JSON object")
}

#[test]
fn a_session_opens_its_draft_describes_it_readies_it_and_lands_it() {
    // The whole journey the worker types, in order: the draft it holds while it
    // works, the description it finishes off once it has evidence, the read that
    // shows what it wrote, the lift, and the landing.
    let hosted = Hosted::new(REVIEWED);
    let token = hosted.change("feature/held", "feat: add the held thing");

    // Nothing is open yet, and the read says so — as a line, and as `null`.
    hosted
        .world
        .onevcs()
        .args(["change", "show", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains("no open change request"));
    assert_eq!(shown(&hosted, &token), Value::Null);

    // The draft, held by the session with the default sentence.
    hosted
        .world
        .onevcs()
        .args(["publish", &token, "--draft"])
        .assert()
        .success()
        .stdout(predicate::str::contains("open as a draft"));
    let create = hosted
        .world
        .host_calls()
        .into_iter()
        .find(|call| call.starts_with("pr create"))
        .expect("the host was asked to open the change request");
    assert!(
        create.contains("--draft"),
        "the create call asked for a draft: {create}"
    );
    let drafted = hosted.world.events_of(&token, "change-drafted");
    assert_eq!(drafted.len(), 1, "{drafted:?}");
    assert_eq!(drafted[0]["payload"]["kind"], "held");
    assert_eq!(drafted[0]["phase"], "review");
    assert!(
        drafted[0]["payload"]["because"]
            .as_str()
            .expect("the one line a person reads")
            .contains("holding it as a draft while its work is still being made"),
        "the default reason says what a held draft is: {drafted:?}"
    );
    // The session stays open: the worker is still in its worktree.
    let report = status(&hosted, &token);
    assert_eq!(report["session"]["state"], "open");
    assert_eq!(report["publication"]["held_as_draft"], true);
    assert_eq!(report["publication"]["draft"]["kind"], "held");
    assert!(report["publication"].get("described").is_none());

    // The read: the change request as the host holds it, with no body yet.
    let before = shown(&hosted, &token);
    assert_eq!(before["url"], "https://github.com/acme-corp/hosted/pull/1");
    assert_eq!(before["id"], "1");
    assert_eq!(before["base"], "main");
    assert_eq!(before["draft"], true);
    assert_eq!(before["title"], "feat: add the held thing");
    assert_eq!(before["body"], "");

    // The description, from a file, with the title left alone; what is printed is the
    // change as it stands after the write.
    let evidence = hosted.world.path("evidence.md");
    std::fs::write(&evidence, EVIDENCE).expect("a body file");
    let assert = hosted
        .world
        .onevcs()
        .args([
            "change",
            "describe",
            &token,
            "--body-file",
            &evidence.to_string_lossy(),
            "--json",
        ])
        .assert()
        .success();
    let described: Value =
        serde_json::from_slice(&assert.get_output().stdout).expect("one JSON object");
    assert_eq!(described["body"], EVIDENCE);
    assert_eq!(described["title"], "feat: add the held thing");
    assert_eq!(described["draft"], true, "describing does not lift");
    // The host was handed exactly those bytes, as a file, with no title.
    assert_eq!(hosted.world.change_request_body(1), EVIDENCE);
    let edit = hosted
        .world
        .host_calls()
        .into_iter()
        .find(|call| call.starts_with("pr edit"))
        .expect("the host was asked to edit the change request");
    assert!(
        edit.contains("--body-file") && !edit.contains("--title"),
        "the body travels as a file and no title was sent: {edit}"
    );
    // The record names the body's artifact, and the artifact is the body.
    let events = hosted.world.events_of(&token, "change-described");
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["phase"], "review");
    assert_eq!(events[0]["payload"]["id"], "1");
    assert!(events[0]["payload"].get("title").is_none());
    let artifact = events[0]["payload"]["artifact"]
        .as_str()
        .expect("the artifact id")
        .to_owned();
    hosted
        .world
        .onevcs()
        .args(["artifact", "cat", &artifact])
        .assert()
        .success()
        .stdout(EVIDENCE);
    // …and `status` names the write.
    let report = status(&hosted, &token);
    assert_eq!(report["publication"]["described"]["artifact"], artifact);
    assert!(report["publication"]["described"].get("title").is_none());
    hosted
        .world
        .onevcs()
        .args(["status", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains("held as draft by the host: yes"))
        .stdout(predicate::str::contains("draft reason: held —"))
        .stdout(predicate::str::contains(format!(
            "described: {}, body as artifact {artifact}",
            report["publication"]["described"]["at"]
                .as_str()
                .expect("a stamp")
        )));

    // A second description replaces the title as well, and says so.
    hosted
        .world
        .onevcs()
        .args([
            "change",
            "describe",
            &token,
            "--body",
            "## What\n\nFinished.\n",
            "--title",
            "feat: add the held thing, finished",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "title: feat: add the held thing, finished",
        ))
        .stdout(predicate::str::contains("  Finished."));
    assert_eq!(
        hosted.world.change_request_body(1),
        "## What\n\nFinished.\n"
    );
    let events = hosted.world.events_of(&token, "change-described");
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(
        events[1]["payload"]["title"],
        "feat: add the held thing, finished"
    );
    assert_eq!(
        status(&hosted, &token)["publication"]["described"]["title"],
        "feat: add the held thing, finished"
    );

    // The lift, as a verb: the host is asked once, the record says so, and a second
    // lift asks nothing and records nothing.
    hosted
        .world
        .onevcs()
        .args(["change", "ready", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains("draft: no (open for review)"));
    assert_eq!(
        hosted
            .world
            .host_calls()
            .iter()
            .filter(|call| call.starts_with("pr ready"))
            .count(),
        1
    );
    assert_eq!(hosted.world.events_of(&token, "draft-lifted").len(), 1);
    hosted
        .world
        .onevcs()
        .args(["change", "ready", &token, "--json"])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"draft\":false"));
    assert_eq!(
        hosted
            .world
            .host_calls()
            .iter()
            .filter(|call| call.starts_with("pr ready"))
            .count(),
        1,
        "a change that is not a draft is asked for nothing"
    );
    assert_eq!(hosted.world.events_of(&token, "draft-lifted").len(), 1);
    let report = status(&hosted, &token);
    assert_eq!(report["publication"]["held_as_draft"], false);
    assert!(
        report["publication"].get("draft").is_none(),
        "nothing holds it now: {report}"
    );
    assert_eq!(report["session"]["state"], "open", "a lift lands nothing");

    // The landing: a publication carrying no reason adopts the change request and
    // lands it under the policy, and the session closes with it.
    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "change request open at https://github.com/acme-corp/hosted/pull/1",
        ));
    assert_eq!(
        hosted
            .world
            .host_calls()
            .iter()
            .filter(|call| call.starts_with("pr create"))
            .count(),
        1,
        "one change request throughout"
    );
    assert_eq!(status(&hosted, &token)["session"]["state"], "closed");
    assert_eq!(
        shown(&hosted, &token)["body"],
        "## What\n\nFinished.\n",
        "the description the session wrote is what the reviewer reads"
    );
}

#[test]
fn a_held_draft_is_republished_and_lifted_by_the_reasonless_publication() {
    // The other closeout: no `change ready` at all. A second `publish --draft` pushes
    // the work and adopts the draft, and the `publish` with no reason lifts it and
    // lands it in one step — which is what the consumer's closeout types.
    let hosted = Hosted::new(OPEN);
    let token = hosted.change("feature/relifted", "feat: add the relifted thing");
    hosted
        .world
        .onevcs()
        .args([
            "publish",
            &token,
            "--draft",
            "--draft-reason",
            "gathering the evidence",
        ])
        .assert()
        .success();
    let drafted = hosted.world.events_of(&token, "change-drafted");
    assert_eq!(drafted[0]["payload"]["because"], "gathering the evidence");
    assert_eq!(status(&hosted, &token)["session"]["state"], "open");

    // More work in the still-open worktree, then the draft again.
    let worktree = status(&hosted, &token)["session"]["worktree"]
        .as_str()
        .expect("the session's worktree")
        .to_owned();
    hosted.world.commit_file(
        std::path::Path::new(&worktree),
        "two.txt",
        "two\n",
        "feat: more of the relifted thing",
    );
    hosted
        .world
        .onevcs()
        .args(["publish", &token, "--draft"])
        .assert()
        .success()
        .stdout(predicate::str::contains("open as a draft"));
    assert_eq!(
        hosted.branch_on_origin("feature/relifted").as_deref(),
        Some(
            hosted
                .world
                .git(
                    std::path::Path::new(&worktree),
                    &["rev-parse", "feature/relifted"]
                )
                .trim()
        ),
        "the branch was pushed"
    );
    assert_eq!(
        hosted
            .world
            .host_calls()
            .iter()
            .filter(|call| call.starts_with("pr create"))
            .count(),
        1,
        "the draft was adopted rather than opened again"
    );
    assert_eq!(hosted.world.events_of(&token, "change-drafted").len(), 2);
    assert!(hosted.world.events_of(&token, "draft-lifted").is_empty());
    assert_eq!(status(&hosted, &token)["session"]["state"], "open");

    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains("change request open at"));
    assert_eq!(hosted.world.events_of(&token, "draft-lifted").len(), 1);
    assert_eq!(
        hosted
            .world
            .host_calls()
            .iter()
            .filter(|call| call.starts_with("pr ready"))
            .count(),
        1
    );
    assert_eq!(shown(&hosted, &token)["draft"], false);
    assert_eq!(status(&hosted, &token)["session"]["state"], "closed");
}

/// What one call asked the host about the change request `hosted` publishes, from the
/// `from`-th call on: its listings by head, its views of what it says or whether it is
/// a draft, and its repository's visibility probes.
#[derive(Debug, PartialEq, Eq)]
struct Reads {
    lists: usize,
    views: usize,
    probes: usize,
}

fn reads_since(hosted: &Hosted, from: usize) -> Reads {
    let calls: Vec<String> = hosted.world.host_calls().into_iter().skip(from).collect();
    Reads {
        lists: calls
            .iter()
            .filter(|call| call.contains("/pulls?head="))
            .count(),
        // A change request read by its number for its draft state or description: every
        // such read that is not the first half of a reading of its checks.
        views: (0..calls.len())
            .filter(|&at| {
                calls[at].contains("/pulls/")
                    && !calls
                        .get(at + 1)
                        .is_some_and(|next| next.contains("/check-runs?per_page"))
            })
            .count(),
        probes: calls
            .iter()
            .filter(|call| *call == "api repos/acme-corp/hosted --include")
            .count(),
    }
}

#[test]
fn a_change_request_a_call_adopts_or_reads_is_read_once_and_its_visibility_probed_once() {
    // A review round republishes and reads each draft it reworks, and each of those
    // read the change request several times over — a listing by head, then a view of
    // its title and body, then one of its draft state — where the listing can answer
    // all three in the one query.
    let hosted = Hosted::new(OPEN);
    let token = hosted.change("feature/reread", "feat: add the reread thing");
    hosted
        .world
        .onevcs()
        .args(["publish", &token, "--draft"])
        .assert()
        .success();
    let worktree = std::path::PathBuf::from(
        status(&hosted, &token)["session"]["worktree"]
            .as_str()
            .expect("the session's worktree"),
    );

    // The session reading its own change request: one listing, and nothing viewed.
    let before = hosted.world.host_calls().len();
    let read = shown(&hosted, &token);
    assert_eq!(
        reads_since(&hosted, before),
        Reads {
            lists: 1,
            views: 0,
            probes: 0
        }
    );
    assert_eq!(read["url"], "https://github.com/acme-corp/hosted/pull/1");
    assert_eq!(read["draft"], true);
    assert_eq!(read["title"], "feat: add the reread thing");
    assert_eq!(read["body"], "");

    // A held draft republished over it: one listing on each side of the push — the
    // one before it refuses a change open for review before anything is pushed, the
    // one after it sees whether a person lifted or closed the draft while the push
    // ran — no view, and one visibility probe.
    hosted.world.commit_file(
        &worktree,
        "two.txt",
        "two\n",
        "feat: more of the reread thing",
    );
    let before = hosted.world.host_calls().len();
    hosted
        .world
        .onevcs()
        .args(["publish", &token, "--draft"])
        .assert()
        .success()
        .stdout(predicate::str::contains("open as a draft"));
    assert_eq!(
        reads_since(&hosted, before),
        Reads {
            lists: 2,
            views: 0,
            probes: 1
        }
    );
    assert_eq!(hosted.world.events_of(&token, "change-drafted").len(), 2);
    assert_eq!(
        hosted.branch_on_origin("feature/reread").as_deref(),
        Some(hosted.world.git(&worktree, &["rev-parse", "HEAD"]).trim()),
        "the republication pushed"
    );

    // The publication that adopts it: one listing, no view of what the listing
    // already said, and one visibility probe — and the same landing as ever.
    let before = hosted.world.host_calls().len();
    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "change request open at https://github.com/acme-corp/hosted/pull/1",
        ));
    assert_eq!(
        reads_since(&hosted, before),
        Reads {
            lists: 1,
            views: 0,
            probes: 1
        }
    );
    assert_eq!(hosted.world.events_of(&token, "draft-lifted").len(), 1);
    assert_eq!(
        hosted
            .world
            .host_calls()
            .iter()
            .filter(|call| call.starts_with("pr create"))
            .count(),
        1,
        "the draft was adopted rather than opened again"
    );

    // Once written to, the change request is read afresh: a description reads it back
    // with one view, its draft state beside its title and body.
    let evidence = hosted.world.path("evidence.md");
    std::fs::write(&evidence, EVIDENCE).expect("a body file");
    let before = hosted.world.host_calls().len();
    let assert = hosted
        .world
        .onevcs()
        .args([
            "change",
            "describe",
            &token,
            "--body-file",
            &evidence.to_string_lossy(),
            "--json",
        ])
        .assert()
        .success();
    let described: Value =
        serde_json::from_slice(&assert.get_output().stdout).expect("one JSON object");
    assert_eq!(described["body"], EVIDENCE);
    assert_eq!(described["draft"], false, "the publication lifted it");
    assert_eq!(
        reads_since(&hosted, before),
        Reads {
            lists: 1,
            views: 1,
            probes: 1
        }
    );
}

/// Make change request 1 a draft again, and rewrite its body, as a person on the host
/// would — between two reads somebody made of it.
fn changed_on_the_host(hosted: &Hosted, body: &str) {
    let state = hosted.world.path("gh-state");
    let _ = std::fs::remove_file(state.join("ready-1"));
    std::fs::write(state.join("pr-1.body"), format!("{body}\n")).expect("the host's record");
}

#[test]
fn a_listing_answers_reads_inside_its_own_operation_and_never_a_later_one() {
    let hosted = Hosted::new(OPEN);
    let token = hosted.change("feature/listed", "feat: add the listed thing");
    hosted
        .world
        .onevcs()
        .args(["publish", &token, "--draft"])
        .assert()
        .success();

    // Inside one operation: `change ready` over the held draft answers its draft check
    // from the listing, lifts it, and — the lift being a write — reads the change back
    // with one view rather than from what was listed before it.
    let before = hosted.world.host_calls().len();
    let assert = hosted
        .world
        .onevcs()
        .args(["change", "ready", &token, "--json"])
        .assert()
        .success();
    let readied: Value =
        serde_json::from_slice(&assert.get_output().stdout).expect("one JSON object");
    assert_eq!(readied["draft"], false, "read back after the lift");
    assert_eq!(
        reads_since(&hosted, before),
        Reads {
            lists: 1,
            views: 1,
            probes: 0
        }
    );

    // An answer is spent by the read it answers: over a change that is not a draft,
    // the lift's check takes the listed draft state, and the report's own read of it
    // asks the host again.
    let before = hosted.world.host_calls().len();
    hosted
        .world
        .onevcs()
        .args(["change", "ready", &token])
        .assert()
        .success();
    assert_eq!(
        reads_since(&hosted, before),
        Reads {
            lists: 1,
            views: 1,
            probes: 0
        }
    );

    // A `GitHub` a caller holds and reuses for reads of its own is never answered from
    // a listing it made earlier: the host moved in between, and every read sees it.
    use onevcs::RemoteHost;
    std::env::set_var("ONEVCS_GH", hosted.world.path("bin/gh"));
    std::env::set_var("ONEVCS_FAKE_GH_STATE", hosted.world.path("gh-state"));
    let host = onevcs::GitHub::new("acme-corp/hosted").expect("a repository");
    let change = host
        .find_changes("feature/listed", "main")
        .expect("the host lists")
        .into_iter()
        .next()
        .expect("the change is open");
    changed_on_the_host(&hosted, "rewritten by a person");
    let before = hosted.world.host_calls().len();
    assert!(
        host.is_draft(&change).expect("draft state"),
        "the draft state as the host now holds it, not as it was listed"
    );
    assert_eq!(
        host.change_description(&change)
            .expect("a description")
            .body,
        "rewritten by a person"
    );
    assert_eq!(reads_since(&hosted, before).views, 2, "both asked the host");
    // A clone is the same host and starts with nothing read.
    let cloned = host.clone();
    assert_eq!(cloned, host, "a host is its repository");
    assert!(cloned.is_draft(&change).expect("draft state"));
    assert_eq!(reads_since(&hosted, before).views, 3);
}

/// One `GitHub`, handed out for every repository, as an embedding caller that keeps a
/// host for its whole process does.
struct OneGitHub(std::sync::Arc<onevcs::GitHub>);

impl onevcs::Hosting for OneGitHub {
    fn for_repo(&self, _slug: &str) -> onevcs::Result<Box<dyn onevcs::RemoteHost>> {
        Ok(Box::new(SharedGitHub(std::sync::Arc::clone(&self.0))))
    }
}

/// The one `GitHub`, answering every method a `change` verb asks exactly as it does.
struct SharedGitHub(std::sync::Arc<onevcs::GitHub>);

impl onevcs::RemoteHost for SharedGitHub {
    fn authenticated_user(&self) -> onevcs::Result<String> {
        self.0.authenticated_user()
    }
    fn open_change(&self, req: onevcs::ChangeSpec) -> onevcs::Result<onevcs::ChangeRequest> {
        self.0.open_change(req)
    }
    fn find_changes(&self, head: &str, base: &str) -> onevcs::Result<Vec<onevcs::ChangeRequest>> {
        self.0.find_changes(head, base)
    }
    fn change_checks(&self, cr: &onevcs::ChangeRequest) -> onevcs::Result<onevcs::ChangeChecks> {
        self.0.change_checks(cr)
    }
    fn check_log(
        &self,
        cr: &onevcs::ChangeRequest,
        check: &onevcs::Check,
    ) -> onevcs::Result<onevcs::ArtifactId> {
        self.0.check_log(cr, check)
    }
    fn merge(
        &self,
        cr: &onevcs::ChangeRequest,
        policy: onevcs::MergePolicy,
    ) -> onevcs::Result<onevcs::MergeOutcome> {
        self.0.merge(cr, policy)
    }
    fn is_draft(&self, cr: &onevcs::ChangeRequest) -> onevcs::Result<bool> {
        self.0.is_draft(cr)
    }
    fn change_description(
        &self,
        cr: &onevcs::ChangeRequest,
    ) -> onevcs::Result<onevcs::Description> {
        self.0.change_description(cr)
    }
    fn describe_change(
        &self,
        cr: &onevcs::ChangeRequest,
        title: Option<&str>,
        body: &str,
    ) -> onevcs::Result<()> {
        self.0.describe_change(cr, title, body)
    }
    fn ready_for_review(&self, cr: &onevcs::ChangeRequest) -> onevcs::Result<()> {
        self.0.ready_for_review(cr)
    }
    fn visibility(&self) -> onevcs::Result<onevcs::Visibility> {
        self.0.visibility()
    }
    fn required_checks_on(&self, base: &str) -> onevcs::Result<onevcs::RequiredChecks> {
        self.0.required_checks_on(base)
    }
}

#[test]
fn one_github_reused_across_operations_never_answers_one_from_anothers_listing() {
    // An embedding caller keeps one `GitHub` for its whole process. An operation that
    // listed the change request and then stopped — a title the repository's hook turns
    // down, after the listing — leaves what it listed behind on that host; neither the
    // caller's own next read of it nor its next operation may be answered from it.
    let hosted = Hosted::new(OPEN);
    let token = hosted.change("feature/shared", "feat: add the shared thing");
    hosted
        .world
        .onevcs()
        .args(["publish", &token, "--draft"])
        .assert()
        .success();
    hosted
        .world
        .onevcs()
        .args(["change", "ready", &token])
        .assert()
        .success();
    let worktree = std::path::PathBuf::from(
        status(&hosted, &token)["session"]["worktree"]
            .as_str()
            .expect("the session's worktree"),
    );
    hosted.world.install_commit_msg(&worktree, "exit 1");
    crate::honesty::inhabit(&hosted.world);
    let github =
        std::sync::Arc::new(onevcs::GitHub::new("acme-corp/hosted").expect("a repository"));
    let hosting = OneGitHub(std::sync::Arc::clone(&github));
    let providers = onevcs::Providers {
        vcs: onevcs::Providers::real().vcs,
        hosting: &hosting,
    };
    let session = onevcs::SessionToken(token.clone());

    let before = hosted.world.host_calls().len();
    let refused = onevcs::describe_change(
        &providers,
        &session,
        &onevcs::ChangeDescription {
            title: Some(crate::library::subject("feat: a title the hook turns down")),
            body: "never written".to_owned(),
            term_scope: Default::default(),
        },
    );
    assert!(
        refused.is_err(),
        "the hook turned the title down: {refused:?}"
    );
    assert_eq!(
        reads_since(&hosted, before).lists,
        1,
        "the premise: the stopped operation listed the change request"
    );

    // The host moves: a person drafts it again and rewrites its body.
    changed_on_the_host(&hosted, "rewritten by a person");

    use onevcs::RemoteHost;
    let change = onevcs::ChangeRequest {
        id: onevcs::ChangeId("1".to_owned()),
        url: onevcs::Url::parse("https://github.com/acme-corp/hosted/pull/1").expect("a URL"),
        head_sha: onevcs::Sha(String::new()),
        base: "main".to_owned(),
    };
    let before = hosted.world.host_calls().len();
    assert!(
        github.is_draft(&change).expect("draft state"),
        "the caller's own read sees the host, not the stopped operation's listing"
    );
    assert_eq!(
        github
            .change_description(&change)
            .expect("a description")
            .body,
        "rewritten by a person"
    );
    assert_eq!(reads_since(&hosted, before).views, 2);

    // And the next operation over the same host reads the change as it now stands.
    let read = onevcs::session_change(&providers, &session)
        .expect("the host answers")
        .expect("the change is open");
    assert!(read.draft);
    assert_eq!(read.body, "rewritten by a person");
}

#[test]
fn a_change_request_with_no_body_reads_as_an_empty_description_whichever_read_answers() {
    // GitHub answers a pull request with no body as `null`. That is a body with nothing
    // in it, read the same by the listing that finds the change request and by a read
    // of the change request on its own — never a description the host would not give.
    let hosted = Hosted::new(OPEN);
    let token = hosted.change("feature/bodiless", "feat: add the bodiless thing");
    hosted
        .world
        .onevcs()
        .args(["publish", &token, "--draft"])
        .assert()
        .success();
    crate::honesty::inhabit(&hosted.world);
    let providers = onevcs::Providers::real();
    let listed = onevcs::session_change(&providers, &onevcs::SessionToken(token.clone()))
        .expect("the host answers")
        .expect("the change is open");
    assert_eq!(listed.body, "", "{listed:?}");

    use onevcs::RemoteHost;
    let github = onevcs::GitHub::new("acme-corp/hosted").expect("a repository");
    let read = github
        .change_description(&onevcs::ChangeRequest {
            id: onevcs::ChangeId("1".to_owned()),
            url: onevcs::Url::parse("https://github.com/acme-corp/hosted/pull/1").expect("a URL"),
            head_sha: onevcs::Sha(String::new()),
            base: "main".to_owned(),
        })
        .expect("a description");
    assert_eq!(read.body, "");
    assert_eq!(read.title, "feat: add the bodiless thing");
    assert!(
        hosted
            .world
            .host_calls()
            .last()
            .is_some_and(|call| call.contains("/pulls/1 ")),
        "the change request was read on its own: {:?}",
        hosted.world.host_calls()
    );
}

#[test]
fn what_blocks_a_merge_is_read_once_an_operation_and_afresh_in_the_next() {
    // A publication reads what blocks a merge into its base once — for its watch's
    // declaration and for every reading of its checks alike — and a host kept for the
    // whole process does not answer a later read from it after the requirement moves.
    let hosted = Hosted::new(OPEN);
    // Running at the first reading and green from the second, so it is read twice.
    hosted.world.host_checks(&[crate::world::Check {
        name: "gate",
        status: "in_progress",
        conclusion: None,
        required: true,
    }]);
    hosted.world.host_checks_after(
        1,
        &[crate::world::Check {
            name: "gate",
            status: "completed",
            conclusion: Some("success"),
            required: true,
        }],
    );
    hosted.world.host_requires_on("main", &["gate"]);
    let token = hosted.change("feature/required", "feat: add the required thing");
    crate::honesty::inhabit(&hosted.world);
    let github =
        std::sync::Arc::new(onevcs::GitHub::new("acme-corp/hosted").expect("a repository"));
    let hosting = OneGitHub(std::sync::Arc::clone(&github));
    let providers = onevcs::Providers {
        vcs: onevcs::Providers::real().vcs,
        hosting: &hosting,
    };
    onevcs::publish(
        &providers,
        &onevcs::SessionToken(token.clone()),
        &onevcs::PublishRequest::default(),
    )
    .expect("the publication runs");
    let calls = hosted.world.host_calls();
    let readings = calls
        .iter()
        .filter(|call| call.contains("/check-runs?per_page"))
        .count();
    let rules = calls
        .iter()
        .filter(|call| call.contains("/rules/branches/main"))
        .count();
    assert!(
        readings >= 2,
        "the checks were read more than once: {calls:?}"
    );
    assert_eq!(rules, 1, "and what blocks the merge once: {calls:?}");

    hosted.world.host_requires_on("main", &["gate", "lint"]);
    use onevcs::RemoteHost;
    let required = github.required_checks_on("main").expect("the host answers");
    assert_eq!(
        required.checks.into_iter().collect::<Vec<_>>(),
        ["gate", "lint"],
        "the next read is the host's, not the finished publication's"
    );
}

/// A held draft whose push runs a `pre-push` hook that does `move` to change request 1
/// on the host while the push is in flight, answering how the publication ended and what
/// it read.
fn republished_while_the_host_moves(
    hosted: &Hosted,
    token: &str,
    change: &str,
) -> (std::process::Output, Reads) {
    let state = hosted.world.path("gh-state");
    let worktree = std::path::PathBuf::from(
        status(hosted, token)["session"]["worktree"]
            .as_str()
            .expect("the session's worktree"),
    );
    hosted.world.install_pre_push(
        &worktree,
        &format!("touch '{}'", state.join(change).display()),
    );
    hosted.world.commit_file(
        &worktree,
        "two.txt",
        "two\n",
        "feat: more of the raced thing",
    );
    let before = hosted.world.host_calls().len();
    let output = hosted
        .world
        .onevcs()
        .args(["publish", token, "--draft"])
        .output()
        .expect("onevcs runs");
    (output, reads_since(hosted, before))
}

#[test]
fn a_held_draft_republication_reads_again_after_its_push_and_sees_the_host_move() {
    // Why a held draft's republication reads its change request on both sides of the
    // push rather than once: the read before it refuses a change open for review before
    // anything is pushed, and only the read after it can see a person lift or close the
    // draft while the push ran — which a single read would report as still held.
    for (moved, then) in [("ready-1", "lifted"), ("closed-1", "closed")] {
        let hosted = Hosted::new(OPEN);
        let token = hosted.change("feature/raced", "feat: add the raced thing");
        hosted
            .world
            .onevcs()
            .args(["publish", &token, "--draft"])
            .assert()
            .success();
        let (output, reads) = republished_while_the_host_moves(&hosted, &token, moved);
        // The premise: the host moved while the push ran.
        assert!(hosted.world.path("gh-state").join(moved).exists(), "{then}");
        // Two listings, one each side of the push, and no view of the change request
        // they found; a new draft opened in its place is asked whether it is one.
        let views = match then {
            "lifted" => 0,
            _ => 1,
        };
        assert_eq!((reads.lists, reads.views), (2, views), "{then}");
        let printed = String::from_utf8_lossy(&output.stdout);
        let refused = String::from_utf8_lossy(&output.stderr);
        let opened = hosted
            .world
            .host_calls()
            .iter()
            .filter(|call| call.starts_with("pr create"))
            .count();
        match then {
            // The lifted draft is open for review now, and the publication says so
            // rather than reporting it held.
            "lifted" => {
                assert_eq!(output.status.code(), Some(1), "{then}: {printed}{refused}");
                assert!(
                    refused.contains("https://github.com/acme-corp/hosted/pull/1")
                        && refused.contains("open for review"),
                    "{then}: {refused}"
                );
                assert!(!printed.contains("open as a draft"), "{then}: {printed}");
                assert_eq!(opened, 1, "{then}: no second draft was opened");
            }
            // The closed draft is gone, so the work is held as a new draft.
            _ => {
                assert!(output.status.success(), "{then}: {refused}");
                assert!(
                    printed.contains("https://github.com/acme-corp/hosted/pull/2")
                        && printed.contains("open as a draft"),
                    "{then}: {printed}"
                );
                assert_eq!(opened, 2, "{then}: a second draft was opened");
            }
        }
    }
}

#[test]
fn a_held_draft_over_a_change_open_for_review_is_refused_before_anything_is_pushed() {
    // A change the host holds open for review can land, so asking to hold it back
    // as a draft is refused — before the push, spelled for the held kind.
    let hosted = Hosted::new(OPEN);
    let token = hosted.change("feature/reviewed", "feat: add the reviewed thing");
    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success();
    let worktree = status(&hosted, &token)["session"]["worktree"]
        .as_str()
        .expect("the session's worktree")
        .to_owned();
    hosted.world.commit_file(
        std::path::Path::new(&worktree),
        "two.txt",
        "two\n",
        "feat: more of the reviewed thing",
    );
    let pushed = hosted.branch_on_origin("feature/reviewed");

    let assert = hosted
        .world
        .onevcs()
        .args(["publish", &token, "--draft", "--draft-reason", "not yet"])
        .assert()
        .code(2);
    let refused = stderr_of(&assert);
    assert!(
        refused.contains("open for review") && refused.contains("held by the session"),
        "the refusal names the state and the held kind: {refused}"
    );
    assert!(
        refused.contains("not yet"),
        "and the session's own reason: {refused}"
    );
    assert_eq!(
        hosted.branch_on_origin("feature/reviewed"),
        pushed,
        "nothing reached the remote"
    );
    // The first publication's own draft, awaiting its checks, is the only draft ever
    // recorded: nothing recorded the held reason the refused one asked for.
    let drafted = hosted.world.events_of(&token, "change-drafted");
    assert!(
        drafted
            .iter()
            .all(|event| event["payload"]["kind"] == "awaiting-checks"),
        "{drafted:?}"
    );
}

#[test]
fn a_held_draft_is_refused_by_name_under_local_direct() {
    // The policy that opens no change request cannot hold one as a draft, and says
    // so before anything is fetched or pushed.
    let hosted = Hosted::new(&local_direct());
    let token = hosted.change("feature/local", "feat: add the local thing");
    let assert = hosted
        .world
        .onevcs()
        .args(["publish", &token, "--draft"])
        .assert()
        .code(2);
    let refused = stderr_of(&assert);
    assert!(
        refused.contains("local-direct") && refused.contains("held by the session"),
        "the refusal names the policy and the held kind: {refused}"
    );
    assert!(
        hosted.branch_on_origin("feature/local").is_none(),
        "nothing was pushed"
    );
    assert!(
        hosted.world.host_calls().is_empty(),
        "nothing reached a host"
    );
}

#[test]
fn the_draft_options_and_the_body_options_are_refused_where_they_are_typed_wrongly() {
    // Each refusal is by name, before the session is loaded, and names the way
    // through — so an operator meets a sentence rather than a usage screen.
    let hosted = Hosted::new(REVIEWED);
    let token = hosted.change("feature/typed", "feat: add the typed thing");

    let assert = hosted
        .world
        .onevcs()
        .args(["publish", &token, "--draft-reason", "held"])
        .assert()
        .code(2);
    let refused = stderr_of(&assert);
    assert!(
        refused.contains("--draft-reason")
            && refused.contains(&format!(
                "onevcs publish {token} --draft --draft-reason TEXT"
            )),
        "a reason with no draft to hold names the option that holds one: {refused}"
    );
    assert!(hosted.world.host_calls().is_empty());

    // A reason that would not render as itself is refused where it is typed.
    hosted
        .world
        .onevcs()
        .args(["publish", &token, "--draft", "--draft-reason", "two\nlines"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("control character"));
    hosted
        .world
        .onevcs()
        .args(["publish", &token, "--draft", "--draft-reason", ""])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("names none"));
    assert!(hosted.world.host_calls().is_empty());

    // A description is a body: none is refused naming both ways to hand one over,
    // and both are refused exactly as `publish` refuses them.
    let assert = hosted
        .world
        .onevcs()
        .args(["change", "describe", &token])
        .assert()
        .code(2);
    let refused = stderr_of(&assert);
    assert!(
        refused.contains(&format!("onevcs change describe {token} --body-file PATH"))
            && refused.contains(&format!("onevcs change describe {token} --body TEXT")),
        "no body names both ways to hand one over: {refused}"
    );
    let evidence = hosted.world.path("evidence.md");
    std::fs::write(&evidence, EVIDENCE).expect("a body file");
    let assert = hosted
        .world
        .onevcs()
        .args([
            "change",
            "describe",
            &token,
            "--body",
            "typed",
            "--body-file",
            &evidence.to_string_lossy(),
        ])
        .assert()
        .code(2);
    let refused = stderr_of(&assert);
    assert!(
        refused.contains("--body and --body-file both name the body")
            && refused.contains(&format!(
                "onevcs change describe {token} --body-file {}",
                evidence.display()
            )),
        "two bodies name the one to keep: {refused}"
    );

    // …and a description of a session with no change request is refused naming the
    // publication that opens one, and opens nothing on the way.
    let assert = hosted
        .world
        .onevcs()
        .args(["change", "describe", &token, "--body", "typed"])
        .assert()
        .code(2);
    let refused = stderr_of(&assert);
    assert!(
        refused.contains("no open change request")
            && refused.contains(&format!("onevcs publish {token} --draft")),
        "{refused}"
    );
    hosted
        .world
        .onevcs()
        .args(["change", "ready", &token])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("no open change request"));
    assert!(
        !hosted
            .world
            .host_calls()
            .iter()
            .any(|call| call.starts_with("pr create") || call.starts_with("pr edit")),
        "nothing opened or edited a change request: {:?}",
        hosted.world.host_calls()
    );
}

#[test]
fn a_described_title_the_repositorys_commit_msg_hook_refuses_never_reaches_the_host() {
    // The squash subject a change-auto merge lands under, judged by the repository's
    // own hook exactly as a publication's is — through the session's own clone, which
    // carries the checkout's hook configuration.
    let hosted = Hosted::new(REVIEWED);
    hosted.world.install_commit_msg(
        &hosted.checkout,
        "case \"$(head -n1 \"$1\")\" in feat:*|fix:*) exit 0 ;; *) echo 'only feat and fix release here' >&2; exit 3 ;; esac",
    );
    let token = hosted.change("feature/judged", "feat: add the judged thing");
    hosted
        .world
        .onevcs()
        .args(["publish", &token, "--draft"])
        .assert()
        .success();

    let assert = hosted
        .world
        .onevcs()
        .args([
            "change",
            "describe",
            &token,
            "--body",
            "## What\n\nDescribed.\n",
            "--title",
            "docs: the judged thing",
        ])
        .assert()
        .code(1);
    let refused = stderr_of(&assert);
    assert!(
        refused.contains("commit-msg hook")
            && refused.contains("docs: the judged thing")
            && refused.contains("only feat and fix release here"),
        "the refusal names the hook, the title, and what the hook said: {refused}"
    );
    assert!(
        !hosted
            .world
            .host_calls()
            .iter()
            .any(|call| call.starts_with("pr edit")),
        "nothing reached the host"
    );
    assert!(hosted
        .world
        .events_of(&token, "change-described")
        .is_empty());

    hosted
        .world
        .onevcs()
        .args([
            "change",
            "describe",
            &token,
            "--body",
            "## What\n\nDescribed.\n",
            "--title",
            "feat: the judged thing, described",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "title: feat: the judged thing, described",
        ));
    assert_eq!(hosted.world.events_of(&token, "change-described").len(), 1);
}

#[test]
fn a_host_that_will_not_describe_or_will_not_say_what_it_holds_is_reported_as_such() {
    // Two things the host can decline, and neither may be read as an answer: a write
    // it refused is not a description this crate recorded, and a read that came back
    // without the body is not a change request with an empty one.
    let hosted = Hosted::new(REVIEWED);
    let token = hosted.change("feature/declined", "feat: add the declined thing");
    hosted
        .world
        .onevcs()
        .args(["publish", &token, "--draft"])
        .assert()
        .success();

    hosted.world.refuse_to_describe();
    let assert = hosted
        .world
        .onevcs()
        .args([
            "change",
            "describe",
            &token,
            "--body",
            "## What\n\nDeclined.\n",
        ])
        .assert()
        .code(2);
    let refused = stderr_of(&assert);
    assert!(
        refused.contains("declines to edit"),
        "what the host said reaches the operator: {refused}"
    );
    assert!(
        hosted
            .world
            .events_of(&token, "change-described")
            .is_empty(),
        "a description the host refused is not recorded as written"
    );
    assert_eq!(hosted.world.change_request_body(1), "");

    hosted.world.answer_malformed("no-description");
    let assert = hosted
        .world
        .onevcs()
        .args(["change", "show", &token])
        .assert()
        .code(2);
    let refused = stderr_of(&assert);
    assert!(
        refused.contains("without its body"),
        "a host that will not say what the change request says is a refusal, not an \
         empty description: {refused}"
    );
}

#[test]
fn a_stacked_session_whose_root_carries_the_stack_names_one_change_request_throughout() {
    // The amendment's rule, driven whole: a session cut from the change below it,
    // whose change below has since squash-merged onto the root, is published as a
    // draft — which moves it onto the root — and then read, described, readied and
    // landed. The session's own record still names the branch below as its base, so
    // every one of the four verbs has to resolve the base the way `publish` did
    // rather than read it off the record: one change request, into the root, named
    // by all of them.
    let hosted = Hosted::new(REVIEWED);
    let (token, _worktree) = hosted_stack(&hosted, "feature/filter");
    squash_the_change_below(&hosted, true);

    // Before the draft, nothing is open — into the root or anywhere else.
    assert_eq!(shown(&hosted, &token), Value::Null);

    hosted
        .world
        .onevcs()
        .args(["publish", &token, "--draft"])
        .assert()
        .success()
        .stdout(predicate::str::contains("open as a draft"));
    let drafted = hosted.world.events_of(&token, "change-drafted");
    assert_eq!(drafted.len(), 1, "{drafted:?}");
    assert_eq!(
        drafted[0]["payload"]["base"], "main",
        "the draft is opened against the root the change was replayed onto: {drafted:?}"
    );
    assert_eq!(drafted[0]["payload"]["kind"], "held");
    assert_eq!(status(&hosted, &token)["session"]["state"], "open");

    // The read names that change request and its resolved base, not the branch the
    // session was opened against.
    let before = shown(&hosted, &token);
    assert_eq!(before["url"], "https://github.com/acme-corp/hosted/pull/1");
    assert_eq!(before["base"], "main");
    assert_eq!(before["draft"], true);
    // …and `status` names that same change request, asked of the host about the
    // same resolved base rather than one derived a second way.
    let report = status(&hosted, &token);
    assert_eq!(
        report["publication"]["change_url"], before["url"],
        "{report}"
    );
    assert_eq!(report["publication"]["held_as_draft"], true, "{report}");

    // The description reaches the same change request, and its record names the
    // same base.
    let assert = hosted
        .world
        .onevcs()
        .args(["change", "describe", &token, "--body", EVIDENCE, "--json"])
        .assert()
        .success();
    let described: Value =
        serde_json::from_slice(&assert.get_output().stdout).expect("one JSON object");
    assert_eq!(
        described["url"],
        "https://github.com/acme-corp/hosted/pull/1"
    );
    assert_eq!(described["base"], "main");
    assert_eq!(described["body"], EVIDENCE);
    assert_eq!(hosted.world.change_request_body(1), EVIDENCE);
    let events = hosted.world.events_of(&token, "change-described");
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["payload"]["base"], "main");

    // The lift, on the same change request.
    hosted
        .world
        .onevcs()
        .args(["change", "ready", &token, "--json"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "\"url\":\"https://github.com/acme-corp/hosted/pull/1\"",
        ))
        .stdout(predicate::str::contains("\"draft\":false"));
    assert_eq!(hosted.world.events_of(&token, "draft-lifted").len(), 1);

    // …and the landing publication adopts it rather than opening a second one.
    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "change request open at https://github.com/acme-corp/hosted/pull/1",
        ));
    assert_eq!(
        hosted
            .world
            .host_calls()
            .iter()
            .filter(|call| call.starts_with("pr create"))
            .count(),
        1,
        "one change request throughout"
    );
    assert_eq!(status(&hosted, &token)["session"]["state"], "closed");
    assert_eq!(shown(&hosted, &token)["base"], "main");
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
fn status_names_the_change_request_change_show_answers_for_a_stacked_session() {
    // The rule is a property of the session rather than of four verbs: `status`,
    // asked of the token or of the branch its record holds, names the change request
    // `change show` answers — the one `publish` opened, into the base it resolved.
    // A stacked session whose change below is still open is where a second
    // derivation shows: its publication targets the branch below, and a `status`
    // that derived the base on its own — off the root — would ask the host about a
    // change request nobody opened and report the host holding nothing.
    let hosted = Hosted::new(REVIEWED);
    // What moves the draft onto the root once the change below lands.
    let _moves = hosted.world.serve_reviews("acme-corp/hosted");
    let (token, _worktree) = hosted_stack(&hosted, "feature/filter");

    hosted
        .world
        .onevcs()
        .args(["publish", &token, "--draft"])
        .assert()
        .success()
        .stdout(predicate::str::contains("open as a draft"));
    let drafted = hosted.world.events_of(&token, "change-drafted");
    assert_eq!(drafted.len(), 1, "{drafted:?}");
    assert_eq!(
        drafted[0]["payload"]["base"], "feature/engine",
        "the draft is opened against the change below while that is still open: {drafted:?}"
    );

    let change = shown(&hosted, &token);
    assert_eq!(change["url"], "https://github.com/acme-corp/hosted/pull/1");
    assert_eq!(change["base"], "feature/engine");
    assert_eq!(change["draft"], true);

    for reference in [token.as_str(), "feature/filter"] {
        let report = status(&hosted, reference);
        assert_eq!(
            report["publication"]["change_url"], change["url"],
            "`status {reference}` names the change request `change show` answers: {report}"
        );
        assert_eq!(
            report["publication"]["held_as_draft"], true,
            "…and asked the host about that one, so it says the host holds it as a draft: \
             {report}"
        );
        assert_eq!(report["publication"]["draft"]["kind"], "held");
        assert_eq!(
            report["publication"]["state"], "open",
            "a change request the host holds open is not one closed without landing: {report}"
        );
    }

    // The change below lands and the session's next publication moves onto the
    // root; `status` follows the same resolution there, before and after.
    squash_the_change_below(&hosted, true);
    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success();
    let moved = shown(&hosted, &token);
    assert_eq!(moved["base"], "main");
    assert_eq!(moved["url"], change["url"], "the one change request, moved");
    let change = moved;
    let report = status(&hosted, &token);
    assert_eq!(
        report["publication"]["change_url"], change["url"],
        "{report}"
    );
    // A reasonless publication adopts the held draft as awaiting its checks, and on
    // this team identity — change-open, approvals required — green keeps it a draft
    // for its user's review rather than lifting it, which is what stands now.
    assert_eq!(report["publication"]["held_as_draft"], true, "{report}");
    assert_eq!(
        report["publication"]["draft"],
        serde_json::json!({"kind": "kept-for-review", "checks": "passed"}),
        "{report}"
    );
}

#[test]
fn status_of_a_stacked_session_whose_target_cannot_be_resolved_does_not_ask_about_another() {
    // The one computation can refuse: a stacked record names the commit its branch
    // was cut from, and a clone that no longer has it cannot say which commits are
    // the change below's. `status` then does not fall back to asking the host about
    // some other change request — that would be the second derivation the rule
    // forbids — but says, where the host's own refusals are said, why it was not
    // asked, naming the session.
    let hosted = Hosted::new(REVIEWED);
    let (token, _worktree) = hosted_stack(&hosted, "feature/filter");
    hosted
        .world
        .onevcs()
        .args(["publish", &token, "--draft"])
        .assert()
        .success();
    let clone = status(&hosted, &token)["session"]["clone"]
        .as_str()
        .expect("the session's clone")
        .to_owned();
    std::fs::remove_dir_all(&clone).expect("the clone is removable");

    let report = status(&hosted, &token);
    assert_eq!(
        report["checks"]["state"], "unavailable",
        "the host was not asked: {report}"
    );
    let because = report["checks"]["because"].as_str().unwrap_or_default();
    assert!(
        because.contains(&format!(
            "session {token} publishes into could not be resolved"
        )) && because.contains("does not have it"),
        "the section says why, naming the session and what the clone lacks: {because}"
    );
    assert_eq!(
        report["publication"]["held_as_draft"],
        Value::Null,
        "{report}"
    );
}

/// A session continuing `branch` with one more commit on it, as a rework is opened:
/// the token, after committing `file` in its worktree.
fn reworked(hosted: &Hosted, branch: &str, file: &str, subject: &str) -> String {
    let assert = hosted
        .world
        .onevcs()
        .args(["session", "open", "hosted", "--branch", branch])
        .assert()
        .success();
    let stdout = assert.get_output().stdout.clone();
    let worktree = crate::world::worktree_of(&stdout);
    hosted
        .world
        .commit_file(&worktree, file, &format!("{file}\n"), subject);
    crate::world::token_of(&stdout)
}

/// What `onevcs status REFERENCE` prints for a person.
fn status_line(hosted: &Hosted, reference: &str) -> String {
    let assert = hosted
        .world
        .onevcs()
        .args(["status", reference])
        .assert()
        .success();
    String::from_utf8_lossy(&assert.get_output().stdout).into_owned()
}

#[test]
fn status_says_a_team_draft_is_held_for_review_and_follows_each_republication_of_it() {
    // A team identity — change-open, approvals required — keeps a green draft for its
    // user's review. `status` is what a person and a manager read to decide whether to
    // act, so it must say the draft is waiting for a reviewer rather than that its
    // checks are still running, and every later publication of the draft must report
    // its own record rather than the first one's.
    let hosted = Hosted::new(REVIEWED);
    let branch = "feature/reviewed";
    let token = hosted.change(branch, "feat: add the reviewed thing");
    let url = "https://github.com/acme-corp/hosted/pull/1";

    // While the required check runs, the draft is awaiting it — and the watch's bound
    // elapses with the check still running, so that is what stands.
    hosted.world.host_checks(&[crate::world::Check {
        name: "gate",
        status: "in_progress",
        conclusion: None,
        required: true,
    }]);
    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1")
        .assert()
        .failure();
    let report = status(&hosted, branch);
    assert_eq!(report["publication"]["change_url"], url, "{report}");
    assert_eq!(report["publication"]["held_as_draft"], true, "{report}");
    assert_eq!(
        report["publication"]["draft"],
        serde_json::json!({"kind": "awaiting-checks"}),
        "{report}"
    );
    assert!(
        status_line(&hosted, branch)
            .contains("draft reason: awaiting-checks — its required checks are still running"),
        "{}",
        status_line(&hosted, branch)
    );

    // Green: the same session publishes again, its watch settles, and the draft is kept
    // for review. That is what `status` says now, as JSON and as the line a person reads.
    let green = [crate::world::Check {
        name: "gate",
        status: "completed",
        conclusion: Some("success"),
        required: true,
    }];
    hosted.world.host_checks(&green);
    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "kept as a draft for its user's review",
        ));
    for reference in [branch, token.as_str()] {
        let report = status(&hosted, reference);
        assert_eq!(report["publication"]["held_as_draft"], true, "{report}");
        assert_eq!(
            report["publication"]["draft"],
            serde_json::json!({"kind": "kept-for-review", "checks": "passed"}),
            "green checks under approvals: required hold the draft for review: {report}"
        );
    }
    let said = status_line(&hosted, branch);
    assert!(
        said.contains(
            "draft reason: kept-for-review — required checks are green; held for a person's \
             review"
        ),
        "{said}"
    );
    assert!(
        !said.contains("still running"),
        "nothing is running, and the line must not say so: {said}"
    );
    let kept = hosted.world.events_of(&token, "draft-kept-for-review");
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0]["payload"]["checks"], "passed");

    // A rework that defers its checks pushes into the held draft and reads nothing of
    // them: `status` reports that republication — unchecked — and not the green the
    // first one saw.
    let deferred = reworked(
        &hosted,
        branch,
        "two.txt",
        "feat: rework the reviewed thing",
    );
    hosted
        .world
        .onevcs()
        .args(["publish", &deferred, "--defer-checks", "--adopt", url])
        .assert()
        .success()
        .stdout(predicate::str::contains("its checks were not read"));
    let drafted = hosted.world.events_of(&deferred, "change-drafted");
    assert_eq!(drafted.len(), 1, "{drafted:?}");
    assert_eq!(drafted[0]["payload"]["kind"], "kept-for-review");
    assert_eq!(drafted[0]["payload"]["checks"], "unchecked");
    // Such a record that says nothing of its checks is a gap, not a verdict; restored.
    // llmlint: ignore[tests_mirror_real_usage] This build's publication always writes a readable verdict, so a record from an older build or a damaged one can only reach the status reader's trust boundary by editing that field of a record a real publication wrote.
    let strip = |hosted: &Hosted, keep: bool| {
        rewrite_stream(hosted, &deferred, move |event| {
            if event["kind"] == "change-drafted" {
                if keep {
                    event["payload"]["checks"] = serde_json::json!("unchecked");
                } else {
                    event["payload"]
                        .as_object_mut()
                        .expect("a payload")
                        .remove("checks");
                }
            }
        });
    };
    strip(&hosted, false);
    assert!(status(&hosted, branch)["notes"]
        .to_string()
        .contains("records a draft whose reason cannot be read"),);
    strip(&hosted, true);
    for reference in [branch, deferred.as_str()] {
        let report = status(&hosted, reference);
        assert_eq!(report["publication"]["change_url"], url, "{report}");
        assert_eq!(
            report["publication"]["draft"],
            serde_json::json!({"kind": "kept-for-review", "checks": "unchecked"}),
            "the republication's own record stands, not the first publication's: {report}"
        );
    }
    assert!(
        status_line(&hosted, branch).contains(
            "draft reason: kept-for-review — republished without reading its checks; held for \
             a person's review"
        ),
        "{}",
        status_line(&hosted, branch)
    );

    // A rework that watches its checks reports its own verdict again: the one draft,
    // awaiting its checks and then kept for review once they are green.
    let watched = reworked(&hosted, branch, "three.txt", "feat: rework it once more");
    // The host reads the head from the push, so the watch sees this commit's checks.
    hosted.world.host_notices_the_push_after(0);
    hosted
        .world
        .onevcs()
        .args(["publish", &watched])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "kept as a draft for its user's review",
        ));
    assert_eq!(
        status(&hosted, branch)["publication"]["draft"],
        serde_json::json!({"kind": "kept-for-review", "checks": "passed"}),
    );
    assert_eq!(
        hosted
            .world
            .host_calls()
            .iter()
            .filter(|call| call.starts_with("pr create"))
            .count(),
        1,
        "every republication was of the one draft"
    );

    // A later lift still ends a draft held for review.
    hosted
        .world
        .onevcs()
        .args(["change", "ready", &watched])
        .assert()
        .success();
    let report = status(&hosted, branch);
    assert_eq!(report["publication"]["held_as_draft"], false, "{report}");
    assert!(
        report["publication"].get("draft").is_none(),
        "a lifted draft has no standing reason: {report}"
    );
}

fn rewrite_stream(hosted: &Hosted, token: &str, edit: impl Fn(&mut serde_json::Value)) {
    let stream = hosted
        .world
        .home()
        .join("streams")
        .join(format!("{token}.ndjson"));
    let rewritten = std::fs::read_to_string(&stream)
        .expect("the session wrote a stream")
        .lines()
        .map(|line| {
            let mut event: serde_json::Value = serde_json::from_str(line).expect("a record");
            edit(&mut event);
            format!("{event}\n")
        })
        .collect::<String>();
    std::fs::write(&stream, rewritten).expect("the stream is written back");
}

/// A clock that could not tell this stream's records apart: one stamp on all of them.
// llmlint: ignore[tests_mirror_real_usage] A millisecond tie between two records cannot be produced deterministically through any interface; only the stamps of records real publications wrote are rewritten here, because the tie is the state under test.
fn one_stamp(hosted: &Hosted, token: &str) {
    rewrite_stream(hosted, token, |event| {
        event["ts"] = serde_json::json!("2099-01-01T00:00:00.000Z");
    });
}

fn edit_kept(hosted: &Hosted, token: &str, edit: impl Fn(&mut serde_json::Value)) {
    rewrite_stream(hosted, token, |event| {
        if event["kind"] == "draft-kept-for-review" {
            edit(&mut event["payload"]);
        }
    });
}

#[test]
fn a_stream_orders_its_draft_records_by_sequence_when_its_clock_cannot() {
    // The fold follows what each stream wrote in the order it wrote it. These are the
    // real records of real publications, re-stamped to the one tie a millisecond clock
    // can produce, so only sequence is left to tell them apart.
    let hosted = Hosted::new(REVIEWED);
    let branch = "feature/relifted";
    let token = hosted.change(branch, "feat: add the relifted thing");
    let green = [crate::world::Check {
        name: "gate",
        status: "completed",
        conclusion: Some("success"),
        required: true,
    }];
    hosted.world.host_checks(&green);
    let publish = || {
        hosted
            .world
            .onevcs()
            .args(["publish", &token])
            .assert()
            .success();
    };
    publish();
    hosted
        .world
        .onevcs()
        .args(["change", "ready", &token])
        .assert()
        .success();

    // A person converts it back to a draft at the host, and the next publication runs
    // out of time on a pending check: `change-drafted` comes after the lift, at its stamp.
    std::fs::remove_file(hosted.world.path("gh-state/ready-1")).expect("the host held it ready");
    hosted.world.host_checks(&[crate::world::Check {
        name: "gate",
        status: "in_progress",
        conclusion: None,
        required: true,
    }]);
    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1")
        .assert()
        .failure();
    one_stamp(&hosted, &token);
    assert_eq!(
        status(&hosted, branch)["publication"]["draft"],
        serde_json::json!({"kind": "awaiting-checks"}),
    );

    // Green: `draft-kept-for-review` is the later record, at the same stamp.
    hosted.world.host_checks(&green);
    publish();
    one_stamp(&hosted, &token);
    assert_eq!(
        status(&hosted, branch)["publication"]["draft"],
        serde_json::json!({"kind": "kept-for-review", "checks": "passed"}),
    );

    // And the other order: the real lift is the later record, and it ends the draft.
    hosted
        .world
        .onevcs()
        .args(["change", "ready", &token])
        .assert()
        .success();
    one_stamp(&hosted, &token);
    let report = status(&hosted, branch);
    assert!(
        report["publication"].get("draft").is_none(),
        "a later lift ends a draft held for review: {report}"
    );
}

#[test]
fn a_kept_draft_record_reads_back_what_its_checks_field_says_and_names_what_it_cannot_read() {
    // Each state starts from the record a real publication wrote; only the field
    // under test differs, the way a record from another build differs from this one's.
    let hosted = Hosted::new(REVIEWED);
    let branch = "feature/kept";
    let token = hosted.change(branch, "feat: add the kept thing");
    hosted.world.host_checks(&[crate::world::Check {
        name: "gate",
        status: "completed",
        conclusion: Some("success"),
        required: true,
    }]);
    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success();

    // A build before the field wrote this event only once checks were green.
    // llmlint: ignore[tests_mirror_real_usage] This build's publication always writes a readable verdict, so a record from an older build or a damaged one can only reach the status reader's trust boundary by editing that field of a record a real publication wrote.
    edit_kept(&hosted, &token, |payload| {
        payload.as_object_mut().expect("a payload").remove("checks");
    });
    assert_eq!(
        status(&hosted, branch)["publication"]["draft"],
        serde_json::json!({"kind": "kept-for-review", "checks": "passed"}),
    );

    // Green with a skipped required check says so where a person reads it.
    // llmlint: ignore[tests_mirror_real_usage] No publication can write this verdict on a keep today, because a draft's settlement records only all-passed, so the reader's handling of the word can only be reached through the record's field.
    edit_kept(&hosted, &token, |payload| {
        payload["checks"] = serde_json::json!("passed-with-skipped");
    });
    assert_eq!(
        status(&hosted, branch)["publication"]["draft"],
        serde_json::json!({"kind": "kept-for-review", "checks": "passed-with-skipped"}),
    );
    let said = status_line(&hosted, branch);
    assert!(
        said.contains(
            "draft reason: kept-for-review — required checks are green, some of them skipped; \
             held for a person's review"
        ),
        "{said}"
    );

    // A value this build cannot read as a verdict is a gap, said out loud, never green.
    // llmlint: ignore[tests_mirror_real_usage] This build's publication always writes a readable verdict, so a record from an older build or a damaged one can only reach the status reader's trust boundary by editing that field of a record a real publication wrote.
    for unreadable in [
        serde_json::json!("very-green"),
        serde_json::json!(""),
        serde_json::Value::Null,
        serde_json::json!(7),
    ] {
        edit_kept(&hosted, &token, |payload| {
            payload["checks"] = unreadable.clone();
        });
        let report = status(&hosted, branch);
        assert_ne!(
            report["publication"]["draft"]["kind"], "kept-for-review",
            "{unreadable}: {report}"
        );
        assert!(
            report["notes"]
                .to_string()
                .contains("records a draft kept for review whose checks cannot be read"),
            "{unreadable}: {report}"
        );
    }
}

/// What `onevcs change show TOKEN` answers, as its line and as its JSON.
fn show_both(hosted: &Hosted, token: &str) -> (Vec<u8>, Value) {
    let line = hosted
        .world
        .onevcs()
        .args(["change", "show", token])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    (line, shown(hosted, token))
}

/// Close a landed session and retire its branch from every checkout and the origin,
/// holding `change show` to the same answer — line and JSON — at each step.
fn reads_alike_across_retirement(hosted: &Hosted, token: &str) {
    let landed = show_both(hosted, token);
    hosted
        .world
        .onevcs()
        .args(["session", "close", token])
        .assert()
        .success();
    assert_eq!(show_both(hosted, token), landed, "the close moves nothing");

    let (code, report) = crate::retire::verb(
        &hosted.world,
        &["retire", "feature/filter", "--repo", "hosted"],
    );
    assert_eq!(code, 0, "{report}");
    let retired = crate::retire::events(&hosted.world, "branch-retired");
    assert_eq!(retired.len(), 1, "the branch was retired: {report}");
    assert_eq!(retired[0]["payload"]["class"], "retirable", "{retired:?}");
    assert_eq!(hosted.branch_on_origin("feature/filter"), None);
    assert!(
        hosted
            .world
            .git(&hosted.checkout, &["branch", "--list", "feature/filter"])
            .trim()
            .is_empty(),
        "no checkout holds the branch any more"
    );

    assert_eq!(
        show_both(hosted, token),
        landed,
        "the read answers exactly what it answered before the branch was retired"
    );
}

#[test]
fn a_stacked_session_that_landed_and_whose_branch_was_retired_still_reads_its_change() {
    // Closeout's read, after the cleanup. A stacked session publishes while its change
    // below is still open, so its change request targets the branch below and the host
    // merges it there. Its record still names the commit it was cut from, so every read
    // of it resolves the stack — and once the branch is retired from the clone and the
    // origin, that resolution has nothing left to ask. The read must answer what it
    // answered before the branch went, rather than refuse, which is what turned a merged
    // change into a failed closeout.
    let hosted = Hosted::new(DIRECT);
    let (token, _worktree) = hosted_stack(&hosted, "feature/filter");
    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success();
    let merged = hosted.world.events_of(&token, "change-merged");
    assert_eq!(merged.len(), 1, "the change landed: {merged:?}");
    let opened = hosted.world.events_of(&token, "change-opened");
    assert_eq!(
        opened[0]["payload"]["base"], "feature/engine",
        "it landed onto the change below, so its record stays stacked: {opened:?}"
    );
    reads_alike_across_retirement(&hosted, &token);
}

#[test]
fn a_stacked_session_whose_base_already_carries_it_reads_after_retirement_on_that_proof() {
    // Nothing merged it: the very same work — the change below and this one — reached
    // the root by another hand, so this host recorded no landing at all. The retirement's proof — that the base
    // already holds the branch's content — is the only evidence the work landed, and it
    // is enough.
    let hosted = Hosted::new(REVIEWED);
    let (token, _worktree) = hosted_stack(&hosted, "feature/filter");
    let elsewhere = hosted.world.clone_of(&hosted.origin, "elsewhere");
    hosted.world.git(
        &elsewhere,
        &["merge", "-q", "--squash", "origin/feature/engine"],
    );
    std::fs::write(elsewhere.join("filter.txt"), "what it relays\n").expect("the same work");
    hosted.world.git(&elsewhere, &["add", "filter.txt"]);
    hosted.world.git(
        &elsewhere,
        &["commit", "-q", "-m", "feat: the engine and its filter"],
    );
    hosted
        .world
        .git(&elsewhere, &["push", "-q", "origin", "main"]);

    reads_alike_across_retirement(&hosted, &token);
    let retired = crate::retire::events(&hosted.world, "branch-retired");
    assert_eq!(
        retired[0]["payload"]["proof"]["kind"], "content-identical",
        "{retired:?}"
    );
    assert!(hosted.world.events_of(&token, "change-merged").is_empty());
    assert_eq!(shown(&hosted, &token), Value::Null);
}

#[test]
fn a_session_landed_with_no_change_request_reads_after_retirement_from_its_recorded_base() {
    // `local-direct` lands the branch with no change request, so no stream names a base
    // one was opened against: the base the session recorded is what its read resolves
    // once the branch is gone, and the host holds nothing open into it.
    let hosted = Hosted::new(&local_direct());
    let token = hosted.change("feature/filter", "feat: filter what the engine relays");
    hosted
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success();
    assert!(hosted.world.events_of(&token, "change-opened").is_empty());
    assert_eq!(
        hosted.origin_log()[0],
        "feat: filter what the engine relays",
        "the work landed on the base"
    );
    reads_alike_across_retirement(&hosted, &token);
    assert_eq!(shown(&hosted, &token), Value::Null);
}

#[test]
fn a_stacked_session_whose_branch_is_missing_and_never_landed_is_still_refused() {
    // The other half: a branch gone with no landing to answer for it is not something
    // the session's record can stand in for. Discarding it records a retirement — so
    // the session read takes its retired shortcut — but one that threw the work away
    // rather than proving it landed, and the read of its change request still refuses
    // rather than answering for a change nothing landed.
    let hosted = Hosted::new(DIRECT);
    let (token, _worktree) = hosted_stack(&hosted, "feature/filter");
    assert_eq!(shown(&hosted, &token), Value::Null);
    hosted
        .world
        .onevcs()
        .args(["session", "close", &token])
        .assert()
        .success();
    let (code, report) = crate::retire::verb(
        &hosted.world,
        &["reclaim", "feature/filter", "--repo", "hosted", "--discard"],
    );
    assert_eq!(code, 0, "{report}");
    let retired = crate::retire::events(&hosted.world, "branch-retired");
    assert_eq!(retired.len(), 1, "the branch was discarded: {report}");
    assert_ne!(retired[0]["payload"]["class"], "retirable", "{retired:?}");
    assert!(hosted.world.events_of(&token, "change-merged").is_empty());

    hosted
        .world
        .onevcs()
        .args(["change", "show", &token])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("feature/filter"));
}

#[test]
fn a_sessions_change_moved_onto_another_base_is_still_the_one_it_reads_and_describes() {
    let hosted = Hosted::new(REVIEWED);
    let token = hosted.change("feature/moved", "feat: add the moved thing");
    hosted
        .world
        .onevcs()
        .args(["publish", &token, "--draft"])
        .assert()
        .success();
    // Somebody moves it onto another base on the host, outside every verb here.
    hosted.world.person_retargets(1, "release");

    let shown_now = shown(&hosted, &token);
    assert_eq!(shown_now["id"], "1", "{shown_now:#}");
    assert_eq!(shown_now["base"], "release", "{shown_now:#}");
    assert_eq!(shown_now["draft"], true, "{shown_now:#}");

    let evidence = hosted.world.path("evidence.md");
    std::fs::write(&evidence, EVIDENCE).expect("a body file");
    let assert = hosted
        .world
        .onevcs()
        .args([
            "change",
            "describe",
            &token,
            "--body-file",
            &evidence.to_string_lossy(),
            "--json",
        ])
        .assert()
        .success();
    let described: Value =
        serde_json::from_slice(&assert.get_output().stdout).expect("one JSON object");
    assert_eq!(described["id"], "1", "{described:#}");
    assert_eq!(described["base"], "release", "{described:#}");
    assert_eq!(hosted.world.change_request_body(1), EVIDENCE);

    // A second open change request from the same head is refused by both reads, naming
    // each, rather than one of them being taken for the session's.
    hosted.world.on_the_host(&[
        "pr",
        "create",
        "--repo",
        "acme-corp/hosted",
        "--head",
        "feature/moved",
        "--base",
        "main",
        "--title",
        "feat: the moved thing, again",
        "--body",
        "",
    ]);
    for verb in [
        vec!["change", "show", &token],
        vec!["change", "describe", &token, "--body", "another"],
    ] {
        let output = hosted
            .world
            .onevcs()
            .args(&verb)
            .output()
            .expect("the binary runs");
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!output.status.success(), "{verb:?}: {said}");
        assert!(
            said.contains("https://github.com/acme-corp/hosted/pull/1")
                && said.contains("https://github.com/acme-corp/hosted/pull/2"),
            "{verb:?}: {said}"
        );
    }
    assert_eq!(hosted.world.change_request_body(1), EVIDENCE);
    assert_eq!(hosted.world.change_request_body(2), "");
}

#[test]
fn a_listing_with_no_base_or_one_that_is_no_branch_name_is_refused_rather_than_guessed() {
    let hosted = Hosted::new(REVIEWED);
    let token = hosted.change("feature/baseless", "feat: add the baseless thing");
    hosted
        .world
        .onevcs()
        .args(["publish", &token, "--draft"])
        .assert()
        .success();
    for (malformed, refusal) in [
        (
            "no-base",
            "GitHub listed change request 1 with no base branch",
        ),
        (
            "bad-base",
            "the base GitHub listed change request 1 into, \"not a..branch\" is a name git would \
             not accept",
        ),
    ] {
        hosted.world.answer_malformed(malformed);

        let output = hosted
            .world
            .onevcs()
            .args(["change", "show", &token])
            .output()
            .expect("the binary runs");
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{malformed}: {said}");
        assert!(said.contains(refusal), "{malformed}: {said}");
    }
}
