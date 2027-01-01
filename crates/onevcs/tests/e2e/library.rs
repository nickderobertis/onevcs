//! The typed library surface, driven the way a consumer embedding this crate
//! drives it.
//!
//! `onevcs publish` answers a process with an exit code and a sentence, and the
//! first consumer to embed this crate parsed the sentence — wrongly, and it
//! shipped. So the three operations it needs answer values instead:
//! [`onevcs::publish`] hands back a [`Publication`], [`onevcs::close_session`] the
//! session it released, and [`EventStream`] the envelopes one session wrote, each
//! attributed to it.
//!
//! Every operation here is proved **twice**: once through the providers next door,
//! and once on the real `Git` and the substituted `gh` every other journey in this
//! suite drives. Neither run is weakened for the other — the provided run really
//! opens a change request on the host it was handed, and the real run really
//! clones, commits, and pushes.
//!
//! Unix and in-process for the reasons `honesty.rs` gives: supplying an
//! implementation is something only a caller embedding the crate can do.

#![cfg(unix)]

// llmlint: ignore-file[e2e_not_mocked] half of what this module compares is by
// construction a supplied implementation — that is the seam under test, not a shortcut
// around it. The other half is real: a real bare origin, a real clone, a real `git push`,
// a real session record under a real state root, and the same substituted `gh` every
// journey in this suite uses.

use std::collections::BTreeSet;

use onevcs::rules::Approvals;
use onevcs::{
    ChangeId, ChangeRequest, Check, CheckSource, DraftReason, EventFilter, EventMatcher,
    EventStream, FailureKind, Git, GitHub, Holding, Hosting, Identity, Landed, MatchFields,
    MergeOutcome, MergePolicy, Phase, PhaseOf, Providers, PublishOutcome, PublishRequest,
    RemoteHost, Retention, Scope, Session, SessionRequest, SessionToken, Source, TargetName, Vcs,
    SOURCE_WORD,
};
use onevcs_testing::{HostState, MemoryHost, MemoryVcs, VcsState};

use crate::honesty::inhabit;
use crate::registry::configure_rules;
use crate::world::World;

/// A policy that opens a change request and leaves it open: the shortest path that
/// still reaches the host, and the one both backends are compared on.
const REVIEWED: &str = "{publication: change-open, approvals: required}";
/// A policy that opens a change request and leaves it open with no approval required:
/// green checks lift its draft to ready rather than keeping it for review, which is the
/// row a journey about *lifting* a draft needs.
const OPEN: &str = "{publication: change-open, approvals: none}";

/// A local-first policy, verified by the repository's own `pre-push` hook at the
/// publishing push and by nothing else.
const LOCAL: &str = "{publication: local-direct, approvals: none}";

/// A registered hosted repository, its origin, and the identity the registry
/// derived for it.
pub(crate) fn hosted(world: &World, rules: &str) -> (std::path::PathBuf, Identity) {
    let origin = world.bare_origin("hosted");
    let checkout = world.clone_of(&origin, "hosted");
    assert_eq!(
        onevcs::run_with(
            &<onevcs::cli::Cli as clap::Parser>::parse_from([
                "onevcs",
                "register",
                &checkout.to_string_lossy(),
                "--origin",
                "https://github.com/acme-corp/hosted.git",
            ]),
            Providers::real(),
        ),
        0,
        "the repository registers"
    );
    configure_rules(world, format!("version: 3\nrules: []\ndefault: {rules}\n"));
    (
        origin,
        Git.resolve_identity("hosted").expect("the identity"),
    )
}

/// A repository side that knows one identity and nothing else.
fn knowing(identity: &Identity) -> MemoryVcs {
    MemoryVcs::seeded(VcsState {
        identities: vec![identity.clone()],
        ..VcsState::default()
    })
}

/// One command line, run against these implementations.
fn run(args: &[&str], providers: Providers<'_>) -> u8 {
    onevcs::run_with(
        &<onevcs::cli::Cli as clap::Parser>::parse_from(args),
        providers,
    )
}

/// Run `act` with this process's standard error redirected, and hand back what it
/// wrote there.
pub(crate) fn stderr_of(act: impl FnOnce()) -> String {
    written_to(libc::STDERR_FILENO, act)
}

/// Run `act` with this process's standard output redirected, and hand back what it
/// wrote there.
pub(crate) fn stdout_of(act: impl FnOnce()) -> String {
    written_to(libc::STDOUT_FILENO, act)
}

/// Run `act` with one of this process's own standard descriptors redirected into a
/// file, and hand back what it received.
///
/// The commands under test take supplied implementations, which only a caller
/// embedding the crate can do — so there is no subprocess whose output the suite
/// could read, and what a user is shown has to be taken off this process's own
/// descriptor.
fn written_to(descriptor: i32, act: impl FnOnce()) -> String {
    let path = std::env::temp_dir().join(format!("onevcs-fd{descriptor}-{}", std::process::id()));
    let file = std::fs::File::create(&path).expect("a file to capture output in");
    let captured = {
        use std::os::fd::AsRawFd;
        // SAFETY: `dup`/`dup2` on one of this process's own standard descriptors,
        // restored before this scope ends. `file` keeps its descriptor alive across
        // the call, and both of Rust's standard streams are flushed by the `println!`
        // and `eprintln!` that write them, so what `act` wrote is in the file by the
        // time the original is put back.
        unsafe {
            let saved = libc::dup(descriptor);
            assert!(saved >= 0, "a standard descriptor can be duplicated");
            assert!(libc::dup2(file.as_raw_fd(), descriptor) >= 0);
            act();
            assert!(libc::dup2(saved, descriptor) >= 0);
            libc::close(saved);
        }
        std::fs::read_to_string(&path).expect("whatever was written there")
    };
    let _ = std::fs::remove_file(&path);
    captured
}

/// A title that can be a publication's subject.
pub(crate) fn subject(title: &str) -> onevcs::Subject {
    onevcs::Subject::try_from(title.to_owned()).expect("a usable title")
}

/// A session on `branch`, opened through whichever repository side is supplied.
pub(crate) fn open(vcs: &dyn Vcs, branch: &str) -> Session {
    vcs.open_session(SessionRequest {
        placement: onevcs::Placement::Shared,
        resume_bundle: None,
        worktree_of: None,
        repo: "hosted".to_owned(),
        branch: Some(branch.to_owned()),
        branch_name: None,
        branch_prefix: None,
        base: Some("main".to_owned()),
        execution_checkout: None,
        pool: None,
        overflow: None,
        labels: Default::default(),
        refuse_conflicts: false,
        caller_merges_base: false,
    })
    .expect("a session over the registered repository")
}

#[test]
fn a_publication_through_the_providers_answers_which_ending_it_reached() {
    let world = World::new();
    inhabit(&world);
    let (_origin, identity) = hosted(&world, REVIEWED);
    let vcs = knowing(&identity);
    let host = MemoryHost::new();
    let providers = Providers {
        vcs: &vcs,
        hosting: &host,
    };
    let session = open(&vcs, "feature/provided");

    let published = onevcs::publish(&providers, &session.token, &PublishRequest::default())
        .expect("the publication runs");
    // The ending is a case, not a sentence: this is exactly what the consumer that
    // parsed stdout could not do.
    let url = match &published.outcome {
        PublishOutcome::ChangeReviewDraft(url) => url.clone(),
        other => panic!("change-open must open a change request, not {other:?}"),
    };
    assert_eq!(published.policy, MergePolicy::ChangeOpen);
    assert_eq!(published.branch, "feature/provided");
    assert_eq!(published.session, session.token);
    // And the change request really is on the host that was handed over.
    let changes = host.state().changes;
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].url, url);
    assert_eq!(changes[0].base, "main");

    // Published again, the change it already opened is adopted rather than a second
    // one opened — a change request that is open has not landed, so the branch still
    // holds what the base does not.
    let again = onevcs::publish(&providers, &session.token, &PublishRequest::default())
        .expect("a second publication runs");
    assert_eq!(again.outcome, PublishOutcome::ChangeReviewDraft(url));
    assert_eq!(
        host.state().changes.len(),
        1,
        "the second publication adopts the change rather than opening another"
    );
}

#[test]
fn a_session_whose_change_has_landed_has_nothing_left_to_publish() {
    let world = World::new();
    inhabit(&world);
    let (_origin, identity) = hosted(&world, REVIEWED);
    let mut state = VcsState {
        identities: vec![identity],
        ..VcsState::default()
    };
    // Landed outright rather than left for review, so the second publication meets a
    // base that already carries the branch.
    state.policy = Some(MergePolicy::LocalDirect);
    let vcs = MemoryVcs::seeded(state);
    let host = MemoryHost::new();
    let providers = Providers {
        vcs: &vcs,
        hosting: &host,
    };
    let session = open(&vcs, "feature/landed");

    let landed = onevcs::publish(&providers, &session.token, &PublishRequest::default())
        .expect("the publication runs");
    assert!(
        matches!(landed.outcome, PublishOutcome::Merged { .. }),
        "{landed:?}"
    );

    let again = onevcs::publish(&providers, &session.token, &PublishRequest::default())
        .expect("a second publication runs");
    assert_eq!(again.outcome, PublishOutcome::NothingToPublish);
    assert!(
        host.state().changes.is_empty(),
        "nothing to publish asks the host for nothing"
    );
}

#[test]
fn a_publication_through_the_providers_reports_a_failure_as_an_outcome() {
    let world = World::new();
    inhabit(&world);
    // A hosted identity on a host this build does not speak for: the request is
    // well-formed and the seam behind it has no body, which is this repository's
    // own exit code 70 and never a refusal to start.
    let elsewhere = Identity::new("gitlab.com/acme-corp/widgets", "just check");
    let vcs = MemoryVcs::seeded(VcsState {
        identities: vec![elsewhere],
        ..VcsState::default()
    });
    let host = MemoryHost::new();
    let session = vcs
        .open_session(SessionRequest {
            placement: onevcs::Placement::Shared,
            resume_bundle: None,
            worktree_of: None,
            repo: "widgets".to_owned(),
            branch: Some("feature/elsewhere".to_owned()),
            branch_name: None,
            branch_prefix: None,
            base: Some("main".to_owned()),
            execution_checkout: None,
            pool: None,
            overflow: None,
            labels: Default::default(),
            refuse_conflicts: false,
            caller_merges_base: false,
        })
        .expect("a session");

    let published = onevcs::publish(
        &Providers {
            vcs: &vcs,
            hosting: &host,
        },
        &session.token,
        &PublishRequest::default(),
    )
    .expect("the publication runs and reports what stopped it");
    let PublishOutcome::Failed { kind, reason, .. } = &published.outcome else {
        panic!("a host nobody implemented must fail: {published:?}");
    };
    assert_eq!(*kind, FailureKind::NotImplemented);
    assert_eq!(kind.exit_code(), 70);
    assert!(reason.contains("not implemented"), "{reason}");
    assert!(
        host.state().changes.is_empty(),
        "nothing was opened against a host nobody speaks for"
    );
}

#[test]
fn the_command_says_nothing_about_a_branch_the_repository_side_never_held() {
    let world = World::new();
    inhabit(&world);
    // The same publication as above, reported by the command rather than returned:
    // a repository side with no execution checkout retains nothing, and the CLI
    // must then say nothing about one rather than name a path nobody has.
    let vcs = MemoryVcs::seeded(VcsState {
        identities: vec![Identity::new("gitlab.com/acme-corp/widgets", "just check")],
        ..VcsState::default()
    });
    let host = MemoryHost::new();
    let session = vcs
        .open_session(SessionRequest {
            placement: onevcs::Placement::Shared,
            resume_bundle: None,
            worktree_of: None,
            repo: "widgets".to_owned(),
            branch: Some("feature/unretained".to_owned()),
            branch_name: None,
            branch_prefix: None,
            base: Some("main".to_owned()),
            execution_checkout: None,
            pool: None,
            overflow: None,
            labels: Default::default(),
            refuse_conflicts: false,
            caller_merges_base: false,
        })
        .expect("a session");

    let mut code = 0;
    let told = stderr_of(|| {
        code = run(
            &["onevcs", "publish", &session.token.0],
            Providers {
                vcs: &vcs,
                hosting: &host,
            },
        );
    });

    assert_eq!(code, 70, "the seam behind it has no body");
    assert!(told.contains("not implemented"), "{told}");
    for absent in ["is preserved in", "refused branch"] {
        assert!(
            !told.contains(absent),
            "nothing may be claimed about a branch nobody held: {told}"
        );
    }
}

#[test]
fn following_a_provided_sessions_events_stops_when_that_session_closes() {
    let world = World::new();
    inhabit(&world);
    let (_origin, identity) = hosted(&world, REVIEWED);
    let vcs = knowing(&identity);
    let host = MemoryHost::new();
    let session = open(&vcs, "feature/followed");

    // `--follow` keeps reading until the session it follows has closed, and which
    // sessions are closed is the *supplied* side's answer — so a session no record
    // on disk describes is followed to its end rather than abandoned at the first
    // question this build's git cannot answer about it.
    let read = stdout_of(|| {
        std::thread::scope(|scope| {
            let following = scope.spawn(|| {
                run(
                    &["onevcs", "events", &session.token.0, "--follow"],
                    Providers {
                        vcs: &vcs,
                        hosting: &host,
                    },
                )
            });
            // The follower polls every 100ms, so closing after one interval is what
            // makes the closing event one it could only have read by carrying on.
            std::thread::sleep(std::time::Duration::from_millis(150));
            onevcs::close_session(
                &Providers {
                    vcs: &vcs,
                    hosting: &host,
                },
                &session.token,
            )
            .expect("the session closes");
            assert_eq!(following.join().expect("the follower thread"), 0);
        });
    });

    assert!(
        read.contains("session-opened"),
        "the events that already existed are written: {read}"
    );
    assert!(
        read.contains("session-closed"),
        "and it kept reading past them, until the supplied side said the session had \
         closed: {read}"
    );
}

#[test]
fn a_publication_through_the_providers_narrows_the_policy_and_refuses_to_widen_it() {
    let world = World::new();
    inhabit(&world);
    let (_origin, identity) = hosted(&world, OPEN);
    let mut state = VcsState {
        identities: vec![identity],
        ..VcsState::default()
    };
    // What the rules file answers the real implementation, stated: a provider has
    // no rules file to read one out of.
    state.policy = Some(MergePolicy::ChangeAuto);
    let vcs = MemoryVcs::seeded(state);
    let host = MemoryHost::new();
    let providers = Providers {
        vcs: &vcs,
        hosting: &host,
    };

    // More review than the repository asks for is a narrowing, and it is taken.
    let session = open(&vcs, "feature/narrowed");
    let published = onevcs::publish(
        &providers,
        &session.token,
        &PublishRequest {
            policy: Some(MergePolicy::ChangeOpen),
            title: Some(subject("feat: the narrowed thing")),
            body: None,
            draft: None,
            term_scope: Default::default(),
            defer_checks: false,
            adopt: None,
        },
    )
    .expect("the publication runs");
    assert_eq!(published.policy, MergePolicy::ChangeOpen);
    // Narrowed to `change-open` under an identity whose approvals are required, a
    // green change is kept for its own user's review.
    assert!(matches!(
        published.outcome,
        PublishOutcome::ChangeReviewDraft { .. }
    ));

    // Less is a widening, and no implementation may take it.
    let second = open(&vcs, "feature/widened");
    let refused = onevcs::publish(
        &providers,
        &second.token,
        &PublishRequest {
            policy: Some(MergePolicy::LocalDirect),
            title: None,
            body: None,
            draft: None,
            term_scope: Default::default(),
            defer_checks: false,
            adopt: None,
        },
    )
    .expect_err("a widening is refused rather than published");
    assert!(
        refused.to_string().contains("may narrow but never widen"),
        "{refused}"
    );
}

#[test]
fn a_publication_through_git_and_github_answers_the_same_typed_outcome() {
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, REVIEWED);
    world.install_fake_host(&origin);
    let session = open(&Git, "feature/real");
    world.commit_file(
        &session.worktree,
        "one.txt",
        "one\n",
        "feat: add the real thing",
    );

    let published = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("the publication runs");
    assert_eq!(published.policy, MergePolicy::ChangeOpen);
    assert_eq!(published.branch, "feature/real");
    let PublishOutcome::ChangeReviewDraft(url) = &published.outcome else {
        panic!("change-open must open a change request, not {published:?}");
    };
    // The URL the host answered, not one this journey composed.
    let opened = world.events_of(&session.token.0, "change-opened");
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0]["payload"]["url"], url.to_string());
}

#[test]
fn a_deferred_publication_this_host_has_no_record_of_the_draft_for_is_its_own_refusal() {
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, REVIEWED);
    world.install_fake_host(&origin);
    let session = open(&Git, "feature/deferred");
    world.commit_file(
        &session.worktree,
        "one.txt",
        "one\n",
        "feat: add the deferred thing",
    );
    let adopt = onevcs::Url::parse("https://github.com/acme-corp/hosted/pull/7").expect("a URL");

    let refused = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest {
            defer_checks: true,
            adopt: Some(adopt.clone()),
            ..PublishRequest::default()
        },
    )
    .expect_err("a draft nothing here records the head of is refused before the push");
    // Its own kind, so a caller falls back on exactly this — and the CLI still reads it
    // as invalid input, exit 2.
    assert!(
        matches!(&refused, onevcs::Error::UnrecordedChangeHead { change, .. } if *change == adopt.to_string()),
        "{refused:?}"
    );
    assert_eq!(FailureKind::of(&refused).exit_code(), 2);
    assert!(
        refused.to_string().starts_with("invalid input:"),
        "{refused}"
    );
    assert!(
        world.ledger().is_empty(),
        "no host call: {:#?}",
        world.ledger()
    );
    assert!(
        world
            .git_raw(
                &origin,
                &["rev-parse", "--verify", "refs/heads/feature/deferred"]
            )
            .status
            .code()
            != Some(0),
        "nothing was pushed"
    );
}

/// A registered hosted repository publishing under `rules`, with a session on it
/// carrying one commit — the setup every failure journey below shares.
///
/// The `pre-push` hook goes on before the session is opened, because that is when
/// the clone is given the checkout's hooks: one installed afterwards would sit in a
/// repository the publishing push never runs from.
fn ready_to_publish(world: &World, rules: &str, branch: &str, pre_push: &str) -> Session {
    let (origin, _identity) = hosted(world, rules);
    world.install_fake_host(&origin);
    world.install_pre_push(&world.path("hosted"), pre_push);
    let session = open(&Git, branch);
    world.commit_file(
        &session.worktree,
        "one.txt",
        "one\n",
        "feat: add the thing that will not land",
    );
    session
}

/// A host written against the six methods the approved contract fixed, and nothing
/// since: it opens and merges change requests and was never taught where one
/// landed.
#[derive(Debug)]
struct Earlier;

impl Hosting for Earlier {
    fn for_repo(&self, _slug: &str) -> onevcs::Result<Box<dyn RemoteHost>> {
        Ok(Box::new(Earlier))
    }
}

impl RemoteHost for Earlier {
    fn authenticated_user(&self) -> onevcs::Result<String> {
        Ok("tester".to_owned())
    }

    fn open_change(&self, req: onevcs::ChangeSpec) -> onevcs::Result<onevcs::ChangeRequest> {
        Ok(onevcs::ChangeRequest {
            id: ChangeId("1".to_owned()),
            url: onevcs::Url::parse("https://github.com/acme-corp/hosted/pull/1").expect("a URL"),
            head_sha: onevcs::Sha("0f1e2d3c4b5a".to_owned()),
            base: req.base,
        })
    }

    fn find_changes(&self, _: &str, _: &str) -> onevcs::Result<Vec<onevcs::ChangeRequest>> {
        Ok(Vec::new())
    }

    fn change_checks(&self, _: &onevcs::ChangeRequest) -> onevcs::Result<onevcs::ChangeChecks> {
        Ok(onevcs::ChangeChecks {
            // A supplied host that says which checks there are and not which commit
            // they are about, which is every host written against the surface before
            // a check carried one: the publication consults them as it always did.
            checks: vec![Check {
                name: "gate".to_owned(),
                status: "completed".to_owned(),
                conclusion: Some("success".to_owned()),
                required: true,
                head: None,
                url: None,
                started_at: None,
                completed_at: None,
            }],
            sources: [CheckSource::StatusChecks].into_iter().collect(),
        })
    }

    fn check_log(
        &self,
        _: &onevcs::ChangeRequest,
        _: &Check,
    ) -> onevcs::Result<onevcs::ArtifactId> {
        Ok(onevcs::ArtifactId("a-earlier".to_owned()))
    }

    fn merge(
        &self,
        _: &onevcs::ChangeRequest,
        _: MergePolicy,
    ) -> onevcs::Result<onevcs::MergeOutcome> {
        Ok(MergeOutcome::Queued)
    }
}

#[test]
fn a_host_that_queues_a_direct_merge_is_reported_as_queued_rather_than_as_landed() {
    // `change-direct` asks the host to land the change now, and GitHub either does
    // or refuses. A host with a merge queue of its own — GitLab's train, GitHub's
    // own merge queue — may instead take it and land it later, and that is neither
    // a merge nor a refusal. The publication says so: it answers `Queued` with the
    // change request to watch, and nothing here claims the base moved.
    //
    // Reached with the real repository side and a supplied host, because that is
    // the only combination that can express it: the answer is the host's, and the
    // git underneath is still real git against a real origin.
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, "{publication: change-direct, approvals: none}");
    world.install_fake_host(&origin);
    let session = open(&Git, "feature/queueing");
    world.commit_file(
        &session.worktree,
        "one.txt",
        "one\n",
        "feat: add the queueing thing",
    );

    // Its check names no commit, which is what every host written against the
    // surface before a check carried one reports — and such a check is consulted
    // exactly as it always was rather than holding the publication until its bound.
    let host = MemoryHost::seeded(HostState {
        authenticated_user: "tester".to_owned(),
        checks: [(
            ChangeId("1".to_owned()),
            vec![Check {
                name: "gate".to_owned(),
                status: "completed".to_owned(),
                conclusion: Some("success".to_owned()),
                required: true,
                head: None,
                url: None,
                started_at: None,
                completed_at: None,
            }],
        )]
        .into_iter()
        .collect(),
        merges: [(ChangeId("1".to_owned()), MergeOutcome::Queued)]
            .into_iter()
            .collect(),
        ..HostState::default()
    });
    let published = onevcs::publish(
        &Providers {
            vcs: &Git,
            hosting: &host,
        },
        &session.token,
        &PublishRequest::default(),
    )
    .expect("the publication runs");

    let PublishOutcome::Queued(url) = &published.outcome else {
        panic!("a queued merge is not a landing: {published:?}");
    };
    assert_eq!(
        published.outcome.describe(),
        format!("merge queued for {url}"),
        "and the rendering says the same thing the value does"
    );
    // It waited for the host's required check first — a direct merge asked for
    // against a check the host has already failed can only be refused.
    let checks = world.events_of(&session.token.0, "change-check");
    assert_eq!(checks.len(), 1, "{checks:?}");
    assert_eq!(checks[0]["payload"]["name"], "gate");
    assert!(
        world
            .events_of(&session.token.0, "change-merged")
            .is_empty(),
        "nothing may report a merge the host only queued"
    );
}

#[test]
fn the_checks_a_host_reports_say_which_of_its_sources_they_were_read_from() {
    // The one thing only a caller embedding the crate can see, and the thing a
    // caller deciding whether a change may merge has to know: whether it is looking
    // at every check on the change request or at GitHub Actions alone. The
    // credential decides that, so it travels with the answer.
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, REVIEWED);
    world.install_fake_host(&origin);
    world.host_checks(&[crate::world::Check {
        name: "gate",
        status: "completed",
        conclusion: Some("success"),
        required: true,
    }]);
    let session = open(&Git, "feature/sourced");
    world.commit_file(
        &session.worktree,
        "one.txt",
        "one\n",
        "feat: add the sourced thing",
    );
    onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("the publication runs");

    let host = GitHub::new("acme-corp/hosted").expect("a repository named owner/name");
    let changes = host
        .find_changes("feature/sourced", "main")
        .expect("the host lists its open change requests");
    let change = &changes[0];

    // A credential the repository allows to read its check runs reads the host's own
    // rollup, which is every check anything posted on the change request.
    let complete = host.change_checks(change).expect("the host's checks");
    assert!(complete.complete(), "{:?}", complete.sources);
    assert_eq!(
        complete.sources,
        [CheckSource::StatusChecks].into_iter().collect()
    );
    assert_eq!(complete.checks.len(), 1);
    assert!(complete.checks[0].required);
    // When the run started, as the host reported it: the run's own identity, which is
    // what tells a re-run from the run it replaced.
    assert_eq!(
        complete.checks[0].started_at.as_deref(),
        Some("2026-09-30T12:00:00Z")
    );

    // The same host under a fine-grained token: the rollup is refused, the Actions
    // API answers, and the answer says so rather than passing itself off as
    // everything. What a third-party integration posted is invisible to it, and
    // that is exactly what a caller needs to be able to tell.
    world.answer_malformed("actions-only");
    let actions = host
        .change_checks(change)
        .expect("the Actions API answers what the rollup would not");
    assert!(!actions.complete(), "{:?}", actions.sources);
    assert_eq!(
        actions.sources,
        [CheckSource::Actions, CheckSource::BranchRules]
            .into_iter()
            .collect()
    );
    assert_eq!(
        actions.checks, complete.checks,
        "the same checks, seen another way"
    );

    // A run queued and not started is reported with GitHub's zero time, and through
    // either source that is no start: every queued run shares it, so it is no run's
    // identity.
    for (shape, source) in [
        ("zero-start", CheckSource::StatusChecks),
        ("actions-only-zero-start", CheckSource::Actions),
    ] {
        world.answer_malformed(shape);
        let queued = host.change_checks(change).expect("the host's checks");
        assert!(queued.sources.contains(&source), "{shape}");
        assert_eq!(queued.checks[0].started_at, None, "{shape}");
    }

    // And the log of one, fetched from the job the Actions listing named.
    let artifact = host
        .check_log(change, &actions.checks[0])
        .expect("the host stores the check's log");
    assert_eq!(
        std::fs::read_to_string(world.home().join("artifacts").join(&artifact.0))
            .expect("the stored artifact"),
        "the host log for check gate\n"
    );

    world.host_checks(&[]);
    let no_jobs = host
        .change_checks(change)
        .expect("Actions can answer that no workflow job has started");
    assert!(no_jobs.checks.is_empty());
    assert_eq!(
        no_jobs.sources,
        [CheckSource::Actions].into_iter().collect(),
        "branch rules were not consulted when there was no job to classify"
    );

    // A credential that can read neither source is a refusal, never an empty list —
    // and it names both refusals and the permission that answers one of them.
    world.answer_malformed("checks-refused");
    let refused = host
        .change_checks(change)
        .expect_err("what the checks say is unknown, not empty");
    let reason = refused.to_string();
    assert!(reason.contains("Actions: Read"), "{reason}");
    assert!(reason.contains("no Checks permission"), "{reason}");

    // And a log neither source will produce is an error this caller gets, with
    // nothing stored: an artifact reads as what the check printed.
    let stored = || {
        std::fs::read_dir(world.home().join("artifacts"))
            .map(|entries| entries.count())
            .unwrap_or(0)
    };
    let before = stored();
    let unproduced = host
        .check_log(change, &complete.checks[0])
        .expect_err("neither source can produce the log");
    let reason = unproduced.to_string();
    assert!(
        reason.contains("could not produce a log for check \"gate\""),
        "{reason}"
    );
    assert_eq!(
        stored(),
        before,
        "a log that was not fetched is no artifact"
    );

    // …and this crate refusing the name is a *different* answer from that one. Both
    // used to arrive as "the host could not produce a log", so a refusal made here
    // read as GitHub keeping its logs — which is why refusing every matrix job's name
    // went unnoticed. The refusal names its own actor and never asks the host.
    let calls_before = world.host_calls().len();
    let unnamed = Check {
        name: String::new(),
        ..complete.checks[0].clone()
    };
    let refused_here = host
        .check_log(change, &unnamed)
        .expect_err("a check with no name matches none the host reports")
        .to_string();
    assert!(
        refused_here.contains("This build refused the request; the host was not asked."),
        "{refused_here}"
    );
    assert!(
        !refused_here.contains("could not produce a log"),
        "the two answers are told apart: {refused_here}"
    );
    assert_eq!(
        world.host_calls().len(),
        calls_before,
        "a name this build will not ask about costs the host no call"
    );

    // What a value that really *does* become an argument to `gh` is still held to.
    // A change request's id is a positional on every call this host makes, and `gh`
    // reads a leading `-` as an option of its own and an empty string as a
    // present-but-blank value — so either would address something other than what it
    // names, and neither reaches the program.
    for made_up in ["", "-x"] {
        let calls_before = world.host_calls().len();
        let elsewhere = ChangeRequest {
            id: ChangeId(made_up.to_owned()),
            ..change.clone()
        };
        let refused = host
            .merged_at(&elsewhere)
            .expect_err("an id shaped like this addresses nothing on the host")
            .to_string();
        assert!(
            refused.contains(&format!(
                "change request id {made_up:?} cannot address anything"
            )),
            "{refused}"
        );
        assert!(
            refused.contains("it must be non-empty and must not begin with '-'"),
            "{refused}"
        );
        assert_eq!(
            world.host_calls().len(),
            calls_before,
            "a value refused at this boundary never reaches gh"
        );
    }
}

#[test]
fn the_commands_read_the_same_over_a_provided_session_as_over_a_real_one() {
    let world = World::new();
    inhabit(&world);
    let (_origin, identity) = hosted(&world, REVIEWED);
    let vcs = knowing(&identity);
    let host = MemoryHost::new();
    let providers = || Providers {
        vcs: &vcs,
        hosting: &host,
    };
    let session = open(&vcs, "feature/rendered");

    // Adopting a session whose work was preserved behind an incomplete-step marker
    // warns, and the warning is now the *supplied* side's answer about the branch.
    vcs.preserve(&session, onevcs::Provenance::IncompleteStep)
        .expect("the work is preserved");
    let mut code = 0;
    let warned = stderr_of(|| {
        code = run(
            &["onevcs", "session", "adopt", &session.token.0],
            providers(),
        );
    });
    assert_eq!(code, 0);
    assert!(
        warned.contains("incomplete-step provenance") && warned.contains("onevcs recover"),
        "{warned}"
    );

    // Publishing renders the typed outcome as the sentence a user reads.
    let published = stdout_of(|| {
        code = run(&["onevcs", "publish", &session.token.0], providers());
    });
    assert_eq!(code, 0);
    let url = host.state().changes[0].url.to_string();
    assert_eq!(
        published,
        format!(
            "change request's checks are green at {url}, and it is kept as a draft for its \
             user's review\n"
        )
    );

    // And closing names the session it released.
    let closed = stdout_of(|| {
        code = run(
            &["onevcs", "session", "close", &session.token.0],
            providers(),
        );
    });
    assert_eq!(code, 0);
    assert_eq!(closed, format!("{} closed\n", session.token.0));
}

#[test]
fn a_title_that_could_not_be_a_subject_is_refused_where_the_request_is_built() {
    // No world and no session: the point is that a caller never gets far enough to
    // need one. A publication commits the session's work and merges its base before
    // it composes a message, so a title checked where the message is composed is
    // checked after a commit nobody can undo — and this is why the check is in the
    // conversion instead.
    for (what, title) in [
        ("blank", "   ".to_owned()),
        ("only a newline", "\n".to_owned()),
        ("overlong", format!("feat: {}", "x".repeat(200))),
    ] {
        let refused = onevcs::Subject::try_from(title)
            .expect_err("a title that could not be a commit subject is not one");
        assert!(
            refused.contains("the explicit title is"),
            "a {what} title says what was wrong with it: {refused}"
        );
    }

    // One that could be is trimmed as it is built, so what a host is given and what
    // a base branch records are the same string.
    let subject = subject("  feat: the thing  ");
    assert_eq!(&*subject, "feat: the thing");
    assert_eq!(subject.to_string(), "feat: the thing");
    // And it survives the trip a request takes through JSON, refusing there too.
    // The body rides beside it and is prose, so it is checked nowhere: the one thing
    // that can go wrong with a body is not being sent, and a request that names none
    // writes none rather than an empty one.
    let request = PublishRequest {
        policy: None,
        title: Some(subject),
        body: Some("## Why\n\nBecause the reviewer has to read something.\n".to_owned()),
        draft: None,
        term_scope: Default::default(),
        defer_checks: false,
        adopt: None,
    };
    let json = serde_json::to_string(&request).expect("a request serializes");
    assert_eq!(
        json,
        r###"{"title":"feat: the thing","body":"## Why\n\nBecause the reviewer has to read something.\n"}"###
    );
    assert_eq!(
        serde_json::to_string(&PublishRequest {
            title: None,
            ..request.clone()
        })
        .expect("a request serializes"),
        r###"{"body":"## Why\n\nBecause the reviewer has to read something.\n"}"###
    );
    assert_eq!(
        serde_json::from_str::<PublishRequest>(&json).expect("and reads back"),
        request
    );
    assert!(
        serde_json::from_str::<PublishRequest>(r#"{"title":"  "}"#).is_err(),
        "a request carrying a title that is not a subject does not deserialize"
    );
}

#[test]
fn a_requested_title_is_the_one_the_change_request_is_opened_under() {
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, REVIEWED);
    world.install_fake_host(&origin);
    let session = open(&Git, "feature/titled");
    world.commit_file(
        &session.worktree,
        "one.txt",
        "one\n",
        "feat: the subject the branch would have given",
    );

    let published = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest {
            policy: None,
            title: Some(subject("feat: the title the caller asked for")),
            body: None,
            draft: None,
            term_scope: Default::default(),
            defer_checks: false,
            adopt: None,
        },
    )
    .expect("the publication runs");
    assert!(matches!(
        published.outcome,
        PublishOutcome::ChangeReviewDraft { .. }
    ));

    // What the host was actually told, read back off the host's own state rather
    // than off the value this journey passed in.
    let title = std::fs::read_to_string(world.path("gh-state/pr-1.title"))
        .expect("the host records the title it was given");
    assert_eq!(title.trim(), "feat: the title the caller asked for");
}

/// A body of the shape a caller actually drafts: several lines of Markdown, a
/// heading, and a blank line the crate must not eat.
const DRAFTED: &str = "## What\n\nThe seam a caller passes a body through.\n\n## Why\n\nA \
                       reviewer opening this learns something the title did not say.\n";

#[test]
fn a_requested_body_is_what_the_change_request_is_opened_with_verbatim() {
    // The seam this exists for: the layer that knows what a change is *for* is the
    // caller, and until it could pass a body every change request this crate opened
    // carried the same three composed lines.
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, REVIEWED);
    world.install_fake_host(&origin);
    let session = open(&Git, "feature/bodied");
    world.commit_file(
        &session.worktree,
        "one.txt",
        "one\n",
        "feat: the thing the body describes",
    );

    let published = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest {
            policy: None,
            title: None,
            body: Some(DRAFTED.to_owned()),
            draft: None,
            term_scope: Default::default(),
            defer_checks: false,
            adopt: None,
        },
    )
    .expect("the publication runs");
    assert!(matches!(
        published.outcome,
        PublishOutcome::ChangeReviewDraft { .. }
    ));

    // Byte for byte, blank lines and all: a body a caller drafted that arrives
    // reflowed, prefixed, or with a section appended is a body it did not write.
    assert_eq!(world.change_request_body(1), DRAFTED);
}

#[test]
fn a_publication_given_no_body_opens_a_change_request_with_no_body_at_all() {
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, REVIEWED);
    world.install_fake_host(&origin);
    let session = open(&Git, "feature/bodiless");
    world.commit_file(
        &session.worktree,
        "one.txt",
        "one\n",
        "feat: the thing that describes itself",
    );

    onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("the publication runs");

    // Nothing, rather than the scaffold that used to stand in for one: the subject
    // echoed back under `## What`, `Published by onevcs.` under `## Why`, and the
    // publication's trailers under `## Additional info`. A reviewer reading that
    // learned nothing, so an absent body is absent.
    let body = world.change_request_body(1);
    assert!(
        body.is_empty(),
        "a publication that was given no body composes none: {body:?}"
    );
}

#[test]
fn a_publication_the_repositorys_subject_policy_refuses_says_so_and_says_where_the_branch_went() {
    let world = World::new();
    inhabit(&world);
    let (_origin, _identity) = hosted(&world, LOCAL);
    // The repository's own `commit-msg` hook, which is what `FailureKind::Gate` now
    // means: the subject this publication would land under, turned down by the
    // repository that would have to live with it. Installed before the session is
    // opened, because that is when the clone is given the checkout's hooks, and
    // armed only once the branch's own commit is made — a hook that turned every
    // subject down would refuse the work before there was a publication to refuse.
    let armed = world.path("the-subject-policy-is-armed");
    world.install_commit_msg(
        &world.path("hosted"),
        &format!(
            "[ -e {armed} ] || exit 0\necho 'that subject would not release' >&2\nexit 1",
            armed = armed.display()
        ),
    );
    let session = open(&Git, "feature/refused");
    world.commit_file(
        &session.worktree,
        "one.txt",
        "one\n",
        "feat: add the refused thing",
    );
    std::fs::write(&armed, "").expect("the subject policy is armed");

    let published = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("a turned-down subject is an outcome, not a refusal to start");
    let PublishOutcome::Failed {
        kind,
        reason,
        retained,
        armed: None,
    } = &published.outcome
    else {
        panic!("a hook that turns the subject down must fail the publication: {published:?}");
    };
    assert_eq!(*kind, FailureKind::Gate);
    assert_eq!(kind.exit_code(), 1);
    assert!(reason.contains("gate failed"), "{reason}");
    assert!(
        reason.contains("that subject would not release"),
        "the refusal carries what the hook wrote: {reason}"
    );
    // The work is the only record of itself, so the caller is told where it is.
    let Some(Retention::HandedBack(checkout)) = retained else {
        panic!("the branch is handed back to the execution checkout: {retained:?}");
    };
    let branches = world.git(checkout, &["branch", "--list", "feature/refused"]);
    assert!(
        branches.contains("feature/refused"),
        "the checkout it names carries the branch: {branches:?}"
    );

    // The hook above is one of four verifications a publication can fail, and the
    // exit code cannot tell them apart: the contract fixes `1` for all of them, so a
    // process reading `$?` sees one answer where a caller embedding the crate has to
    // see four. The other three are driven here, each to its own ending.
    const AUTOMATED: &str = "{publication: change-auto, approvals: required}";

    // A required check the host concluded red. The publication stops there, names
    // the check, and quotes what it printed.
    let world = World::new();
    inhabit(&world);
    let session = ready_to_publish(&world, AUTOMATED, "feature/reddened", "exit 0");
    world.host_checks(&[crate::world::Check {
        name: "gate",
        status: "completed",
        conclusion: Some("failure"),
        required: true,
    }]);
    let published = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("a red check is an outcome, not a refusal to start");
    let PublishOutcome::Failed { kind, reason, .. } = &published.outcome else {
        panic!("a red required check must fail the publication: {published:?}");
    };
    assert_eq!(*kind, FailureKind::ChecksFailed);
    assert_eq!(kind.exit_code(), 1, "the contract's code is unchanged");
    assert!(reason.contains("required check \"gate\""), "{reason}");

    // A host that never settles the check it is holding the change for. Nothing
    // failed; nobody answered, and the two are different next moves.
    let world = World::new();
    inhabit(&world);
    std::env::set_var("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1");
    let session = ready_to_publish(&world, AUTOMATED, "feature/pending", "exit 0");
    world.host_checks(&[crate::world::Check {
        name: "gate",
        status: "in_progress",
        conclusion: None,
        required: true,
    }]);
    let published = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("a bound that elapsed is an outcome");
    std::env::set_var("ONEVCS_CHECKS_TIMEOUT_SECONDS", "20");
    let PublishOutcome::Failed { kind, reason, .. } = &published.outcome else {
        panic!("the bound must end the publication: {published:?}");
    };
    assert_eq!(*kind, FailureKind::ChecksUnsettled);
    assert_eq!(kind.exit_code(), 1);
    assert!(reason.contains("still unsettled: \"gate\""), "{reason}");

    // And a push the merge path refused, which is neither of those: git turned the
    // ref down, and its own per-ref summary is the answer.
    let world = World::new();
    inhabit(&world);
    let session = ready_to_publish(
        &world,
        AUTOMATED,
        "feature/refused-push",
        "echo 'the hook found a secret in the diff' >&2; exit 1",
    );
    let published = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("a refused push is an outcome");
    let PublishOutcome::Failed { kind, reason, .. } = &published.outcome else {
        panic!("a refused push must fail the publication: {published:?}");
    };
    assert_eq!(*kind, FailureKind::PushRejected);
    assert_eq!(kind.exit_code(), 1);
    assert!(reason.contains("rejected by the merge path"), "{reason}");

    // …and one whose hook said, on the line the contract gives it, that this host is
    // missing what it needs: a kind of its own, serialized the way a router reads it,
    // carrying the remediation rather than git's per-ref summary.
    let world = World::new();
    inhabit(&world);
    let session = ready_to_publish(
        &world,
        AUTOMATED,
        "feature/unequipped",
        &format!(
            "echo '{} gh is not authenticated; run `gh auth login`' >&2; exit 1",
            onevcs::HOST_PREREQUISITE_MARKER
        ),
    );
    let published = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("a refused push is an outcome");
    let PublishOutcome::Failed { kind, reason, .. } = &published.outcome else {
        panic!("a refused push must fail the publication: {published:?}");
    };
    assert_eq!(*kind, FailureKind::HostPrerequisite);
    assert_eq!(kind.exit_code(), 1);
    assert_eq!(
        serde_json::to_value(kind).expect("a kind serializes"),
        "host-prerequisite"
    );
    assert!(
        reason.contains("gh is not authenticated; run `gh auth login`"),
        "{reason}"
    );
    assert!(reason.contains("onevcs artifact cat "), "{reason}");

    // `merged_at` is defaulted, so a `RemoteHost` written against the six methods
    // the contract fixed still compiles — and defaults to the refusal this
    // repository reserves for a seam with no body. A host that answered `None`
    // instead would be saying "not yet" about a change it cannot see, and the
    // publication would watch to its bound and then blame checks that were never
    // the reason.
    let world = World::new();
    inhabit(&world);
    let session = ready_to_publish(
        &world,
        "{publication: change-auto, approvals: required}",
        "feature/unanswerable",
        "exit 0",
    );

    let published = onevcs::publish(
        &Providers {
            vcs: &Git,
            hosting: &Earlier,
        },
        &session.token,
        &PublishRequest::default(),
    )
    .expect("a seam with no body is an outcome, not a refusal to start");
    let PublishOutcome::Failed { kind, reason, .. } = &published.outcome else {
        panic!("a host that cannot answer must fail the publication: {published:?}");
    };
    assert_eq!(*kind, FailureKind::NotImplemented);
    assert_eq!(kind.exit_code(), 70, "this repository's own code");
    assert!(reason.contains("merged_at"), "{reason}");
}

#[test]
fn a_base_that_moved_incompatibly_is_a_sync_conflict_the_caller_can_tell_apart() {
    let world = World::new();
    inhabit(&world);
    // A gate that passes, so what stops this publication is the base rather than a
    // verdict — the third of the contract's own exit codes, and the one a caller
    // has to distinguish because retrying it is the only thing that can settle it.
    let (origin, _identity) = hosted(&world, "{publication: local-direct, approvals: none}");
    let session = open(&Git, "feature/conflicting");
    world.commit_file(
        &session.worktree,
        "shared.txt",
        "from the session\n",
        "feat: change the shared file",
    );

    // The base moves under the session, incompatibly.
    let other = world.clone_of(&origin, "advancing");
    world.commit_file(
        &other,
        "shared.txt",
        "from the base\n",
        "feat: change it differently",
    );
    world.git(&other, &["push", "-q", "origin", "main"]);

    let published = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("a base that moved is an outcome, not a refusal to start");
    let PublishOutcome::Failed { kind, reason, .. } = &published.outcome else {
        panic!("a conflicting base stops the publication: {published:?}");
    };
    assert_eq!(*kind, FailureKind::SyncConflict);
    assert_eq!(kind.exit_code(), 3);
    assert!(reason.contains("sync conflict"), "{reason}");
    assert!(
        !world
            .events_of(&session.token.0, "sync-conflict")
            .is_empty(),
        "and the stream records what the caller was told"
    );
}

#[test]
fn a_branch_the_execution_checkout_will_not_take_back_is_reported_as_refused() {
    let world = World::new();
    inhabit(&world);
    let (_origin, _identity) = hosted(&world, LOCAL);
    let checkout = world.path("hosted");
    // A merge path that refuses, so the publication fails for a reason the journey
    // chose and the branch is handed back rather than landed.
    world.install_pre_push(&checkout, "exit 1");
    let session = open(&Git, "feature/handback");
    world.commit_file(
        &session.worktree,
        "one.txt",
        "one\n",
        "feat: add the handed-back thing",
    );

    // The first refusal hands the branch back, which is what the checkout then
    // holds.
    let first = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("the publication runs");
    assert!(
        matches!(
            &first.outcome,
            PublishOutcome::Failed {
                retained: Some(Retention::HandedBack(_)),
                ..
            }
        ),
        "{first:?}"
    );

    // Now the checkout carries work this session's clone does not, so the copy is
    // no longer a fast-forward and it refuses. Nothing outside the session then
    // carries the branch, and a caller has to be told that rather than left to
    // assume the work survived.
    world.git(&checkout, &["checkout", "-q", "feature/handback"]);
    world.commit_file(
        &checkout,
        "two.txt",
        "two\n",
        "feat: work this session never saw",
    );

    let second = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("the publication runs");
    let PublishOutcome::Failed {
        retained: Some(Retention::Refused(refused)),
        ..
    } = &second.outcome
    else {
        panic!("a checkout that will not take the branch back is reported: {second:?}");
    };
    assert_eq!(*refused, checkout);
}

#[test]
fn publishing_a_dirty_session_preserves_its_work_on_one_gapless_stream() {
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, REVIEWED);
    world.install_fake_host(&origin);
    let session = open(&Git, "feature/dirty");
    world.commit_file(
        &session.worktree,
        "one.txt",
        "one\n",
        "feat: add the committed thing",
    );
    // Left uncommitted on purpose: a dirty tree at publication time is what sends
    // the branch through `preserve` first.
    std::fs::write(session.worktree.join("work.txt"), "work\n").expect("work in the tree");

    let published = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("the publication runs");
    assert!(matches!(
        published.outcome,
        PublishOutcome::ChangeReviewDraft { .. }
    ));

    let events = world.events(&session.token.0);
    let kinds: Vec<&str> = events
        .iter()
        .map(|event| event["kind"].as_str().expect("a kind"))
        .collect();
    assert!(
        kinds.contains(&"commit-preserved"),
        "the dirty tree is committed before anything is published: {kinds:?}"
    );
    // One writer, one sequence: a consumer detects loss by a gap, and two streams
    // over one file would repeat a number rather than leave one out.
    let seqs: Vec<u64> = events
        .iter()
        .map(|event| event["seq"].as_u64().expect("a seq"))
        .collect();
    assert_eq!(seqs, (1..=events.len() as u64).collect::<Vec<u64>>());
}

#[test]
fn closing_a_session_answers_the_session_it_released_on_either_backend() {
    let world = World::new();
    inhabit(&world);
    let (_origin, identity) = hosted(&world, REVIEWED);

    // Through the providers.
    let vcs = knowing(&identity);
    let provided = open(&vcs, "feature/provided-close");
    let released = onevcs::close_session(
        &Providers {
            vcs: &vcs,
            hosting: &MemoryHost::new(),
        },
        &provided.token,
    )
    .expect("the supplied side releases it");
    assert_eq!(released, provided);
    assert_eq!(
        onevcs::session(
            &Providers {
                vcs: &vcs,
                hosting: &MemoryHost::new()
            },
            &provided.token
        )
        .expect("the record")
        .lifecycle,
        onevcs::Lifecycle::Closed
    );

    // And on the real one, where closing also tears the worktree down.
    let real = open(&Git, "feature/real-close");
    let released =
        onevcs::close_session(&Providers::real(), &real.token).expect("the real side releases it");
    assert_eq!(released.token, real.token);
    assert!(
        !real.worktree.is_dir(),
        "the worktree goes when the session is closed"
    );
    assert_eq!(
        onevcs::session(&Providers::real(), &real.token)
            .expect("the record")
            .lifecycle,
        onevcs::Lifecycle::Closed
    );
}

#[test]
fn two_concurrent_sessions_each_get_their_own_events() {
    let world = World::new();
    inhabit(&world);
    let (_origin, identity) = hosted(&world, REVIEWED);
    let vcs = knowing(&identity);
    let host = MemoryHost::new();
    let providers = Providers {
        vcs: &vcs,
        hosting: &host,
    };

    // Interleaved on purpose: an orchestrator following several publications at
    // once is the case this exists for, and a reader that answered from the wrong
    // file would still look plausible on one session.
    let first = open(&vcs, "feature/first");
    let second = open(&vcs, "feature/second");
    let mut left = EventStream::open(&first.token).expect("the first session's stream");
    let mut right = EventStream::open(&second.token).expect("the second session's stream");
    assert_eq!(left.session(), &first.token);
    assert_eq!(right.session(), &second.token);

    let opened = |stream: &mut EventStream, token: &SessionToken, branch: &str| {
        let events = stream.read().expect("the events so far");
        assert_eq!(events.len(), 1, "one session, one opening");
        assert_eq!(events[0].stream, token.0, "attributed to its own session");
        assert_eq!(
            events[0].labels.extra["session"],
            serde_json::Value::String(token.0.clone())
        );
        assert_eq!(events[0].payload["branch"], branch);
        assert_eq!(kind_of(&events[0]), onevcs::EventKind::SessionOpened);
    };
    opened(&mut left, &first.token, "feature/first");
    opened(&mut right, &second.token, "feature/second");

    // Now interleave two publications and a close, and read each stream again: a
    // cursor hands back only what its own session has written since.
    onevcs::publish(&providers, &first.token, &PublishRequest::default()).expect("the first lands");
    onevcs::publish(&providers, &second.token, &PublishRequest::default())
        .expect("the second lands");
    onevcs::close_session(&providers, &first.token).expect("the first closes");

    let fresh = left.read().expect("the first session's new events");
    assert_eq!(
        fresh
            .iter()
            .map(kind_of)
            .collect::<Vec<onevcs::EventKind>>(),
        vec![
            onevcs::EventKind::ChangeOpened,
            // Opened as a draft while its checks ran, green at once on a host that
            // requires none, and kept for its user's review under this policy.
            onevcs::EventKind::ChangeDrafted,
            onevcs::EventKind::ChecksSettled,
            onevcs::EventKind::DraftKeptForReview,
            onevcs::EventKind::SessionClosed
        ]
    );
    let theirs = right.read().expect("the second session's new events");
    assert_eq!(
        theirs
            .iter()
            .map(kind_of)
            .collect::<Vec<onevcs::EventKind>>(),
        vec![
            onevcs::EventKind::ChangeOpened,
            onevcs::EventKind::ChangeDrafted,
            onevcs::EventKind::ChecksSettled,
            onevcs::EventKind::DraftKeptForReview
        ],
        "the session that was not closed is not told that it was"
    );
    for (stream, token) in [(&fresh, &first.token), (&theirs, &second.token)] {
        for event in stream {
            assert_eq!(
                event.stream, token.0,
                "no event lands against the wrong session"
            );
        }
    }
    // Each change request went to its own branch, which is the other half of the
    // attribution: two publications, two changes, in the order they were made.
    let changes = host.state().changes;
    assert_eq!(changes.len(), 2);
    let heads = host.state().heads;
    assert_eq!(heads[&changes[0].id], "feature/first");
    assert_eq!(heads[&changes[1].id], "feature/second");
}

#[test]
fn an_event_stream_reads_what_the_real_backend_wrote_and_refuses_what_nobody_did() {
    let world = World::new();
    inhabit(&world);
    let (_origin, _identity) = hosted(&world, REVIEWED);
    let session = open(&Git, "feature/streamed");

    let mut stream = EventStream::open(&session.token).expect("the session's stream");
    let events = stream.read().expect("the events the real backend wrote");
    // The real backend fetches its origin before it clones, which a provider with
    // no origin does not do — so this is the one journey where the two differ.
    assert_eq!(
        events.iter().map(kind_of).collect::<Vec<_>>(),
        vec![onevcs::EventKind::Fetch, onevcs::EventKind::SessionOpened]
    );
    let opened = &events[1];
    assert_eq!(opened.source, Source::from(SOURCE_WORD));
    assert_eq!(opened.v, 1);
    assert_eq!(opened.stream, session.token.0);
    assert_eq!(opened.payload["branch"], "feature/streamed");
    // A second read of a stream nothing has written to answers nothing rather than
    // the same events again.
    assert!(stream.read().expect("no new events").is_empty());

    // A session that has emitted nothing has no stream, and is refused by name.
    let missing = EventStream::open(&SessionToken("s-nobody".to_owned()))
        .expect_err("there is no stream for a session nobody opened");
    assert!(missing.to_string().contains("s-nobody"), "{missing}");

    // And a line that is not an envelope is refused where it is read, naming the
    // line, rather than handed on as an event with fields nobody wrote.
    //
    // llmlint: ignore-block[tests_mirror_real_usage] the file *is* the input under test. A
    // stream that is not what a well-behaved producer wrote is what a torn write or a
    // damaged disk leaves, and no public interface of this crate can produce one — a
    // writer only ever appends whole envelopes. Manufacturing it any other way would be
    // asserting on a state the check does not exist for. The same posture the malformed
    // registry and provider-state journeys already take.
    let path = world
        .home()
        .join("streams")
        .join(format!("{}.ndjson", session.token.0));
    std::fs::write(&path, "{\"v\": 1}\n").expect("a stream to corrupt");
    let mut reopened = EventStream::open(&session.token).expect("the stream is still there");
    let refused = reopened
        .read()
        .expect_err("a line that is not an envelope is refused");
    assert!(refused.to_string().contains("line 1"), "{refused}");

    // A blank line is not an event either. Skipping one would be the typed reader
    // deciding some of the file is not worth reading, which is what a caller
    // following a stream is trusting it not to do.
    std::fs::write(&path, "\n").expect("a stream holding a line no writer left");
    // llmlint: ignore-end[tests_mirror_real_usage]
    let refused = EventStream::open(&session.token)
        .expect("the stream is still there")
        .read()
        .expect_err("a blank line is not an envelope");
    assert!(refused.to_string().contains("line 1"), "{refused}");
}

#[test]
fn an_event_stream_refuses_an_envelope_that_belongs_to_another_session() {
    let world = World::new();
    inhabit(&world);
    let (_origin, identity) = hosted(&world, REVIEWED);
    let vcs = knowing(&identity);
    let mine = open(&vcs, "feature/mine");
    let theirs = open(&vcs, "feature/theirs");

    // Attribution is what a reader following several publications at once is
    // trusting, so an envelope of another session in this file is refused rather
    // than handed on as this session's — which is the shape that would have a
    // caller journal one run's merge against another's.
    let stream_of = |token: &SessionToken| {
        world
            .home()
            .join("streams")
            .join(format!("{}.ndjson", token.0))
    };
    // llmlint: ignore-block[tests_mirror_real_usage] as above: no interface can write one
    // session's envelope into another's file — a `Stream` is opened by the token it
    // writes under — so the misattributed line a reader must refuse can only be put there
    // directly. That it is unreachable through the API is why the reader checks the file.
    let intruder = std::fs::read_to_string(stream_of(&theirs.token)).expect("their stream");
    let mut mixed = std::fs::read_to_string(stream_of(&mine.token)).expect("my stream");
    mixed.push_str(&intruder);
    std::fs::write(stream_of(&mine.token), &mixed).expect("a stream to cross-contaminate");
    // llmlint: ignore-end[tests_mirror_real_usage]

    let mut stream = EventStream::open(&mine.token).expect("the stream");
    let refused = stream
        .read()
        .expect_err("an event of another stream is not this session's");
    let reason = refused.to_string();
    assert!(reason.contains("line 2"), "{reason}");
    assert!(reason.contains(&mine.token.0), "{reason}");
    assert!(reason.contains(&theirs.token.0), "{reason}");
}

#[test]
fn an_event_stream_passes_over_a_kind_this_build_has_no_word_for() {
    // A stream is a record, and this build's vocabulary is not the one every line of
    // one was written with: `gate-started` and `gate-verdict` went with the host-run
    // gate, and a later build will add kinds this one has never had. Neither is a
    // torn line. Refusing them turned every stream written before that release into
    // one refusal per line, which is a reader saying it could not look at a record it
    // could see perfectly well.
    let world = World::new();
    inhabit(&world);
    let (_origin, identity) = hosted(&world, REVIEWED);
    let vcs = knowing(&identity);
    let mine = open(&vcs, "feature/retired-kinds");
    let theirs = open(&vcs, "feature/retired-kinds-elsewhere");

    let stream_of = |token: &SessionToken| {
        world
            .home()
            .join("streams")
            .join(format!("{}.ndjson", token.0))
    };
    let written = EventStream::open(&mine.token)
        .expect("the session's stream")
        .read()
        .expect("what the session recorded")
        .into_iter()
        .map(|event| kind_of(&event))
        .collect::<Vec<_>>();
    assert!(!written.is_empty(), "the session recorded something");

    // llmlint: ignore-block[tests_mirror_real_usage] the file *is* the input under test,
    // as in the two journeys above. No interface of this build can emit a kind it does
    // not have — that is the whole point — so the line an earlier build wrote and a later
    // one will write can only be put there directly. Every assertion still drives the
    // real typed reader over the real state root.
    let retired = |stream: &str, kind: &str| {
        serde_json::json!({
            "v": 1,
            "ts": "2024-01-01T00:00:00.000Z",
            "stream": stream,
            "seq": 9999,
            "source": "vcs",
            "kind": kind,
            "phase": "development",
            "labels": {},
            "payload": {"verdict": "pass"},
            "artifacts": [],
        })
        .to_string()
    };
    let recorded = std::fs::read_to_string(stream_of(&mine.token)).expect("my stream");
    std::fs::write(
        stream_of(&mine.token),
        format!(
            "{}\n{recorded}{}\n",
            retired(&mine.token.0, "gate-started"),
            retired(&mine.token.0, "gate-verdict"),
        ),
    )
    .expect("a stream an earlier build wrote two of its own kinds into");

    // Read whole, with the retired kinds first, last, and this build's own between:
    // what comes back is exactly what this build has words for, in the order it was
    // written, and nothing was refused on the way.
    let read = EventStream::open(&mine.token)
        .expect("the stream is still readable")
        .read()
        .expect("a kind this build does not know is not a line it cannot read");
    assert_eq!(
        read.iter().map(kind_of).collect::<Vec<_>>(),
        written,
        "a retired kind was reported as one of this build's, or one of this build's was lost"
    );

    // And tolerating the kind tolerates nothing else. Attribution is asked of a line
    // whose kind has no word here exactly as it is of every other line: a consumer
    // following several publications cannot detect afterwards that it was handed
    // somebody else's record.
    std::fs::write(
        stream_of(&mine.token),
        format!("{recorded}{}\n", retired(&theirs.token.0, "gate-verdict")),
    )
    .expect("a stream carrying another session's retired event");
    // llmlint: ignore-end[tests_mirror_real_usage]
    let refused = EventStream::open(&mine.token)
        .expect("the stream is still there")
        .read()
        .expect_err("a kind with no word here is still not this session's to hand over");
    let reason = refused.to_string();
    assert!(reason.contains(&mine.token.0), "{reason}");
    assert!(reason.contains(&theirs.token.0), "{reason}");
    assert!(reason.contains("carries an event of stream"), "{reason}");
}

#[test]
fn a_filtered_event_stream_hands_a_consumer_only_what_it_asked_for() {
    let world = World::new();
    inhabit(&world);
    let (_origin, identity) = hosted(&world, REVIEWED);
    let vcs = knowing(&identity);
    let host = MemoryHost::new();
    let providers = Providers {
        vcs: &vcs,
        hosting: &host,
    };
    let session = open(&vcs, "feature/filtered");

    // The filter arrives as a value rather than as text, which is the point of the
    // typed seam: a consumer composing several sources — `onepipeline` follows
    // sessions through this one — passes the filter it was configured with straight
    // through instead of spelling a spec for each source to parse again.
    let mut planner = EventStream::open_filtered(
        &session.token,
        EventFilter {
            include: vec![EventMatcher {
                source: Some(Source::from(SOURCE_WORD)),
                kind: Some("session-*".to_owned()),
                ..EventMatcher::default()
            }],
            exclude: Vec::new(),
        },
    )
    .expect("the session's stream, filtered");
    let mut monitor = EventStream::open(&session.token).expect("the same stream, unfiltered");
    assert_eq!(planner.session(), &session.token);

    // Both cursors are at the start of the same file, and each answers what it was
    // opened for: a narrow reader is not a reader of a different stream.
    let opening = planner.read().expect("the events so far, filtered");
    assert_eq!(
        opening.iter().map(kind_of).collect::<Vec<_>>(),
        vec![onevcs::EventKind::SessionOpened]
    );
    assert_eq!(opening[0].stream, session.token.0);
    assert_eq!(
        monitor
            .read()
            .expect("the events so far")
            .iter()
            .map(kind_of)
            .collect::<Vec<_>>(),
        vec![onevcs::EventKind::SessionOpened],
        "an unfiltered stream is the same stream it always was"
    );

    // Publish and close, then read both again: the filter applies to every later
    // read as well, and the events it drops are dropped rather than deferred.
    onevcs::publish(&providers, &session.token, &PublishRequest::default())
        .expect("the publication runs");
    onevcs::close_session(&providers, &session.token).expect("the session closes");

    assert_eq!(
        planner
            .read()
            .expect("what the planner asked for")
            .iter()
            .map(kind_of)
            .collect::<Vec<_>>(),
        vec![onevcs::EventKind::SessionClosed],
        "the change request the monitor sees is not what this reader asked for"
    );
    assert_eq!(
        monitor
            .read()
            .expect("everything since")
            .iter()
            .map(kind_of)
            .collect::<Vec<_>>(),
        vec![
            onevcs::EventKind::ChangeOpened,
            // Opened as a draft while its checks ran, green at once on a host that
            // requires none, and kept for its user's review under this policy.
            onevcs::EventKind::ChangeDrafted,
            onevcs::EventKind::ChecksSettled,
            onevcs::EventKind::DraftKeptForReview,
            onevcs::EventKind::SessionClosed
        ]
    );

    // A filter that admits nothing admits nothing, rather than reverting to
    // everything the way an unreadable one silently would. And the source it names
    // does not have to be a producer this crate has heard of: `Source` is the bus
    // core's open word, so a consumer that merges several producers hands the one
    // filter it was configured with to each of them, and each answers for its own
    // envelopes rather than refusing the question. `billing` is a word the closed
    // enum this crate used to carry would have refused outright.
    for word in ["pipeline", "billing"] {
        let nothing = EventFilter {
            include: vec![EventMatcher {
                source: Some(Source::from(word)),
                ..EventMatcher::default()
            }],
            exclude: Vec::new(),
        };
        assert!(
            EventStream::open_filtered(&session.token, nothing)
                .expect("a source word this crate does not produce is still a filter")
                .read()
                .expect("no event of another source is in it")
                .is_empty(),
            "a filter for {word} handed back an event this session wrote"
        );

        // The same word in `exclude` rejects nothing this session wrote, so what
        // comes back is the whole stream — the other half of "matches none of ours".
        let everything = EventFilter {
            include: Vec::new(),
            exclude: vec![EventMatcher {
                source: Some(Source::from(word)),
                ..EventMatcher::default()
            }],
        };
        assert_eq!(
            EventStream::open_filtered(&session.token, everything)
                .expect("the stream")
                .read()
                .expect("excluding another source drops nothing of this one's")
                .iter()
                .map(kind_of)
                .collect::<Vec<_>>(),
            vec![
                onevcs::EventKind::SessionOpened,
                onevcs::EventKind::ChangeOpened,
                onevcs::EventKind::ChangeDrafted,
                onevcs::EventKind::ChecksSettled,
                onevcs::EventKind::DraftKeptForReview,
                onevcs::EventKind::SessionClosed
            ],
            "excluding {word} dropped an event this session wrote"
        );
    }

    // And a filter never decides which lines of the file are worth reading: a stream
    // that is not what a writer left is refused whichever events were asked for.
    //
    // llmlint: ignore-block[tests_mirror_real_usage] the file *is* the input under test,
    // as in the two journeys above: no public interface of this crate can write a line
    // that is not an envelope, nor one session's envelope into another's file, so the
    // only way to hold a filtered reader to refusing either is to put it there.
    let path = world
        .home()
        .join("streams")
        .join(format!("{}.ndjson", session.token.0));
    let intruder = open(&vcs, "feature/theirs");
    let theirs = std::fs::read_to_string(
        world
            .home()
            .join("streams")
            .join(format!("{}.ndjson", intruder.token.0)),
    )
    .expect("their stream");
    std::fs::write(&path, &theirs).expect("a stream to cross-contaminate");

    // The misattributed line here is a `session-opened`, which the filter below
    // excludes — so if attribution were checked after filtering, this would be
    // dropped in silence and the read would answer an empty, healthy-looking batch.
    let excluding_theirs = EventFilter {
        include: Vec::new(),
        exclude: vec![EventMatcher {
            kind: Some("session-*".to_owned()),
            ..EventMatcher::default()
        }],
    };
    let refused = EventStream::open_filtered(&session.token, excluding_theirs)
        .expect("the stream is still there")
        .read()
        .expect_err("an event of another session is refused before a filter can drop it");
    let reason = refused.to_string();
    assert!(reason.contains(&session.token.0), "{reason}");
    assert!(reason.contains(&intruder.token.0), "{reason}");

    std::fs::write(&path, "{\"v\": 1}\n").expect("a stream to corrupt");
    // llmlint: ignore-end[tests_mirror_real_usage]
    let admitting_nothing = EventFilter {
        include: vec![EventMatcher {
            source: Some(Source::from("pipeline")),
            ..EventMatcher::default()
        }],
        exclude: Vec::new(),
    };
    let refused = EventStream::open_filtered(&session.token, admitting_nothing)
        .expect("the stream is still there")
        .read()
        .expect_err("a line that is not an envelope is refused, filter or no filter");
    assert!(refused.to_string().contains("line 1"), "{refused}");
}

#[test]
fn a_branch_the_calling_process_still_holds_is_reported_as_held_rather_than_ready() {
    // The shape of the incident this answers: the manager that reads `recoverable` is a
    // consumer embedding this crate, and the node still writing to the branch is a
    // process that opened a session and has not let it go. Nothing has stopped, so the
    // command that lands preserved work must not be offered for it — and this is the
    // half of that question no journey driving the CLI can hold, because a session a
    // command opened is a session whose process has already exited.
    let world = World::new();
    inhabit(&world);
    let (_origin, _identity) = hosted(&world, REVIEWED);
    let session = open(&Git, "feature/in-flight");
    world.commit_file(
        &session.worktree,
        "work.txt",
        "work\n",
        "feat: what the node has written so far",
    );

    let rows = Git.recoverable(Scope::All).expect("the report answers");
    let row = rows
        .iter()
        .find(|row| row.branch.branch == "feature/in-flight")
        .unwrap_or_else(|| panic!("the branch is in the report: {rows:#?}"));
    let held = row
        .held_by
        .as_ref()
        .unwrap_or_else(|| panic!("a live session's hold is reported: {row:#?}"));
    assert_eq!(held.token, Some(session.token.clone()));
    assert_eq!(held.worktree, session.worktree);
    assert_eq!(held.holding, Holding::OwnerRunning);
    assert!(
        row.stopped_because.contains("nothing has stopped"),
        "the row says the work has not stopped: {row:#?}"
    );

    // Closing the session is the statement that it is finished — and only then is the
    // row one an operator may act on.
    onevcs::close_session(&Providers::real(), &session.token).expect("the session closes");
    let rows = Git
        .recoverable(Scope::All)
        .expect("the report answers again");
    let row = rows
        .iter()
        .find(|row| row.branch.branch == "feature/in-flight")
        .unwrap_or_else(|| panic!("the branch is still in the report: {rows:#?}"));
    assert!(
        row.held_by.is_none(),
        "a closed session holds nothing: {row:#?}"
    );
    assert!(
        row.recover_command
            .starts_with(&["onevcs".to_owned(), "publish-branch".to_owned()]),
        "…and the row offers the verb its provenance earns: {row:#?}"
    );
}

#[test]
fn the_release_entry_points_answer_values_and_the_adoption_chain_resolves_through_them() {
    // The release surface answers a *consumer* rather than a process: a plan that
    // sequences an upgrade behind the release carrying it branches on which of these
    // values it got, and neither an exit code nor the line printed beside it carries
    // that. None of the five takes `Providers`, for the reason `session_holders` does
    // not — what a repository releases is this host's own configuration and its own
    // record, and there is nothing there for an implementation to answer.
    let world = World::new();
    inhabit(&world);
    let origin = world.bare_origin("released");
    let checkout = world.clone_of(&origin, "released");
    assert_eq!(
        run(
            &["onevcs", "register", &checkout.to_string_lossy()],
            Providers::real()
        ),
        0,
        "the repository registers"
    );
    configure_rules(&world, format!("version: 1\nrules: []\ndefault: {LOCAL}\n"));
    std::fs::write(world.path("answers"), "1.0.0\n").expect("what the probe answers");
    std::fs::write(
        world.home().join("releases.yml"),
        [
            "version: 1".to_owned(),
            "default:".to_owned(),
            "  adoption: fast".to_owned(),
            "repositories:".to_owned(),
            format!("  - match: {{path: {:?}}}", checkout.to_string_lossy()),
            "    adoption: published".to_owned(),
            "    default_target: crate".to_owned(),
            "    targets:".to_owned(),
            "      - name: crate".to_owned(),
            "        style: automated".to_owned(),
            "        probe:".to_owned(),
            r#"          shell: 'cat "$HOME/answers"'"#.to_owned(),
            "          timeout_seconds: 20".to_owned(),
            "      - name: container".to_owned(),
            "        style: human-step".to_owned(),
            "        action: push the image".to_owned(),
            String::new(),
        ]
        .join("\n"),
    )
    .expect("a release-targets file");

    let releases = onevcs::release_targets("released").expect("the repository releases things");
    assert_eq!(releases.adoption, onevcs::Adoption::Published);
    assert_eq!(releases.default_target.as_deref(), Some("crate"));
    let styles: Vec<onevcs::ReleaseStyle> = releases
        .targets
        .iter()
        .map(|target| target.style())
        .collect();
    assert_eq!(
        styles,
        vec![
            onevcs::ReleaseStyle::Automated,
            onevcs::ReleaseStyle::HumanStep
        ]
    );
    assert!(
        releases.targets[1].probe().is_none(),
        "a human-step target has no probe to run"
    );

    // The two rungs this crate owns, and only those two: a rule that sets one is the
    // answer, and a repository no rule names falls to the global one.
    assert_eq!(
        onevcs::adoption_for("released").expect("the chain resolves"),
        onevcs::Adoption::Published
    );

    assert_eq!(
        onevcs::release_latest("released", None).expect("the probe answers"),
        onevcs::ReleaseAnswer::Released {
            version: "1.0.0".to_owned()
        }
    );
    let container = onevcs::TargetName::try_from("container".to_owned()).expect("a target name");
    assert_eq!(
        onevcs::release_latest("released", Some(&container)).expect("nobody has released it"),
        onevcs::ReleaseAnswer::NoRelease,
        "a human-step target is answered from its acknowledgements, and no probe ran"
    );

    let session = Git
        .open_session(SessionRequest {
            placement: onevcs::Placement::Shared,
            resume_bundle: None,
            worktree_of: None,
            repo: "released".to_owned(),
            branch: Some("feature/one".to_owned()),
            branch_name: None,
            branch_prefix: None,
            base: None,
            execution_checkout: None,
            pool: None,
            overflow: None,
            labels: Default::default(),
            refuse_conflicts: false,
            caller_merges_base: false,
        })
        .expect("a session opens");
    world.commit_file(&session.worktree, "thing.txt", "work\n", "feat: work");
    let publication = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("the publication runs");
    let landing = match publication.outcome {
        PublishOutcome::Merged(sha) => sha,
        other => panic!("a local-direct publication merges: {other:?}"),
    };

    // A target learned only after landing has no baseline. The library accepts the
    // same explicit backstop as the CLI and reports where its answer came from.
    let releases = world.home().join("releases.yml");
    let mut declaration = std::fs::read_to_string(&releases).expect("release targets");
    declaration.push_str(
        "      - name: wheel\n        style: automated\n        probe:\n          shell: 'cat \
         \"$HOME/answers\"'\n          timeout_seconds: 20\n",
    );
    std::fs::write(&releases, declaration).expect("a late automated target");
    let wheel = onevcs::TargetName::try_from("wheel".to_owned()).expect("a target name");
    onevcs::acknowledge_release("feature/one", &wheel, "1.0.0", false)
        .expect("a missing automated baseline can be acknowledged");
    assert_eq!(
        onevcs::release_status("feature/one", Some(&wheel)).expect("the record answers"),
        onevcs::ReleaseStatus::Released {
            target: wheel,
            style: onevcs::ReleaseStyle::Automated,
            version: "1.0.0".to_owned(),
            source: onevcs::ReleaseSource::Acknowledged,
        }
    );

    // The baseline the landing captured is what makes the next question answerable.
    assert_eq!(
        onevcs::release_status("feature/one", None).expect("the landing is compared"),
        onevcs::ReleaseStatus::NotReleased {
            at_landing: onevcs::Baseline::At {
                version: "1.0.0".to_owned()
            },
            now: "1.0.0".to_owned(),
        }
    );
    std::fs::write(world.path("answers"), "1.0.1\n").expect("a release goes out");
    assert_eq!(
        onevcs::release_status("feature/one", None).expect("the landing is compared again"),
        onevcs::ReleaseStatus::Released {
            target: onevcs::TargetName::try_from("crate".to_owned()).expect("a target name"),
            style: onevcs::ReleaseStyle::Automated,
            version: "1.0.1".to_owned(),
            source: onevcs::ReleaseSource::Probed,
        }
    );

    // The human-step half: a wait a person ends, and the record that ends it.
    match onevcs::release_status("feature/one", Some(&container)).expect("the wait is reported") {
        onevcs::ReleaseStatus::AwaitingHumanStep { target, action, .. } => {
            assert_eq!(target, container);
            assert_eq!(action, "push the image");
        }
        other => panic!("a human-step landing waits on a person: {other:?}"),
    }
    let recorded = onevcs::acknowledge_release("feature/one", &container, "2026.8.23", false)
        .expect("somebody performed it and said so");
    assert_eq!(recorded.landing_commit, landing.0);
    assert_eq!(recorded.version, "2026.8.23");
    assert!(recorded.superseded.is_empty());
    assert_eq!(
        onevcs::acknowledge_release("feature/one", &container, "2026.8.23", false)
            .expect("recording it again is safe"),
        recorded,
        "a retried command re-reports the record it already made"
    );
    assert!(
        onevcs::acknowledge_release("feature/one", &container, "2026.8.24", false).is_err(),
        "a different version is refused rather than silently replacing one somebody read"
    );
}

/// A filter that admits one phase and says nothing else.
fn phased(phase: Phase) -> EventFilter {
    EventFilter {
        include: vec![EventMatcher {
            fields: MatchFields {
                phase: Some(phase),
                ..MatchFields::default()
            },
            ..EventMatcher::default()
        }],
        exclude: Vec::new(),
    }
}

/// The phase every event of one kind was stamped with, from a whole read.
fn phases_of(events: &[onevcs::Envelope], kind: onevcs::EventKind) -> Vec<Phase> {
    events
        .iter()
        .filter(|event| kind_of(event) == kind)
        .map(stamped)
        .collect()
}

// llmlint: ignore[expensive_tests_stay_behind_their_own_edge] a whole publication read
// back by phase: it depends on the publication path and the stream reader together,
// which is the e2e tier's own breadth, and the tier it has always run in.
#[test]
fn a_reviewed_publication_stamps_its_own_branch_push_as_development_and_reads_by_phase() {
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, REVIEWED);
    world.install_fake_host(&origin);
    let session = open(&Git, "feature/phased");
    world.commit_file(
        &session.worktree,
        "one.txt",
        "one\n",
        "feat: add the phased thing",
    );

    let mut whole = EventStream::open(&session.token).expect("the session's stream");
    onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("the publication runs");
    onevcs::close_session(&Providers::real(), &session.token).expect("the session closes");

    let events = whole.read().expect("everything the session wrote");
    // The push that put this branch on the remote so a change request could be
    // opened for it is the work being *made*: it updated the session's own branch.
    assert_eq!(
        phases_of(&events, onevcs::EventKind::Push),
        vec![Phase::Development],
        "a push of the session's own branch is the development phase"
    );
    assert_eq!(
        phases_of(&events, onevcs::EventKind::ChangeOpened),
        vec![Phase::Review]
    );
    assert_eq!(
        phases_of(&events, onevcs::EventKind::SessionOpened),
        vec![Phase::Development]
    );
    assert_eq!(
        phases_of(&events, onevcs::EventKind::SessionClosed),
        vec![Phase::Development]
    );

    // …and a consumer that wants the review of this change names the phase rather
    // than the kinds in it, which is the whole point of there being one.
    let reviewed: Vec<onevcs::EventKind> =
        EventStream::open_filtered(&session.token, phased(Phase::Review))
            .expect("the session's stream, by phase")
            .read()
            .expect("the review of this change")
            .into_iter()
            .map(|event| kind_of(&event))
            .collect();
    // Every kind the lifecycle adds is review too: the draft awaiting its checks,
    // their verdict, the gate run their watch was, and the draft kept for its user's
    // review — and, last, what the publication asked of the host to do it.
    assert_eq!(
        reviewed,
        vec![
            onevcs::EventKind::ChangeOpened,
            onevcs::EventKind::ChangeDrafted,
            onevcs::EventKind::ChecksSettled,
            onevcs::EventKind::GateRun,
            onevcs::EventKind::DraftKeptForReview,
            onevcs::EventKind::RemoteCalls
        ]
    );

    // This repository releases nothing, so the release phase is not one this session
    // has — and a filter that named it would be answered with nothing for ever.
    let refused = EventStream::open_filtered(&session.token, phased(Phase::Release))
        .expect_err("a phase this session cannot produce is refused where it is named");
    let reason = refused.to_string();
    assert!(reason.contains("release"), "{reason}");
    assert!(reason.contains(&session.token.0), "{reason}");
    assert!(
        reason.contains("development, integrate, review"),
        "{reason}"
    );
}

#[test]
fn a_local_direct_publication_stamps_its_base_push_as_integrate_and_has_no_review() {
    let world = World::new();
    inhabit(&world);
    let (_origin, _identity) = hosted(&world, LOCAL);
    let session = open(&Git, "feature/local-phased");
    world.commit_file(
        &session.worktree,
        "one.txt",
        "one\n",
        "feat: land it locally",
    );

    onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("the publication runs");

    let events = EventStream::open(&session.token)
        .expect("the session's stream")
        .read()
        .expect("everything the session wrote");
    // The other target a push can have: a `local-direct` publication squashes onto
    // the *base*, so what this push updated is not the session's branch at all.
    assert_eq!(
        phases_of(&events, onevcs::EventKind::Push),
        vec![Phase::Integrate],
        "a push of the base a squash landed on is the integrate phase"
    );
    assert_eq!(
        phases_of(&events, onevcs::EventKind::MergeCompleted),
        vec![Phase::Integrate]
    );
    // An unfiltered read is still the whole stream: nothing this session produced is
    // in a phase it does not have, so scoping takes nothing away.
    assert!(
        events
            .iter()
            .all(|event| stamped(event) == Phase::Development || stamped(event) == Phase::Integrate),
        "a local-direct session produced something outside its own phases: {:?}",
        events.iter().map(|e| (kind_of(e), stamped(e))).collect::<Vec<_>>()
    );
    assert_eq!(
        EventStream::open(&session.token)
            .expect("the stream again")
            .read()
            .expect("the same read")
            .len(),
        events.len(),
        "a repository that releases nothing reads exactly what it always read"
    );

    // `local-direct` opens no change request, so this session has no review to ask
    // for — and asking is refused by name rather than answered with silence.
    let refused = EventStream::open_filtered(&session.token, phased(Phase::Review))
        .expect_err("a phase this session cannot produce is refused where it is named");
    assert!(refused.to_string().contains("review"), "{refused}");

    // Once the repository's own policy declaration cannot be read, the policy that
    // left this session without a review no longer resolves — so the phase cannot be
    // ruled out, and a filter naming it is admitted rather than refused.
    world.commit_file(
        &world.path("hosted"),
        "onevcs.toml",
        "schema_version = 2\n\n[policy]\nvisibility = \"public\"\n",
        "chore: declare what only a host may say",
    );
    EventStream::open_filtered(&session.token, phased(Phase::Review))
        .expect("an unresolvable policy widens the phases rather than narrowing them");
}

/// A release-targets file for the registered `hosted` identity: one target a probe
/// answers for, and one a person has to do something for.
///
/// Written where this host reads it — `$ONEVCS_HOME/releases.yml` and nowhere else
/// — because that is the only place release targets are configured.
fn releasing(world: &World) {
    std::fs::write(
        world.home().join("releases.yml"),
        r#"version: 1
default:
  adoption: fast
repositories:
  - match: {host: github.com, owner: acme-corp, name: hosted}
    adoption: published
    targets:
      - name: crate
        style: automated
        probe:
          shell: 'echo 1.2.3'
          timeout_seconds: 30
      - name: container
        style: human-step
        action: "Push the image and record the tag."
      - name: wheel
        style: human-step
        action: "Upload the wheel and record its version."
"#,
    )
    .expect("a release-targets file");
}

/// Land one branch's work locally and hand back the session that did it.
fn landed(world: &World, branch: &str, file: &str) -> Session {
    let session = open(&Git, branch);
    world.commit_file(
        &session.worktree,
        file,
        "one\n",
        &format!("feat: add {file}"),
    );
    onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("the publication runs");
    onevcs::close_session(&Providers::real(), &session.token).expect("the session closes");
    session
}

#[test]
fn a_session_read_gains_the_releases_that_carried_its_own_landing_long_after_it_closed() {
    let world = World::new();
    inhabit(&world);
    let (_origin, _identity) = hosted(&world, LOCAL);
    releasing(&world);

    let session = landed(&world, "feature/released", "one.txt");
    let mut reader = EventStream::open(&session.token).expect("the session's stream");
    let opening = reader.read().expect("everything through the close");
    let kinds: Vec<onevcs::EventKind> = opening.iter().map(kind_of).collect();
    assert!(
        kinds.contains(&onevcs::EventKind::SessionClosed),
        "the read reaches the close: {kinds:?}"
    );
    // The publication captured this landing's baseline by running the target's probe,
    // and that ask is on the session's own stream — release phase, and admitted
    // because this repository does configure targets.
    assert_eq!(
        phases_of(&opening, onevcs::EventKind::ReleaseProbed),
        vec![Phase::Release]
    );
    assert!(
        opening.iter().all(|event| event.stream == session.token.0),
        "nothing of another stream is in the session's own read yet"
    );

    // Somebody asks what is released right now, which runs the probe again — on the
    // *identity's* stream this time, outside every session.
    onevcs::release_latest("hosted", Some(&"crate".parse().expect("a target name")))
        .expect("the probe answers");
    assert!(
        reader.read().expect("nothing new").is_empty(),
        "a probe is not a release, and the identity's ask is not this session's"
    );

    // A second session lands work of its own and its human step is released first,
    // so the stream this read joins already holds a release of another landing.
    let other = landed(&world, "feature/unrelated", "two.txt");
    let container = "container".parse().expect("a target name");
    onevcs::acknowledge_release(&other.token.0, &container, "9.9.9", false)
        .expect("the other landing's release is recorded");
    assert!(
        reader.read().expect("nothing new").is_empty(),
        "another landing's release is not this session's"
    );

    // …and then this landing's own is recorded. The read gains exactly the two
    // events that say so, on the producer's own stream and at the producer's own
    // sequence, long after this session closed.
    let acknowledged = onevcs::acknowledge_release(&session.token.0, &container, "2.0.0", false)
        .expect("this landing's release is recorded");
    let fresh = reader.read().expect("what the release added");
    assert_eq!(
        fresh.iter().map(kind_of).collect::<Vec<_>>(),
        vec![
            onevcs::EventKind::ReleaseAcknowledged,
            onevcs::EventKind::ReleaseObserved
        ],
        "the release that carried this work, and nothing else of that stream"
    );
    for event in &fresh {
        assert_eq!(stamped(event), Phase::Release);
        assert_eq!(
            event.payload["landing_commit"],
            acknowledged.landing_commit.as_str(),
            "every correlated event is this session's landing"
        );
        assert_ne!(
            event.stream, session.token.0,
            "a correlated event keeps the stream its producer wrote"
        );
        assert!(
            !event.labels.extra.contains_key("session"),
            "a release happens outside every session"
        );
    }
    // Per-stream sequences, untouched: the correlated events carry the release
    // stream's own numbering rather than being renumbered into this session's.
    assert_eq!(
        fresh.iter().map(|event| event.seq).collect::<Vec<_>>(),
        vec![fresh[0].seq, fresh[0].seq + 1]
    );
    assert!(
        fresh[0].seq > 1,
        "the release stream numbered these behind the other landing's, not from one"
    );
    assert_eq!(
        opening.last().expect("the session wrote events").seq as usize,
        opening.len(),
        "the session's own stream is whole, so a gap in it still means a lost event"
    );
    // Reading again adds nothing: a release that carried this work happens once.
    assert!(reader.read().expect("nothing new").is_empty());
}

#[test]
fn a_session_whose_branch_kept_committing_after_it_landed_still_gains_that_landings_releases() {
    // The correlation asks one question — what commit did this session's work reach
    // its base at — and a branch a retry continued still has that answer: the landing
    // is on the base and the commits above it are simply not in it. A reader that
    // took "there is work left to publish" for "nothing landed" would leave a
    // consumer waiting on a release that has already happened, which is the failure
    // this whole answer exists for, reached through the third of its readers.
    let world = World::new();
    inhabit(&world);
    let (_origin, _identity) = hosted(&world, LOCAL);
    releasing(&world);

    // Landed, and then the branch goes on past its landing before the session closes,
    // carrying something the landing never saw — so the close hands it back rather than
    // retiring it, since it holds work beyond its base.
    let session = open(&Git, "feature/released-then-more");
    world.commit_file(&session.worktree, "one.txt", "one\n", "feat: add one.txt");
    onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("the publication runs");
    world.commit_file(
        &session.worktree,
        "two.txt",
        "two\n",
        "feat: and then the rest",
    );
    onevcs::close_session(&Providers::real(), &session.token).expect("the session closes");

    let mut reader = EventStream::open(&session.token).expect("the session's stream");
    let opening = reader.read().expect("everything through the close");
    assert!(
        opening.iter().all(|event| event.stream == session.token.0),
        "nothing of another stream is in the session's own read yet"
    );

    let container = "container".parse().expect("a target name");
    let acknowledged = onevcs::acknowledge_release(&session.token.0, &container, "3.0.0", false)
        .expect("the release of what this session landed is recorded");
    let fresh = reader.read().expect("what the release added");
    assert_eq!(
        fresh.iter().map(kind_of).collect::<Vec<_>>(),
        vec![
            onevcs::EventKind::ReleaseAcknowledged,
            onevcs::EventKind::ReleaseObserved
        ],
        "the release that carried this session's landing reaches its reader, whatever \
         the branch has done since"
    );
    for event in &fresh {
        assert_eq!(
            event.payload["landing_commit"],
            acknowledged.landing_commit.as_str(),
            "and it is correlated by the landing the tiers named: {event:?}"
        );
    }
}

/// Which of the two halves of a correlation a reader saw first.
///
/// A release is recorded where it happens and a landing becomes readable where the
/// history is, so a reader is asked in both orders and neither is the odd one out.
#[derive(Debug, Clone, Copy)]
enum Visible {
    /// The reader could decide this session's landing before any release naming it
    /// was recorded — a session that lands and is released afterwards.
    LandingFirst,
    /// The releases were already recorded when the reader was first asked, and the
    /// landing they name could not be decided yet — the copy that answers where the
    /// work landed was not there when the question was put to it.
    RecordsFirst,
}

#[test]
fn a_release_reaches_its_session_in_whichever_order_it_and_the_landing_became_visible() {
    // The join has two halves that become true independently, and a reader that
    // answered from whichever it saw first would drop a release that was recorded
    // while the landing could not yet be read — a consumer holding for a human step
    // that has already been performed, waiting for ever on work that is finished.
    // Both orders are asked of the same reader over the same records, and both are
    // held to the same answer.
    for visible in [Visible::LandingFirst, Visible::RecordsFirst] {
        let world = World::new();
        inhabit(&world);
        let (_origin, _identity) = hosted(&world, LOCAL);
        releasing(&world);

        let session = landed(&world, "feature/released", "one.txt");
        let mut reader = EventStream::open(&session.token).expect("the session's stream");
        assert!(
            !reader
                .read()
                .expect("everything through the close")
                .is_empty(),
            "{visible:?}: the session wrote its own events"
        );

        // Another landing of the same repository is released first, so the record
        // this read joins already holds a release that is not this session's.
        let other = landed(&world, "feature/unrelated", "two.txt");
        let container: onevcs::TargetName = "container".parse().expect("a target name");
        onevcs::acknowledge_release(&other.token.0, &container, "9.9.9", false)
            .expect("the other landing's release is recorded");

        // Both of this landing's own targets, because the report this fixes was a
        // read that handed back one of an identity's targets and dropped the other:
        // "every release record that names this landing" is what the read owes, and
        // a single record cannot tell that apart from "the first one that matches".
        let wheel: onevcs::TargetName = "wheel".parse().expect("a target name");
        let token = &session.token.0;
        let record_this_landings_releases = || {
            let acknowledged = onevcs::acknowledge_release(token, &container, "2.0.0", false)
                .expect("this landing's container release is recorded");
            onevcs::acknowledge_release(token, &wheel, "3.0.0", false)
                .expect("this landing's wheel release is recorded");
            acknowledged
        };

        let acknowledged = match visible {
            Visible::LandingFirst => {
                assert!(
                    reader.read().expect("nothing new").is_empty(),
                    "another landing's release is not this session's"
                );
                record_this_landings_releases()
            }
            Visible::RecordsFirst => {
                let acknowledged = record_this_landings_releases();
                // The checkout every publication fast-forwards is where a landing is
                // decided from, and it is not always there when a reader asks: a copy
                // being re-made, or a mount that is not up yet, leaves the landing
                // undecidable while the releases naming it are already on record.
                std::fs::rename(world.path("hosted"), world.path("hosted-away"))
                    .expect("the copy that answers where the work landed goes away");
                assert!(
                    reader
                        .read()
                        .expect("a read while the landing cannot be decided")
                        .is_empty(),
                    "nothing is this session's until something says where its work landed"
                );
                std::fs::rename(world.path("hosted-away"), world.path("hosted"))
                    .expect("the copy comes back");
                acknowledged
            }
        };

        // The first read taken once both are true, whichever of them was true first.
        let fresh = reader.read().expect("what the release added");
        assert_eq!(
            fresh.iter().map(kind_of).collect::<Vec<_>>(),
            vec![
                onevcs::EventKind::ReleaseAcknowledged,
                onevcs::EventKind::ReleaseObserved,
                onevcs::EventKind::ReleaseAcknowledged,
                onevcs::EventKind::ReleaseObserved
            ],
            "{visible:?}: the releases that carried this work, and nothing else"
        );
        assert_eq!(
            fresh
                .iter()
                .map(|event| (
                    event.payload["target"].as_str().expect("a target name"),
                    event.payload["version"].as_str().expect("a version")
                ))
                .collect::<Vec<_>>(),
            vec![
                ("container", "2.0.0"),
                ("container", "2.0.0"),
                ("wheel", "3.0.0"),
                ("wheel", "3.0.0")
            ],
            "{visible:?}: every target this landing was released for, not the first of them"
        );
        for event in &fresh {
            assert_eq!(stamped(event), Phase::Release, "{visible:?}");
            assert_eq!(
                event.payload["landing_commit"],
                acknowledged.landing_commit.as_str(),
                "{visible:?}: every correlated event is this session's landing"
            );
            assert_ne!(
                event.payload["version"], "9.9.9",
                "{visible:?}: another landing's release reached this session"
            );
        }
        // …and once, in either order: a release that carried this work happens once,
        // and a reader that had to weigh it twice must not hand it over twice.
        assert!(
            reader.read().expect("nothing new").is_empty(),
            "{visible:?}: a release already handed back arrived a second time"
        );
    }
}

#[test]
fn the_session_record_names_the_session_that_continued_its_branch() {
    let world = World::new();
    inhabit(&world);
    let (_origin, _identity) = hosted(&world, LOCAL);
    let providers = Providers::real();

    let first = open(&Git, "feature/continued");
    world.commit_file(
        &first.worktree,
        "one.txt",
        "one\n",
        "feat: the first attempt",
    );
    onevcs::close_session(&providers, &first.token).expect("the first session closes");
    assert_eq!(
        onevcs::session(&providers, &first.token)
            .expect("the record")
            .retried_by,
        None,
        "nothing has continued this branch yet"
    );

    // A second session over the same name continues the branch, and the record of
    // the first says which one — which is the only link between two copies of one
    // branch, and what a consumer asking "what became of this session" follows.
    let second = open(&Git, "feature/continued");
    assert_eq!(
        onevcs::session(&providers, &first.token)
            .expect("the record")
            .retried_by,
        Some(second.token.clone()),
        "the older record names the session that continued its branch"
    );
    assert_eq!(
        onevcs::session(&providers, &second.token)
            .expect("the record")
            .retried_by,
        None,
        "the newest session of a chain names nobody"
    );
}

#[test]
fn a_phase_a_session_no_longer_has_is_dropped_in_silence_and_refused_when_it_is_named() {
    // The two halves of the same rule, on one session that really did write events
    // in the phase: an operator who stops releasing a repository has not asked for
    // anything, so the release events already on its stream stop arriving without a
    // word — and a consumer that *names* the phase is told, because a filter
    // answered with nothing and a session that did nothing look alike.
    let world = World::new();
    inhabit(&world);
    let (_origin, _identity) = hosted(&world, LOCAL);
    releasing(&world);

    let session = landed(&world, "feature/probed", "one.txt");
    let while_releasing = EventStream::open(&session.token)
        .expect("the session's stream")
        .read()
        .expect("everything the session wrote");
    assert_eq!(
        phases_of(&while_releasing, onevcs::EventKind::ReleaseProbed),
        vec![Phase::Release],
        "the publication captured a baseline, which is a release-phase event"
    );

    // The operator stops releasing this repository. The events are still in the
    // file, byte for byte; what changed is which phases this session has.
    std::fs::remove_file(world.home().join("releases.yml")).expect("the targets file was there");
    let after = EventStream::open(&session.token)
        .expect("the session's stream")
        .read()
        .expect("what a repository that releases nothing reads");
    assert!(
        phases_of(&after, onevcs::EventKind::ReleaseProbed).is_empty(),
        "a phase this session no longer has is dropped: {:?}",
        after
            .iter()
            .map(|e| (kind_of(e), stamped(e)))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        after.len(),
        while_releasing.len()
            - while_releasing
                .iter()
                .filter(|event| stamped(event) == Phase::Release)
                .count(),
        "…and nothing else was dropped with it"
    );

    let refused = EventStream::open_filtered(&session.token, phased(Phase::Release))
        .expect_err("naming it is the case that is told");
    assert!(refused.to_string().contains("release"), "{refused}");
}

/// The file this identity's releases are recorded on, found the only way a journey
/// can: by looking under the state root. Nothing hands the name out, which is the
/// point — a consumer of a *session* never has it.
fn release_record_of(world: &World) -> std::path::PathBuf {
    std::fs::read_dir(world.home().join("streams"))
        .expect("a streams directory")
        .flatten()
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("releases-"))
        })
        .expect("the identity recorded its releases somewhere under the state root")
}

#[test]
fn a_release_record_that_is_not_what_a_writer_left_is_refused_where_the_session_reads_it() {
    // A correlated read is a reader of *values*, so it is held to what one is held
    // to: a line it cannot parse, a line belonging to another stream, and a release
    // that names no landing commit are each refused where they are read. The last is
    // the one this join could most easily get wrong — reading it as "not this
    // session's" is indistinguishable from a release of another landing, which is a
    // consumer waiting for ever on one that already happened.
    //
    // Every refusal names the line and the repository it is about, and none of them
    // names the stream those releases are recorded on: that address is not a
    // consumer's, and a refusal is the easiest place for it to escape.
    for (damage, expected) in [
        (Damage::Unparseable, "is not an event envelope"),
        (Damage::AnotherStream, "carries an event of another stream"),
        (Damage::Nameless, "names no landing commit"),
    ] {
        let world = World::new();
        inhabit(&world);
        let (_origin, _identity) = hosted(&world, LOCAL);
        releasing(&world);

        let session = landed(&world, "feature/damaged", "one.txt");
        let identity = onevcs::session(&Providers::real(), &session.token)
            .expect("the session record")
            .identity;
        EventStream::open(&session.token)
            .expect("the session's stream")
            .read()
            .expect("everything through the close");
        let container = "container".parse().expect("a target name");
        onevcs::acknowledge_release(&session.token.0, &container, "2.0.0", false)
            .expect("this landing's release is recorded");

        // llmlint: ignore-block[tests_mirror_real_usage] the *file* is the input under test.
        // A writer appends whole envelopes of its own stream, and every release event this
        // crate writes carries the commit — `acknowledge` refuses a reference that has not
        // landed — so no public interface can produce any of these three. That is exactly
        // why a reader has to answer for finding one: this is what a torn write, a damaged
        // disk, or a newer `onevcs` sharing this state root leaves behind. The same posture
        // the corrupted-session-stream journeys above take.
        let record = release_record_of(&world);
        let recorded = std::fs::read_to_string(&record).expect("the release record");
        let damaged = match damage {
            Damage::Unparseable => "{\"v\": 1}\n".to_owned(),
            Damage::AnotherStream => std::fs::read_to_string(
                world
                    .home()
                    .join("streams")
                    .join(format!("{}.ndjson", session.token.0)),
            )
            .expect("the session's own stream"),
            Damage::Nameless => recorded
                .lines()
                .map(|line| {
                    let mut event: serde_json::Value =
                        serde_json::from_str(line).expect("every line is an envelope");
                    event["payload"]
                        .as_object_mut()
                        .expect("a payload is an object")
                        .remove("landing_commit");
                    format!("{event}\n")
                })
                .collect(),
        };
        std::fs::write(&record, damaged).expect("a release record no writer left");
        // llmlint: ignore-end[tests_mirror_real_usage]

        let refused = EventStream::open(&session.token)
            .expect("the session's stream is still there")
            .read()
            .expect_err("a release record that is not what a writer left is refused");
        let reason = refused.to_string();
        assert!(reason.contains("line 1"), "{damage:?}: {reason}");
        assert!(reason.contains(expected), "{damage:?}: {reason}");
        assert!(reason.contains(&identity), "{damage:?}: {reason}");
        assert!(
            !reason.contains("releases-"),
            "{damage:?} handed over the address this join keeps private: {reason}"
        );
    }
}

/// The three ways a release record stops being what a writer left.
#[derive(Debug, Clone, Copy)]
enum Damage {
    /// A line that is not an envelope at all.
    Unparseable,
    /// An envelope of another stream, in this file.
    AnotherStream,
    /// A release that names no landing commit, so nothing can say which work it
    /// released.
    Nameless,
}

#[test]
fn a_release_record_this_host_has_and_cannot_see_is_a_refusal_rather_than_no_releases() {
    // The distinction the whole feature rests on, one level down: a repository that
    // has recorded no release and a record this host cannot read are different
    // facts, and answering the second as the first would have a consumer waiting on
    // a release that is sitting right there.
    let world = World::new();
    inhabit(&world);
    let (_origin, _identity) = hosted(&world, LOCAL);
    releasing(&world);

    let session = landed(&world, "feature/unreadable", "one.txt");
    let identity = onevcs::session(&Providers::real(), &session.token)
        .expect("the session record")
        .identity;
    let container = "container".parse().expect("a target name");
    onevcs::acknowledge_release(&session.token.0, &container, "2.0.0", false)
        .expect("this landing's release is recorded");

    // llmlint: ignore-block[tests_mirror_real_usage] the *filesystem* is the input under
    // test. A record this host has and cannot see is what a permission change, a mount
    // that went away, or a half-restored backup leaves; no interface of this crate can
    // produce one, which is why the reader has to answer for meeting it.
    let record = release_record_of(&world);
    std::fs::remove_file(&record).expect("the record was there");
    std::fs::create_dir(&record).expect("something in its place that is not a file");
    // llmlint: ignore-end[tests_mirror_real_usage]

    let refused = EventStream::open(&session.token)
        .expect("the session's stream is still there")
        .read()
        .expect_err("a record this host has and cannot see is not `no releases`");
    let reason = refused.to_string();
    assert!(reason.contains("cannot be read"), "{reason}");
    assert!(reason.contains(&identity), "{reason}");
    assert!(
        !reason.contains("releases-"),
        "a refusal handed over the address this join keeps private: {reason}"
    );
}

#[test]
fn a_release_targets_document_this_build_cannot_read_rules_no_phase_out() {
    // Every answer the phase derivation cannot reach widens the set rather than
    // narrowing it, because a read that quietly left events out is indistinguishable
    // from a session that never wrote them. A malformed release-targets file is one
    // such answer: it is refused, by name, where a *release verb* meets it — and it
    // is not this reader's business to decide from it that a repository releases
    // nothing.
    let world = World::new();
    inhabit(&world);
    let (_origin, _identity) = hosted(&world, LOCAL);
    releasing(&world);
    let session = landed(&world, "feature/misconfigured", "one.txt");

    std::fs::write(
        world.home().join("releases.yml"),
        "version: 1\ndefault: [\n",
    )
    .expect("a release-targets file nothing can read");

    // The verb that is about releases says so, naming the file.
    let refused = onevcs::release_targets("hosted")
        .expect_err("a malformed release-targets file is refused where it is read");
    assert!(refused.to_string().contains("releases.yml"), "{refused}");

    // The session's stream is still the session's stream, and naming the phase is
    // still answered rather than refused.
    let events = EventStream::open_filtered(&session.token, phased(Phase::Release))
        .expect("a document this build cannot read rules no phase out")
        .read()
        .expect("the release phase of this session");
    assert!(
        events
            .iter()
            .all(|event| kind_of(event) == onevcs::EventKind::ReleaseProbed),
        "{:?}",
        events.iter().map(kind_of).collect::<Vec<_>>()
    );
}

/// A policy that opens a change request and asks the host to land it on its own
/// clock, which is the one a draft has to hold back as firmly as any other.
const AUTOMATED: &str = "{publication: change-auto, approvals: none}";

/// A policy that asks the host to merge the change now.
const DIRECT: &str = "{publication: change-direct, approvals: none}";

/// The reason a fast-adopting caller drafts a change request with, with the two
/// fields a journey varies to make one unusable.
fn awaiting_a_release_with(reference: &str, because: &str) -> DraftReason {
    DraftReason::AwaitingRelease {
        awaiting: "github.com/acme-corp/upstream".to_owned(),
        target: TargetName::try_from("crate".to_owned()).expect("a target name"),
        reference: reference.to_owned(),
        because: because.to_owned(),
    }
}

/// The reason a fast-adopting caller drafts a change request with: the work is done
/// and the dependency is still pinned to a branch.
pub(crate) fn awaiting_a_release() -> DraftReason {
    DraftReason::AwaitingRelease {
        awaiting: "github.com/acme-corp/upstream".to_owned(),
        target: TargetName::try_from("crate".to_owned()).expect("a target name"),
        reference: "feature/the-pinned-branch".to_owned(),
        because: "the dependency is pinned to a branch until crate 2.0 is released".to_owned(),
    }
}

/// The `change-drafted` records that carry a caller's reason — every one but the
/// lifecycle's own draft awaiting its checks, which no caller asked for.
fn reasons_recorded(world: &World, token: &str) -> Vec<serde_json::Value> {
    world
        .events_of(token, "change-drafted")
        .into_iter()
        .filter(|event| event["payload"]["kind"] != "awaiting-checks")
        .collect()
}

/// A session on `branch` over the registered repository, with one commit on it —
/// real git, in the run clone the real repository side cut.
pub(crate) fn worked(world: &World, branch: &str) -> Session {
    let session = open(&Git, branch);
    world.commit_file(
        &session.worktree,
        "one.txt",
        "one\n",
        &format!("feat: the work on {branch}"),
    );
    session
}

/// The commit a bare origin has one of its branches at, or nothing where it has no
/// such branch — which is how a journey says the base did not move.
pub(crate) fn origin_tip(world: &World, origin: &std::path::Path, branch: &str) -> Option<String> {
    let read = world.git_raw(origin, &["rev-parse", &format!("refs/heads/{branch}")]);
    read.status
        .success()
        .then(|| String::from_utf8_lossy(&read.stdout).trim().to_owned())
}

#[test]
fn a_publication_opens_a_draft_carrying_its_reason_and_a_later_one_lifts_it() {
    // Fast adoption's whole point: the work goes as far as a change request and
    // stops short of the merge that would make a git pin permanent. Real git against
    // a real bare origin, and a supplied host — which is the only side that can say
    // what the *create call* was actually given, because a host renders a draft's
    // state and never its reason.
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, OPEN);
    let host = MemoryHost::new();
    let providers = Providers {
        vcs: &Git,
        hosting: &host,
    };
    let session = worked(&world, "feature/drafted");
    let base = origin_tip(&world, &origin, "main");
    let reason = awaiting_a_release();

    let published = onevcs::publish(
        &providers,
        &session.token,
        &PublishRequest {
            policy: None,
            title: None,
            body: Some(DRAFTED.to_owned()),
            draft: Some(reason.clone()),
            term_scope: Default::default(),
            defer_checks: false,
            adopt: None,
        },
    )
    .expect("the publication runs");

    // Its own ending, not a shade of `ChangeOpen`: what a caller acts on is whether
    // this change can land, and it cannot.
    let url = match &published.outcome {
        PublishOutcome::ChangeDraft(url) => url.clone(),
        other => panic!("a drafted publication opens a draft, not {other:?}"),
    };
    assert!(
        published.outcome.describe().contains("draft"),
        "and the rendering says so too: {}",
        published.outcome.describe()
    );

    // The create call asked for a draft and carried the reason: read off the host's
    // own record of what it was handed rather than off the value passed in.
    let opened = host.state().changes[0].clone();
    assert_eq!(opened.url, url);
    assert_eq!(
        host.state().drafts.get(&opened.id),
        Some(&reason),
        "the host was given the whole reason, not a flag"
    );
    assert!(
        host.for_repo("acme-corp/hosted")
            .expect("a host")
            .is_draft(&opened)
            .expect("the host says whether it is holding it"),
        "the change request the host holds really is a draft"
    );

    // The reason is in the publication record and nowhere else. The body is the one
    // the caller drafted, byte for byte, with nothing of the reason appended to it.
    let drafted = world.events_of(&session.token.0, "change-drafted");
    assert_eq!(drafted.len(), 1, "{drafted:?}");
    // Today's four fields, plus the kind that says which reason this is — so a
    // consumer reading the record routes on `kind` and reads the fields of that kind.
    let DraftReason::AwaitingRelease {
        awaiting,
        target,
        reference,
        because,
    } = &reason
    else {
        panic!("a fast-adopting caller's reason awaits a release");
    };
    assert_eq!(drafted[0]["payload"]["kind"], "awaiting-release");
    assert_eq!(drafted[0]["payload"]["awaiting"], *awaiting);
    assert_eq!(drafted[0]["payload"]["target"], target.to_string());
    assert_eq!(drafted[0]["payload"]["reference"], *reference);
    assert_eq!(drafted[0]["payload"]["because"], *because);
    assert_eq!(drafted[0]["payload"]["url"], url.to_string());
    assert_eq!(drafted[0]["phase"], "review");
    assert_eq!(
        host.state().bodies.get(&opened.id).map(String::as_str),
        Some(DRAFTED),
        "the body is the caller's, and the reason is not written into it"
    );
    for span in [because.as_str(), awaiting.as_str()] {
        assert!(
            !host.state().bodies[&opened.id].contains(span),
            "nothing of the reason is rendered into the change request body"
        );
    }

    // Nothing merged it, and no base moved while the draft stood.
    assert!(host.state().merges.is_empty(), "{:?}", host.state().merges);
    assert_eq!(origin_tip(&world, &origin, "main"), base);

    // …and a later publication carrying no reason lifts it. That is the whole lift:
    // the caller that republishes with the pin moved is the one saying the reason no
    // longer holds.
    let lifted = onevcs::publish(&providers, &session.token, &PublishRequest::default())
        .expect("the second publication runs");
    assert_eq!(lifted.outcome, PublishOutcome::ChangeOpen(url.clone()));
    assert_eq!(
        host.state().made_ready,
        vec![opened.id.clone()],
        "the lift asked the host once"
    );
    assert!(
        !host
            .for_repo("acme-corp/hosted")
            .expect("a host")
            .is_draft(&opened)
            .expect("the host answers"),
        "and the change request is not a draft any more"
    );
    assert_eq!(
        host.state().changes.len(),
        1,
        "the lift adopted the change request rather than opening a second"
    );
    let events = world.events_of(&session.token.0, "draft-lifted");
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["payload"]["url"], url.to_string());
    assert_eq!(events[0]["phase"], "review");

    // Lifting again succeeds, changes nothing, and reports the original: the host is
    // asked for nothing the second time, because it is no longer holding anything.
    let again = onevcs::publish(&providers, &session.token, &PublishRequest::default())
        .expect("the third publication runs");
    assert_eq!(again.outcome, lifted.outcome);
    assert_eq!(
        host.state().made_ready,
        vec![opened.id],
        "a second lift asks the host for nothing"
    );
    assert_eq!(
        world.events_of(&session.token.0, "draft-lifted").len(),
        1,
        "and records nothing further"
    );
}

#[test]
fn a_draft_is_merged_by_nothing_under_any_policy_this_crate_publishes_under() {
    // "Unmergeable in that state" is the property the whole draft exists for, and it
    // has to hold under every policy — including the two that ask the host to land
    // the change rather than leaving it open. A draft that armed auto-merge would be
    // exactly the failure this guards: the host would land it on its own clock, with
    // the temporary pin in it.
    for (rules, policy) in [
        (REVIEWED, MergePolicy::ChangeOpen),
        (AUTOMATED, MergePolicy::ChangeAuto),
        (DIRECT, MergePolicy::ChangeDirect),
    ] {
        let world = World::new();
        inhabit(&world);
        let (origin, _identity) = hosted(&world, rules);
        // Green required checks, so nothing but the draft itself is holding this
        // change back: a host asked to land it would.
        let host = MemoryHost::seeded(HostState {
            authenticated_user: "tester".to_owned(),
            checks: [(
                ChangeId("1".to_owned()),
                vec![Check {
                    name: "gate".to_owned(),
                    status: "completed".to_owned(),
                    conclusion: Some("success".to_owned()),
                    required: true,
                    head: None,
                    url: None,
                    started_at: None,
                    completed_at: None,
                }],
            )]
            .into_iter()
            .collect(),
            ..HostState::default()
        });
        let session = worked(&world, "feature/held");
        let base = origin_tip(&world, &origin, "main");

        let published = onevcs::publish(
            &Providers {
                vcs: &Git,
                hosting: &host,
            },
            &session.token,
            &PublishRequest {
                policy: None,
                title: None,
                body: None,
                draft: Some(awaiting_a_release()),
                term_scope: Default::default(),
                defer_checks: false,
                adopt: None,
            },
        )
        .expect("the publication runs");

        assert!(
            matches!(published.outcome, PublishOutcome::ChangeDraft(_)),
            "{policy:?} must stop at the draft: {published:?}"
        );
        assert_eq!(published.policy, policy);
        assert!(
            host.state().merges.is_empty(),
            "{policy:?} asked the host to merge a draft: {:?}",
            host.state().merges
        );
        assert_eq!(
            origin_tip(&world, &origin, "main"),
            base,
            "{policy:?} advanced a base from a draft"
        );
        for absent in ["change-merged", "merge-queued", "merge-completed"] {
            assert!(
                world.events_of(&session.token.0, absent).is_empty(),
                "{policy:?} recorded {absent} for a draft"
            );
        }
    }
}

#[test]
fn a_local_direct_publication_refuses_a_draft_by_name_before_anything_is_pushed() {
    // The fourth policy, and the one that cannot express a draft at all: it squashes
    // the branch onto its base and opens no change request, so honouring the request
    // would land the work carrying the very pin the draft exists to hold back.
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, LOCAL);
    let host = MemoryHost::new();
    let session = worked(&world, "feature/undraftable");
    let base = origin_tip(&world, &origin, "main");

    let published = onevcs::publish(
        &Providers {
            vcs: &Git,
            hosting: &host,
        },
        &session.token,
        &PublishRequest {
            policy: None,
            title: None,
            body: None,
            draft: Some(awaiting_a_release()),
            term_scope: Default::default(),
            defer_checks: false,
            adopt: None,
        },
    )
    .expect("the publication runs and reports what stopped it");

    let PublishOutcome::Failed { kind, reason, .. } = &published.outcome else {
        panic!("local-direct cannot draft: {published:?}");
    };
    assert_eq!(*kind, FailureKind::Invalid);
    assert!(
        reason.contains("local-direct") && reason.contains("github.com/acme-corp/upstream"),
        "the refusal names the policy and what the draft was waiting for: {reason}"
    );
    assert_eq!(
        origin_tip(&world, &origin, "main"),
        base,
        "nothing was pushed and nothing landed"
    );
    assert!(host.state().changes.is_empty());
}

#[test]
fn a_publication_that_asks_for_no_draft_opens_an_ordinary_change_request() {
    // The other half of the same seam, and the one every existing caller is: a
    // publication with no reason gives no reason — the change request it opens is the
    // lifecycle's draft awaiting its checks, never one carrying a reason, and once
    // they are green (this host requires none) it is lifted. It carries the body that
    // was drafted for it.
    let world = World::new();
    inhabit(&world);
    let (_origin, _identity) = hosted(&world, OPEN);
    let host = MemoryHost::new();
    let session = worked(&world, "feature/undrafted");

    let published = onevcs::publish(
        &Providers {
            vcs: &Git,
            hosting: &host,
        },
        &session.token,
        &PublishRequest {
            policy: None,
            title: None,
            body: Some(DRAFTED.to_owned()),
            draft: None,
            term_scope: Default::default(),
            defer_checks: false,
            adopt: None,
        },
    )
    .expect("the publication runs");

    let opened = host.state().changes[0].clone();
    assert_eq!(
        published.outcome,
        PublishOutcome::ChangeOpen(opened.url.clone())
    );
    assert!(
        !host
            .for_repo("acme-corp/hosted")
            .expect("a host")
            .is_draft(&opened)
            .expect("the host answers"),
        "a publication that asked for no draft leaves no draft standing once green"
    );
    assert!(
        host.state().drafts.is_empty() && host.state().awaiting_checks.contains(&opened.id),
        "no reason was recorded, and the change opened as a draft awaiting its checks"
    );
    assert_eq!(
        host.state().made_ready,
        vec![opened.id.clone()],
        "lifted once"
    );
    assert_eq!(
        host.state().bodies.get(&opened.id).map(String::as_str),
        Some(DRAFTED),
        "and it carries the body that was drafted for it"
    );
    assert!(
        reasons_recorded(&world, &session.token.0).is_empty(),
        "nothing recorded a reason"
    );
    let drafted = world.events_of(&session.token.0, "change-drafted");
    assert_eq!(drafted.len(), 1, "{drafted:?}");
    assert_eq!(drafted[0]["payload"]["kind"], "awaiting-checks");
}

#[test]
fn a_draft_reason_that_would_not_render_as_itself_is_refused_where_it_arrives() {
    // Every field of the reason is printed — in a refusal, and in the record a
    // consumer reads back — so a value that renders as something other than itself
    // is not one. Refused before the fetch, before the push, and before any host is
    // asked, which is where input is rejected.
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, REVIEWED);
    let host = MemoryHost::new();
    let base = origin_tip(&world, &origin, "main");

    for (branch, field, unusable) in [
        (
            "feature/unusable-because",
            "the reason the change is not ready",
            awaiting_a_release_with("feature/the-pinned-branch", ""),
        ),
        (
            "feature/unusable-reference",
            "the reference the change is pinned to",
            awaiting_a_release_with("feature/two\nlines", "the pin moves when the release lands"),
        ),
        // The held kind is held to the same rule, at the same boundary: its one field
        // is printed on one line too.
        (
            "feature/unusable-held",
            "the reason the session is holding the change",
            DraftReason::Held {
                because: "held\nacross two lines".to_owned(),
            },
        ),
    ] {
        let session = worked(&world, branch);
        let published = onevcs::publish(
            &Providers {
                vcs: &Git,
                hosting: &host,
            },
            &session.token,
            &PublishRequest {
                policy: None,
                title: None,
                body: None,
                draft: Some(unusable),
                term_scope: Default::default(),
                defer_checks: false,
                adopt: None,
            },
        )
        .expect("the publication runs and reports what stopped it");
        let PublishOutcome::Failed { kind, reason, .. } = &published.outcome else {
            panic!("an unusable reason is refused: {published:?}");
        };
        assert_eq!(*kind, FailureKind::Invalid);
        assert!(reason.contains(field), "{reason}");
    }
    assert!(
        host.state().changes.is_empty(),
        "nothing reached the host, and nothing was pushed"
    );
    assert_eq!(origin_tip(&world, &origin, "main"), base);
}

#[test]
fn a_host_that_will_not_say_whether_it_drafted_the_change_is_not_read_as_having_done_so() {
    // The one shape that must never be inferred here: a host whose `open_change` was
    // written before this field ignores it silently, and a publication that reported
    // `ChangeDraft` from having *asked* would tell a caller the work is held back
    // while the host will merge it on its next green check. So the state is read back
    // off the host, and a host that cannot say is exit code 70 — the seam behind the
    // request has no body — rather than a draft nobody is holding.
    struct Earlier;
    impl RemoteHost for Earlier {
        fn authenticated_user(&self) -> onevcs::Result<String> {
            Ok("tester".to_owned())
        }
        fn open_change(&self, req: onevcs::ChangeSpec) -> onevcs::Result<ChangeRequest> {
            Ok(ChangeRequest {
                id: ChangeId("1".to_owned()),
                url: onevcs::Url::parse("https://github.com/acme-corp/hosted/pull/1")
                    .expect("a URL"),
                head_sha: onevcs::Sha("0f1e2d3".to_owned()),
                base: req.base,
            })
        }
        fn find_changes(&self, _: &str, _: &str) -> onevcs::Result<Vec<ChangeRequest>> {
            Ok(Vec::new())
        }
        fn change_checks(&self, _: &ChangeRequest) -> onevcs::Result<onevcs::ChangeChecks> {
            unreachable!("a draft never reaches the checks")
        }
        fn check_log(&self, _: &ChangeRequest, _: &Check) -> onevcs::Result<onevcs::ArtifactId> {
            unreachable!("a draft never reaches the checks")
        }
        fn merge(&self, _: &ChangeRequest, _: MergePolicy) -> onevcs::Result<MergeOutcome> {
            unreachable!("a draft is merged by nothing")
        }
    }
    struct Only;
    impl Hosting for Only {
        fn for_repo(&self, _: &str) -> onevcs::Result<Box<dyn RemoteHost>> {
            Ok(Box::new(Earlier))
        }
    }

    let world = World::new();
    inhabit(&world);
    let (_origin, _identity) = hosted(&world, REVIEWED);
    let session = worked(&world, "feature/unanswered");

    let published = onevcs::publish(
        &Providers {
            vcs: &Git,
            hosting: &Only,
        },
        &session.token,
        &PublishRequest {
            policy: None,
            title: None,
            body: None,
            draft: Some(awaiting_a_release()),
            term_scope: Default::default(),
            defer_checks: false,
            adopt: None,
        },
    )
    .expect("the publication runs and reports what stopped it");

    let PublishOutcome::Failed { kind, reason, .. } = &published.outcome else {
        panic!("a host that cannot say must not be read as having drafted: {published:?}");
    };
    assert_eq!(*kind, FailureKind::NotImplemented);
    assert_eq!(kind.exit_code(), 70);
    assert!(reason.contains("is_draft"), "{reason}");
}

#[test]
fn the_real_host_is_asked_for_a_draft_and_asked_to_lift_it() {
    // The same seam through `GitHub` itself: the argv this build hands `gh` is what
    // decides whether a real pull request opens as a draft and whether it is ever
    // taken out of one, and only a journey through the real implementation can say
    // what that argv was. Real git against a real bare origin, and the substituted
    // `gh` every journey in this suite drives.
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, OPEN);
    world.install_fake_host(&origin);
    let session = worked(&world, "feature/really-drafted");

    let published = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest {
            policy: None,
            title: None,
            body: None,
            draft: Some(awaiting_a_release()),
            term_scope: Default::default(),
            defer_checks: false,
            adopt: None,
        },
    )
    .expect("the publication runs");
    let url = match &published.outcome {
        PublishOutcome::ChangeDraft(url) => url.clone(),
        other => panic!("the real host was asked for a draft, and answered {other:?}"),
    };
    assert!(
        world
            .host_calls()
            .iter()
            .any(|call| call.contains("pr create") && call.contains("--draft")),
        "the create call asked the host for a draft: {:?}",
        world.host_calls()
    );
    // And nothing of the reason went to the host: the record is the stream.
    assert!(
        !world
            .host_calls()
            .iter()
            .any(|call| call.contains("the dependency is pinned")),
        "the reason is not written to the host: {:?}",
        world.host_calls()
    );
    assert_eq!(world.change_request_body(1), "");

    let lifted = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("the second publication runs");
    assert_eq!(lifted.outcome, PublishOutcome::ChangeOpen(url));
    let ready: Vec<String> = world
        .host_calls()
        .into_iter()
        .filter(|call| call.contains("pr ready"))
        .collect();
    assert_eq!(ready.len(), 1, "the lift asked the host once: {ready:?}");

    // …and again, which asks the host for nothing further because it is no longer
    // holding anything.
    let again = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("the third publication runs");
    assert_eq!(again.outcome, lifted.outcome);
    assert_eq!(
        world
            .host_calls()
            .iter()
            .filter(|call| call.contains("pr ready"))
            .count(),
        1,
        "a second lift asks the real host for nothing"
    );
}

#[test]
fn a_real_host_that_will_not_say_whether_it_drafted_the_change_is_a_refusal() {
    // The other end of the same rule, at the real implementation's boundary: `gh pr
    // view` answering without the field is a host that would not say, and reading
    // that as "not a draft" is what would let a change somebody held back be merged.
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, REVIEWED);
    world.install_fake_host(&origin);
    world.answer_malformed("no-draft-state");
    let session = worked(&world, "feature/unsaid-draft");

    let published = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest {
            policy: None,
            title: None,
            body: None,
            draft: Some(awaiting_a_release()),
            term_scope: Default::default(),
            defer_checks: false,
            adopt: None,
        },
    )
    .expect("the publication runs and reports what stopped it");

    let PublishOutcome::Failed { reason, .. } = &published.outcome else {
        panic!("a host that would not say is not read as having drafted: {published:?}");
    };
    assert!(
        reason.contains("without saying whether it is a draft"),
        "{reason}"
    );
}

#[test]
fn a_host_that_declines_to_lift_the_draft_leaves_the_publication_saying_so() {
    // The lift is the call that turns work nobody may merge into work the host may
    // land, so a host that declines it has lifted nothing — and the publication has
    // to report that rather than go on to ask for a merge. The change stays a draft.
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, OPEN);
    world.install_fake_host(&origin);
    let session = worked(&world, "feature/unliftable");

    let drafted = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest {
            policy: None,
            title: None,
            body: None,
            draft: Some(awaiting_a_release()),
            term_scope: Default::default(),
            defer_checks: false,
            adopt: None,
        },
    )
    .expect("the publication runs");
    assert!(matches!(
        drafted.outcome,
        PublishOutcome::ChangeDraft { .. }
    ));

    world.refuse_to_lift_a_draft();
    let refused = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("the second publication runs and reports what stopped it");

    let PublishOutcome::Failed { reason, .. } = &refused.outcome else {
        panic!("a lift the host declined is not a publication that carried on: {refused:?}");
    };
    assert!(
        reason.contains("declines to make") && reason.contains("ready for review"),
        "the refusal carries what the host said: {reason}"
    );
    assert!(
        world.events_of(&session.token.0, "draft-lifted").is_empty(),
        "nothing may record a lift the host refused"
    );
    assert!(
        world
            .host_calls()
            .iter()
            .all(|call| !call.contains("pr merge")),
        "and nothing asked the host to merge it: {:?}",
        world.host_calls()
    );
}

#[test]
fn a_branch_keyed_verb_lifts_the_draft_the_session_that_cut_the_branch_opened() {
    // The other verb that lands a branch, and the one a fast-adopting operator
    // actually reaches for once the release has arrived: the session is long gone,
    // the branch is on the host as a draft, and `publish-branch` carries no reason —
    // which is exactly what says the reason no longer holds.
    let world = World::new();
    inhabit(&world);
    let (_origin, _identity) = hosted(&world, OPEN);
    let host = MemoryHost::new();
    let providers = || Providers {
        vcs: &Git,
        hosting: &host,
    };
    let session = worked(&world, "feature/branch-lifted");

    let drafted = onevcs::publish(
        &providers(),
        &session.token,
        &PublishRequest {
            policy: None,
            title: None,
            body: None,
            draft: Some(awaiting_a_release()),
            term_scope: Default::default(),
            defer_checks: false,
            adopt: None,
        },
    )
    .expect("the publication runs");
    let PublishOutcome::ChangeDraft(url) = drafted.outcome else {
        panic!("a drafted publication opens a draft: {drafted:?}");
    };
    let opened = host.state().changes[0].clone();

    // The session's run clone is disposable, so the branch is taken back into the
    // publication checkout the way an operator takes it: from the origin it is on.
    let checkout = world.path("hosted");
    world.git(
        &checkout,
        &[
            "fetch",
            "-q",
            "origin",
            "feature/branch-lifted:feature/branch-lifted",
        ],
    );
    onevcs::close_session(&providers(), &session.token).expect("the session closes");

    assert_eq!(
        run(
            &[
                "onevcs",
                "publish-branch",
                "feature/branch-lifted",
                "--repo",
                &checkout.to_string_lossy(),
            ],
            providers(),
        ),
        0,
        "the branch-keyed verb lands the branch"
    );

    assert_eq!(
        host.state().made_ready,
        vec![opened.id.clone()],
        "publishing the branch with no reason lifted the draft"
    );
    assert!(
        !host
            .for_repo("acme-corp/hosted")
            .expect("a host")
            .is_draft(&opened)
            .expect("the host answers"),
        "and the change request is open for review"
    );
    assert_eq!(
        host.state().changes.len(),
        1,
        "it adopted the change the session opened rather than opening a second"
    );
    assert_eq!(host.state().changes[0].url, url);
}

#[test]
fn a_real_host_that_will_not_say_during_a_lift_stops_the_publication() {
    // The other side of the same rule, on the lift rather than on the draft: a host
    // that would not say whether it is holding the change is not read as holding
    // nothing. Reading it that way would carry straight on to the merge, which is the
    // one thing a draft exists to prevent.
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, REVIEWED);
    world.install_fake_host(&origin);
    let session = worked(&world, "feature/unreadable-lift");

    let drafted = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest {
            policy: None,
            title: None,
            body: None,
            draft: Some(awaiting_a_release()),
            term_scope: Default::default(),
            defer_checks: false,
            adopt: None,
        },
    )
    .expect("the publication runs");
    assert!(matches!(
        drafted.outcome,
        PublishOutcome::ChangeDraft { .. }
    ));

    world.answer_malformed("no-draft-state");
    let refused = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("the second publication runs and reports what stopped it");

    let PublishOutcome::Failed { reason, .. } = &refused.outcome else {
        panic!("a host that would not say is not read as holding nothing: {refused:?}");
    };
    assert!(
        reason.contains("without saying whether it is a draft"),
        "{reason}"
    );
    assert!(
        world
            .host_calls()
            .iter()
            .all(|call| !call.contains("pr ready") && !call.contains("pr merge")),
        "nothing lifted or merged it: {:?}",
        world.host_calls()
    );
}

#[test]
fn a_host_written_before_drafts_adopts_its_change_request_and_publishes_unchanged() {
    // The compatibility guarantee the two defaulted methods exist for: a
    // `RemoteHost` written against the earlier surface goes on publishing exactly as
    // it did. It cannot have drafted anything — it was never given the field — so the
    // publication passes the refusal over rather than reporting a seam with no body,
    // and asks it to lift nothing.
    struct Earlier;
    impl RemoteHost for Earlier {
        fn authenticated_user(&self) -> onevcs::Result<String> {
            Ok("tester".to_owned())
        }
        fn open_change(&self, _: onevcs::ChangeSpec) -> onevcs::Result<ChangeRequest> {
            unreachable!("this host already holds the change request")
        }
        fn find_changes(&self, _: &str, base: &str) -> onevcs::Result<Vec<ChangeRequest>> {
            Ok(vec![ChangeRequest {
                id: ChangeId("7".to_owned()),
                url: onevcs::Url::parse("https://github.com/acme-corp/hosted/pull/7")
                    .expect("a URL"),
                head_sha: onevcs::Sha("0f1e2d3".to_owned()),
                base: base.to_owned(),
            }])
        }
        fn change_checks(&self, _: &ChangeRequest) -> onevcs::Result<onevcs::ChangeChecks> {
            // Every change policy watches its checks; this repository requires none,
            // and says so from its whole rollup — a check that ran, marked not
            // required. An *empty* rollup would not say it: this host cannot be asked
            // what it requires either, and a host that has marked nothing required
            // yet has not answered that nothing is.
            Ok(onevcs::ChangeChecks {
                checks: vec![Check {
                    name: "lint".to_owned(),
                    status: "completed".to_owned(),
                    conclusion: Some("success".to_owned()),
                    required: false,
                    head: None,
                    url: None,
                    started_at: None,
                    completed_at: None,
                }],
                sources: [CheckSource::StatusChecks].into_iter().collect(),
            })
        }
        fn check_log(&self, _: &ChangeRequest, _: &Check) -> onevcs::Result<onevcs::ArtifactId> {
            Err(onevcs::Error::NotImplemented {
                operation: "RemoteHost::check_log",
            })
        }
        fn merge(&self, _: &ChangeRequest, _: MergePolicy) -> onevcs::Result<MergeOutcome> {
            unreachable!("change-open asks a host to merge nothing")
        }
    }
    struct Only;
    impl Hosting for Only {
        fn for_repo(&self, _: &str) -> onevcs::Result<Box<dyn RemoteHost>> {
            Ok(Box::new(Earlier))
        }
    }

    let world = World::new();
    inhabit(&world);
    let (_origin, _identity) = hosted(&world, OPEN);
    let session = worked(&world, "feature/earlier-host");

    let published = onevcs::publish(
        &Providers {
            vcs: &Git,
            hosting: &Only,
        },
        &session.token,
        &PublishRequest::default(),
    )
    .expect("the publication runs");

    assert_eq!(
        published.outcome,
        PublishOutcome::ChangeOpen(
            onevcs::Url::parse("https://github.com/acme-corp/hosted/pull/7").expect("a URL")
        ),
        "a host that cannot be asked about drafts publishes as it always did"
    );
    assert!(
        world.events_of(&session.token.0, "draft-lifted").is_empty(),
        "nothing may record a lift a host was never asked to perform"
    );
}

#[test]
fn a_change_request_already_open_for_review_is_not_put_back_into_a_draft() {
    // A draft is a state the host is holding the change in, so asking for one over a
    // change that is *already open* would report the work as held back while the host
    // will merge it on its next green check. The seam names no method for un-reviewing
    // a change — inventing one would be a public item nobody approved — so the request
    // is refused, and it is refused after the state is read off the host rather than
    // assumed from having asked.
    let world = World::new();
    inhabit(&world);
    let (_origin, _identity) = hosted(&world, OPEN);
    let host = MemoryHost::new();
    let providers = || Providers {
        vcs: &Git,
        hosting: &host,
    };
    let session = worked(&world, "feature/already-reviewed");

    let opened = onevcs::publish(&providers(), &session.token, &PublishRequest::default())
        .expect("the publication runs");
    assert!(matches!(opened.outcome, PublishOutcome::ChangeOpen(_)));

    let refused = onevcs::publish(
        &providers(),
        &session.token,
        &PublishRequest {
            policy: None,
            title: None,
            body: None,
            draft: Some(awaiting_a_release()),
            term_scope: Default::default(),
            defer_checks: false,
            adopt: None,
        },
    )
    .expect("the publication runs and reports what stopped it");

    let PublishOutcome::Failed { kind, reason, .. } = &refused.outcome else {
        panic!("an open change request is not drafted: {refused:?}");
    };
    // Refused before anything reached the remote, so it arrives as the refusal it is
    // rather than as a merge path nobody could read — which is what everything past
    // the publishing push is reported as, and which this is not.
    assert_eq!(*kind, FailureKind::Invalid);
    assert_eq!(kind.exit_code(), 2);
    assert!(
        reason.contains("open for review") && reason.contains("github.com/acme-corp/upstream"),
        "the refusal names the state it found and what the draft was waiting for: {reason}"
    );
    assert!(
        !reason.contains("merge path"),
        "the merge path ruled on the push and is not what stopped this: {reason}"
    );
    assert!(
        host.state().drafts.is_empty(),
        "nothing recorded a draft the host is not holding"
    );
    assert!(
        reasons_recorded(&world, &session.token.0).is_empty(),
        "and nothing wrote the reason into the record"
    );
    assert_eq!(
        host.state().changes.len(),
        1,
        "it adopted the change already open rather than opening a second"
    );
}

#[test]
fn a_host_that_takes_the_draft_request_and_opens_an_ordinary_change_is_refused() {
    // The check that cannot move to the boundary, and the reason `hold_as_draft`
    // keeps one at all: this host holds nothing before the push, so nothing can be
    // asked about it — and then it takes `--draft`, opens a change that is open for
    // review, and says so. A publication that trusted its own request would answer
    // `ChangeDraft` for a change the host will merge on its next green check.
    struct Ignores;
    impl RemoteHost for Ignores {
        fn authenticated_user(&self) -> onevcs::Result<String> {
            Ok("tester".to_owned())
        }
        fn open_change(&self, req: onevcs::ChangeSpec) -> onevcs::Result<ChangeRequest> {
            assert!(
                req.draft.is_some(),
                "the publication really did ask this host for a draft"
            );
            Ok(ChangeRequest {
                id: ChangeId("3".to_owned()),
                url: onevcs::Url::parse("https://github.com/acme-corp/hosted/pull/3")
                    .expect("a URL"),
                head_sha: onevcs::Sha("0f1e2d3".to_owned()),
                base: req.base,
            })
        }
        fn find_changes(&self, _: &str, _: &str) -> onevcs::Result<Vec<ChangeRequest>> {
            Ok(Vec::new())
        }
        fn change_checks(&self, _: &ChangeRequest) -> onevcs::Result<onevcs::ChangeChecks> {
            unreachable!("a draft that was refused reaches no checks")
        }
        fn check_log(&self, _: &ChangeRequest, _: &Check) -> onevcs::Result<onevcs::ArtifactId> {
            unreachable!("a draft that was refused reaches no log")
        }
        fn merge(&self, _: &ChangeRequest, _: MergePolicy) -> onevcs::Result<MergeOutcome> {
            unreachable!("nothing may merge a change this publication refused to report")
        }
        fn is_draft(&self, _: &ChangeRequest) -> onevcs::Result<bool> {
            // It opened one, and it is not holding it.
            Ok(false)
        }
    }
    struct Only;
    impl Hosting for Only {
        fn for_repo(&self, _: &str) -> onevcs::Result<Box<dyn RemoteHost>> {
            Ok(Box::new(Ignores))
        }
    }

    let world = World::new();
    inhabit(&world);
    let (_origin, _identity) = hosted(&world, REVIEWED);
    let session = worked(&world, "feature/ignored-draft");

    let published = onevcs::publish(
        &Providers {
            vcs: &Git,
            hosting: &Only,
        },
        &session.token,
        &PublishRequest {
            policy: None,
            title: None,
            body: None,
            draft: Some(awaiting_a_release()),
            term_scope: Default::default(),
            defer_checks: false,
            adopt: None,
        },
    )
    .expect("the publication runs and reports what stopped it");

    let PublishOutcome::Failed { reason, .. } = &published.outcome else {
        panic!("a change the host is not holding is not reported as a draft: {published:?}");
    };
    assert!(
        reason.contains("open for review") && reason.contains("github.com/acme-corp/upstream"),
        "the same refusal the boundary makes, from the one place it is written: {reason}"
    );
    assert!(
        world
            .events_of(&session.token.0, "change-drafted")
            .is_empty(),
        "nothing wrote a reason for a draft nobody is holding"
    );
}

#[test]
fn the_real_host_refuses_an_unusable_reason_before_it_reaches_the_host_at_all() {
    // `ChangeSpec` is public and `RemoteHost` is reachable directly, so a consumer can
    // hand `GitHub` a reason without a publication ever seeing it. The rule is the
    // publication's own, applied at this call for the reason the head and base branch
    // names are: input is refused where it arrives, and a reason that would not render
    // as itself must not become a change request nobody can read the record of.
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, REVIEWED);
    world.install_fake_host(&origin);
    let host = GitHub::new("acme-corp/hosted").expect("a repository named owner/name");

    let refused = host
        .open_change(onevcs::ChangeSpec {
            head: "feature/unusable".to_owned(),
            base: "main".to_owned(),
            title: "feat: the thing".to_owned(),
            body: None,
            draft: Some(awaiting_a_release_with("feature/the-pinned-branch", "")),
            draft_awaiting_checks: false,
        })
        .expect_err("a reason nothing could render is not one to open a draft with");
    assert!(
        refused
            .to_string()
            .contains("the reason the change is not ready"),
        "{refused}"
    );
    assert!(
        world.host_calls().is_empty(),
        "it is refused at the boundary, so the host is never asked: {:?}",
        world.host_calls()
    );
}

#[test]
fn the_landing_read_answers_a_repository_that_releases_nothing_and_the_release_read_cannot() {
    // The landing on its own, and the reason it is a read of its own. `release_status`
    // decides the landing first and *then* selects a release target, so a repository
    // declaring none is refused — and a refusal is undecided, not "not landed". A
    // caller sequencing work behind a landing was left with no answer at all for every
    // repository that publishes nothing, which is most of them.
    let world = World::new();
    inhabit(&world);
    let (_origin, _identity) = hosted(&world, LOCAL);
    // Nothing is written to `$ONEVCS_HOME/releases.yml` and the checkout carries no
    // `release-targets.toml`: this repository releases nothing, and says so by silence.

    let landed = open(&Git, "feature/finished");
    world.commit_file(
        &landed.worktree,
        "done.txt",
        "done\n",
        "feat: the finished work",
    );
    let publication = onevcs::publish(
        &Providers::real(),
        &landed.token,
        &PublishRequest::default(),
    )
    .expect("the publication runs");
    let landing = match publication.outcome {
        PublishOutcome::Merged(sha) => sha,
        other => panic!("a local-direct publication merges: {other:?}"),
    };
    onevcs::close_session(&Providers::real(), &landed.token).expect("the session closes");

    // The release read cannot answer at all: there is no target to select.
    let refused = onevcs::release_status("feature/finished", None)
        .expect_err("a repository declaring no release target has none to be asked about");
    let reason = refused.to_string();
    assert!(
        reason.contains("target"),
        "the refusal is about there being no target: {reason}"
    );

    // The landing read answers it, with the tier that decided it inside the answer.
    match onevcs::landing_status("feature/finished", None).expect("the landing is decided") {
        Landed::Yes { evidence } => assert_eq!(
            evidence.commit(),
            landing.0,
            "the evidence names the commit the work reached the base at"
        ),
        other => panic!("a local-direct landing writes its own trailer onto the base: {other:?}"),
    }

    // …and the other answer, from the same read, for work nobody published.
    let held = open(&Git, "feature/unfinished");
    world.commit_file(
        &held.worktree,
        "held.txt",
        "held\n",
        "feat: the work nobody landed",
    );
    // Read while the worktree is still there: closing one takes it away, and the commit
    // is one of the spellings this read is asked through below.
    let by_commit = world
        .git(&held.worktree, &["rev-parse", "HEAD"])
        .trim()
        .to_owned();
    onevcs::close_session(&Providers::real(), &held.token).expect("the session closes");
    assert_eq!(
        onevcs::landing_status("feature/unfinished", None).expect("the landing is decided"),
        Landed::No,
        "nothing records that it reached the base, and the base does not carry what it changed"
    );

    // Three of the four spellings `release_status` takes, on the read beside it: the
    // same answer whichever names the work. The fourth is a change request's URL, which
    // a local-direct publication never opens — the journey below opens one and asks
    // this read through it.
    for spelling in [
        held.token.0.as_str(),
        "feature/unfinished",
        by_commit.as_str(),
    ] {
        assert_eq!(
            onevcs::landing_status(spelling, None).expect("the landing is decided"),
            Landed::No,
            "{spelling} names the same work, so it gets the same answer"
        );
    }

    // The repository, named. It narrows the question rather than widening it, so a
    // reference belonging to another identity is refused instead of being answered
    // under the name of the one asked about.
    assert_eq!(
        onevcs::landing_status("feature/unfinished", Some("hosted"))
            .expect("the landing is decided"),
        Landed::No,
        "naming the repository the work is in answers exactly as naming none does"
    );
    let other = world.bare_origin("other");
    let checkout = world.clone_of(&other, "other");
    assert_eq!(
        run(
            &[
                "onevcs",
                "register",
                &checkout.to_string_lossy(),
                "--origin",
                "https://github.com/acme-corp/other.git",
            ],
            Providers::real(),
        ),
        0,
        "a second repository registers"
    );
    // Each spelling, because each resolves differently and a narrowing that only held
    // for one of them would answer another repository's work under the name of the one
    // asked about: a branch and a commit are *searched* for within the identity, and a
    // session token names its own repository outright.
    for spelling in [
        "feature/unfinished",
        held.token.0.as_str(),
        by_commit.as_str(),
    ] {
        let refused = onevcs::landing_status(spelling, Some("other"))
            .expect_err("work in another repository is refused rather than answered");
        let reason = refused.to_string();
        assert!(
            reason.contains(spelling) && reason.contains("other"),
            "the refusal names the work and the repository it was asked about: {reason}"
        );
    }
    let unregistered = onevcs::landing_status("feature/unfinished", Some("nobody/registered-this"))
        .expect_err("a repository this host does not know is refused rather than ignored");
    assert!(
        unregistered.to_string().contains("registered"),
        "the refusal says the repository is not one: {unregistered}"
    );
}

#[test]
fn the_landing_read_answers_a_change_requests_url_the_way_it_answers_the_branch() {
    // The fourth spelling, and the one that resolves through nothing but the event
    // stream: nothing on a branch carries the host's name for the change, so a URL is
    // answerable only for a change request `onevcs` itself opened. A caller holding a
    // `Publication` has exactly that URL and nothing else, which is why the read takes
    // one at all.
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, REVIEWED);
    world.install_fake_host(&origin);
    let session = open(&Git, "feature/reviewed");
    world.commit_file(
        &session.worktree,
        "reviewed.txt",
        "one\n",
        "feat: the work under review",
    );
    let published = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("the publication runs");
    let PublishOutcome::ChangeReviewDraft(url) = &published.outcome else {
        panic!("change-open must open a change request, not {published:?}");
    };
    onevcs::close_session(&Providers::real(), &session.token).expect("the session closes");

    // Open rather than merged, so the change request exists and its work has not
    // reached the base: the answer is the one the branch's own name gets.
    assert_eq!(
        onevcs::landing_status(url.as_str(), None).expect("the landing is decided"),
        onevcs::landing_status("feature/reviewed", None).expect("the landing is decided"),
        "a change request's URL and the branch it carries name one piece of work"
    );
    assert_eq!(
        onevcs::landing_status(url.as_str(), None).expect("the landing is decided"),
        Landed::No,
        "the change request is open, so nothing has reached the base yet"
    );
    // …and the repository narrows it, exactly as it narrows every other spelling.
    assert_eq!(
        onevcs::landing_status(url.as_str(), Some("hosted")).expect("the landing is decided"),
        Landed::No
    );

    let second = world.clone_of(&world.bare_origin("second"), "second");
    assert_eq!(
        run(
            &[
                "onevcs",
                "register",
                &second.to_string_lossy(),
                "--origin",
                "https://github.com/acme-corp/second.git",
            ],
            Providers::real(),
        ),
        0,
        "a second repository registers"
    );
    let refused = onevcs::landing_status(url.as_str(), Some("second"))
        .expect_err("a change request in another repository is refused rather than answered");
    let reason = refused.to_string();
    assert!(
        reason.contains(url.as_str()) && reason.contains("second"),
        "the refusal names the change request and the repository it was asked about: {reason}"
    );

    // The other half of the URL spelling, and the one a repository has to *narrow*
    // rather than merely check: a change request a branch-keyed verb opened leaves a
    // stream with no identity on it, so the URL is resolved by searching the
    // identities whose checkouts hold the branch. Searching all of them under an
    // explicit repository would refuse a name two of them hold as ambiguous, for an
    // ambiguity the caller has already answered.
    let keyed = open(&Git, "feature/branch-keyed");
    world.commit_file(
        &keyed.worktree,
        "keyed.txt",
        "one\n",
        "feat: the work a branch-keyed verb publishes",
    );
    onevcs::close_session(&Providers::real(), &keyed.token).expect("the session closes");
    assert_eq!(
        run(
            &[
                "onevcs",
                "publish-branch",
                "feature/branch-keyed",
                "--repo",
                &world.path("hosted").to_string_lossy(),
            ],
            Providers::real(),
        ),
        0,
        "the branch-keyed verb opens a change request for it"
    );
    // Published now, so only the report of every branch still lists it.
    let rows = Git.preserved(Scope::All).expect("the preserved branches");
    let opened = rows
        .iter()
        .find(|row| row.branch.branch == "feature/branch-keyed")
        .unwrap_or_else(|| panic!("the branch is still preserved: {rows:#?}"))
        .branch
        .change_url
        .clone()
        .expect("the branch-keyed publication opened a change request");
    assert_eq!(
        onevcs::landing_status(opened.as_str(), Some("hosted")).expect("the landing is decided"),
        Landed::No,
        "a stream with no identity on it is narrowed by the search, not after it"
    );
    let refused = onevcs::landing_status(opened.as_str(), Some("second"))
        .expect_err("a repository that holds no such branch answers about no work");
    assert!(
        refused.to_string().contains("second"),
        "the refusal names the repository it was asked about: {refused}"
    );

    // …and once nothing on this host holds that branch any more — the run clone it was
    // written in reclaimed by a sweep, the checkout it was published from pruned after
    // the merge — the URL still resolves to a branch and the search comes back empty.
    // Asking without naming a repository is the case that used to be reported as an
    // ambiguity over nought candidates, which told a reader neither what was wrong nor
    // what to do next.
    let run_root = keyed
        .worktree
        .parent()
        .expect("a session worktree sits inside its run root")
        .to_path_buf();
    std::fs::remove_dir_all(&run_root).expect("the workspace holding the branch is reclaimed");
    world.git(
        &world.path("hosted"),
        &["branch", "-D", "feature/branch-keyed"],
    );
    let gone = onevcs::landing_status(opened.as_str(), None)
        .expect_err("a branch no checkout holds answers about no work");
    let reason = gone.to_string();
    assert!(
        reason.contains("feature/branch-keyed") && reason.contains("no checkout or run clone"),
        "the refusal names the branch and says nothing on this host holds it: {reason}"
    );
    assert!(
        reason.contains("onevcs recoverable"),
        "the refusal says where the preserved branches are listed: {reason}"
    );

    // A URL no change request `onevcs` opened here answers to is refused rather than
    // resolved: nothing on this host records which branch it carries.
    let unknown = onevcs::landing_status("https://github.com/acme-corp/hosted/pull/4242", None)
        .expect_err("a change request nobody opened through onevcs names no work here");
    assert!(
        unknown.to_string().contains("4242"),
        "the refusal names the change request it was asked about: {unknown}"
    );
}

/// A `change-opened` line a stream carries, written by hand so a change request can be
/// recorded here without a host having opened one.
///
/// It is the only way to reach two of the refusals below: a URL whose branch nothing
/// holds, and a record naming no branch at all. Both are states a stream written by an
/// older build — or by a run whose clone has since gone — really leaves behind.
fn record_change_opened(world: &World, token: &str, url: &str, branch: Option<&str>) {
    let streams = world.home().join("streams");
    std::fs::create_dir_all(&streams).expect("a streams directory");
    let mut payload = serde_json::Map::new();
    payload.insert("url".to_owned(), serde_json::json!(url));
    if let Some(branch) = branch {
        payload.insert("branch".to_owned(), serde_json::json!(branch));
    }
    std::fs::write(
        streams.join(format!("{token}.ndjson")),
        format!(
            "{}\n",
            serde_json::json!({
                "v": 1,
                "ts": "2026-01-01T00:00:00.000Z",
                "stream": token,
                "seq": 1,
                "source": "vcs",
                "kind": "change-opened",
                "labels": {},
                "payload": serde_json::Value::Object(payload),
                "artifacts": [],
            })
        ),
    )
    .expect("a hand-written change-opened line");
}

#[test]
fn a_reference_naming_no_work_here_is_its_own_kind_and_a_record_that_will_not_read_is_not() {
    // A consumer that falls back from one spelling of a reference to another has to
    // fire on exactly "this host cannot resolve that" and never on an I/O failure or a
    // host that refused — onepipeline's release asker, falling back from a squash
    // commit to the change request it settled
    // (https://github.com/nickderobertis/onepipeline/issues/420). Matching the
    // refusal's prose is what there was, and it breaks the day the wording changes. So
    // the four refusals that mean it answer `Error::UnresolvableReference`, and the two
    // that mean "this host holds a record it cannot read" deliberately do not.
    let world = World::new();
    inhabit(&world);
    let (_origin, _identity) = hosted(&world, LOCAL);
    std::fs::write(world.path("answers"), "1.0.0\n").expect("what the probe answers");
    std::fs::write(
        world.home().join("releases.yml"),
        [
            "version: 1",
            "default:",
            "  adoption: fast",
            "repositories:",
            "  - match: {host: github.com, owner: acme-corp, name: hosted}",
            "    adoption: published",
            "    default_target: crate",
            "    targets:",
            "      - name: crate",
            "        style: automated",
            "        probe:",
            r#"          shell: 'cat "$HOME/answers"'"#,
            "          timeout_seconds: 20",
            "",
        ]
        .join("\n"),
    )
    .expect("a release-targets file");

    // Work this read really answers for, so every refusal below is about the reference
    // it was asked and not about a repository with nothing to release.
    let session = open(&Git, "feature/released-work");
    world.commit_file(&session.worktree, "thing.txt", "work\n", "feat: work");
    let publication = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("the publication runs");
    assert!(
        matches!(publication.outcome, PublishOutcome::Merged(_)),
        "a local-direct publication merges: {:?}",
        publication.outcome
    );
    onevcs::close_session(&Providers::real(), &session.token).expect("the session closes");
    assert!(
        onevcs::release_status("feature/released-work", None).is_ok(),
        "the release read answers for work it can resolve, so the refusals below are the \
         reference's own"
    );

    // The spelling the consumer asks about first: a commit no branch of any registered
    // identity carries.
    let unknown_commit = "0123456789abcdef0123456789abcdef01234567";
    match onevcs::release_status(unknown_commit, None) {
        Err(onevcs::Error::UnresolvableReference { reference, reason }) => {
            assert_eq!(
                reference, unknown_commit,
                "the kind carries what could not be resolved, so a router need not parse the \
                 reason"
            );
            assert!(
                reason.contains("names no work this host knows")
                    && reason.contains("onevcs recoverable"),
                "the reason an operator reads is the one they read before: {reason}"
            );
        }
        other => panic!("a commit nothing here carries is an unresolvable reference: {other:?}"),
    }

    // …and the one it falls back to: a change request no `onevcs` on this host opened.
    let unknown_url = "https://github.com/acme-corp/hosted/pull/4242";
    match onevcs::release_status(unknown_url, None) {
        Err(onevcs::Error::UnresolvableReference { reference, reason }) => {
            assert_eq!(reference, unknown_url);
            assert!(
                reason.contains("was opened through `onevcs` on this host"),
                "{reason}"
            );
        }
        other => panic!("a change request nobody opened here is unresolvable: {other:?}"),
    }

    // The third spelling of the same thing: this host recorded the change request, and
    // the branch it named is held by no checkout or run clone.
    let vanished = "https://github.com/acme-corp/hosted/pull/7";
    record_change_opened(
        &world,
        "s-vanished",
        vanished,
        Some("feature/nothing-holds-this"),
    );
    match onevcs::release_status(vanished, None) {
        Err(onevcs::Error::UnresolvableReference { reference, reason }) => {
            assert_eq!(reference, vanished);
            assert!(
                reason.contains("which no checkout or run clone of any registered identity holds"),
                "{reason}"
            );
        }
        other => panic!("a recorded change request nothing holds is unresolvable: {other:?}"),
    }

    // The line this variant is drawn along, and the reason it is drawn there: a stream
    // this host *holds* and cannot read is a malformed record rather than a reference
    // nobody knows, and a consumer that retried one as the other would route on a
    // misclassification. Both keep the kind they had.
    for (token, url, branch, said) in [
        (
            "s-nameless",
            "https://github.com/acme-corp/hosted/pull/8",
            None,
            "names no branch",
        ),
        (
            "s-unnameable",
            "https://github.com/acme-corp/hosted/pull/9",
            Some("not a branch..name"),
            "is a name git would not accept",
        ),
    ] {
        record_change_opened(&world, token, url, branch);
        match onevcs::release_status(url, None) {
            Err(onevcs::Error::Invalid { reason }) => assert!(reason.contains(said), "{reason}"),
            other => panic!(
                "a record this host cannot read is not an unresolvable reference, so \
                             it keeps `Invalid`: {other:?}"
            ),
        }
    }

    // The narrowed spelling of the first refusal, which only a read taking a repository
    // reaches: same kind, and a reason naming the repository it was narrowed to.
    match onevcs::landing_status(unknown_commit, Some("hosted")) {
        Err(onevcs::Error::UnresolvableReference { reference, reason }) => {
            assert_eq!(reference, unknown_commit);
            assert!(
                reason.contains("names no work this host knows in repository"),
                "{reason}"
            );
        }
        other => panic!(
            "naming the repository narrows the question, it does not change the kind: \
                         {other:?}"
        ),
    }

    // And the nearest refusal that must *not* become this kind: a reference that
    // resolves, to work in another repository than the one asked about. It named work
    // this host knows, so a consumer holding on it would hold for ever. The session
    // token is the spelling that reaches it — a branch name is *searched for* within
    // the named repository, and not finding it there is the first refusal above.
    let other_origin = world.bare_origin("other");
    let other_checkout = world.clone_of(&other_origin, "other");
    assert_eq!(
        run(
            &[
                "onevcs",
                "register",
                &other_checkout.to_string_lossy(),
                "--origin",
                "https://github.com/acme-corp/other.git",
            ],
            Providers::real(),
        ),
        0,
        "a second repository registers"
    );
    match onevcs::landing_status(&session.token.0, Some("other")) {
        Err(onevcs::Error::Invalid { reason }) => assert!(
            reason.contains("names work in repository")
                && reason.contains("github.com/acme-corp/hosted"),
            "the refusal names both identities: {reason}"
        ),
        other => panic!("work in another repository is not an unresolvable reference: {other:?}"),
    }
}

/// The reason a session holds its own change request as a draft with: the work is
/// still being made.
fn held_by_the_session() -> DraftReason {
    DraftReason::Held {
        because: "the session is gathering evidence for the description".to_owned(),
    }
}

/// Both kinds of draft, each named the way a journey names the branch it drafts, so a
/// refusal both must meet is proved for both under one assertion.
fn every_kind_of_draft() -> [(&'static str, DraftReason); 2] {
    [
        ("awaiting-release", awaiting_a_release()),
        ("held", held_by_the_session()),
    ]
}

/// What a refusal has to name for a draft of this kind: the release the
/// release-awaiting kind waits for, and the session's own sentence for the held one.
fn names_the_reason(refusal: &str, reason: &DraftReason) -> bool {
    match reason {
        DraftReason::AwaitingRelease { awaiting, .. } => refusal.contains(awaiting.as_str()),
        DraftReason::Held { because } => {
            refusal.contains("held by the session") && refusal.contains(because.as_str())
        }
    }
}

#[test]
fn a_session_holds_its_own_draft_republishes_it_and_lifts_it_by_landing() {
    // The worker's own draft: opened so the session can keep working against a change
    // request that exists — a demonstration change branched off it, a CI run against
    // it — and lifted by the same session's later publication carrying no reason.
    // Real git against a real bare origin, and a supplied host that records what the
    // create call was given.
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, OPEN);
    let host = MemoryHost::new();
    let providers = Providers {
        vcs: &Git,
        hosting: &host,
    };
    let session = worked(&world, "feature/held");
    let base = origin_tip(&world, &origin, "main");
    let reason = held_by_the_session();
    let DraftReason::Held { because } = &reason else {
        panic!("the session's own reason is the held kind");
    };

    let drafted = onevcs::publish(
        &providers,
        &session.token,
        &PublishRequest {
            policy: None,
            title: None,
            body: Some(DRAFTED.to_owned()),
            draft: Some(reason.clone()),
            term_scope: Default::default(),
            defer_checks: false,
            adopt: None,
        },
    )
    .expect("the publication runs");
    let PublishOutcome::ChangeDraft(url) = drafted.outcome.clone() else {
        panic!("a held draft is a draft: {drafted:?}");
    };

    // On the host, as a draft, with the body the caller drafted and nothing of the
    // reason in it.
    let opened = host.state().changes[0].clone();
    assert_eq!(opened.url, url);
    assert_eq!(host.state().drafts.get(&opened.id), Some(&reason));
    assert_eq!(
        host.state().bodies.get(&opened.id).map(String::as_str),
        Some(DRAFTED)
    );
    assert!(!host.state().bodies[&opened.id].contains(because.as_str()));
    // …and on the record, as the held kind, with the one line a person reads.
    let recorded = world.events_of(&session.token.0, "change-drafted");
    assert_eq!(recorded.len(), 1, "{recorded:?}");
    assert_eq!(recorded[0]["payload"]["kind"], "held");
    assert_eq!(recorded[0]["payload"]["because"], *because);
    assert_eq!(recorded[0]["payload"]["url"], url.to_string());
    assert_eq!(recorded[0]["payload"]["id"], opened.id.0);
    assert_eq!(recorded[0]["payload"]["base"], "main");
    assert_eq!(recorded[0]["phase"], "review");
    for absent in ["awaiting", "target", "reference"] {
        assert!(
            recorded[0]["payload"].get(absent).is_none(),
            "a held draft carries no release field: {absent}"
        );
    }
    // The session is still being worked in, so its record stays open — which is
    // what keeps its run root from being reaped under the worker.
    assert_eq!(
        onevcs::session(&providers, &session.token)
            .expect("the record reads")
            .lifecycle,
        onevcs::Lifecycle::Open,
        "a held draft leaves the session open"
    );
    assert!(host.state().merges.is_empty());
    assert_eq!(origin_tip(&world, &origin, "main"), base);

    // More work, and a second held publication: the branch is pushed, the change
    // request adopted rather than reopened, and the draft recorded again.
    world.commit_file(
        &session.worktree,
        "two.txt",
        "two\n",
        "feat: more of the work on feature/held",
    );
    let again = onevcs::publish(
        &providers,
        &session.token,
        &PublishRequest {
            policy: None,
            title: None,
            body: None,
            draft: Some(reason.clone()),
            term_scope: Default::default(),
            defer_checks: false,
            adopt: None,
        },
    )
    .expect("the second publication runs");
    assert_eq!(again.outcome, PublishOutcome::ChangeDraft(url.clone()));
    assert_eq!(host.state().changes.len(), 1, "no second change request");
    assert_eq!(
        world.events_of(&session.token.0, "change-drafted").len(),
        2,
        "the draft is recorded again"
    );
    assert!(host.state().made_ready.is_empty(), "nothing lifted it");
    assert_eq!(
        onevcs::session(&providers, &session.token)
            .expect("the record reads")
            .lifecycle,
        onevcs::Lifecycle::Open
    );
    let pushed = world.git(
        &origin,
        &["log", "-1", "--format=%s", "refs/heads/feature/held"],
    );
    assert_eq!(pushed.trim(), "feat: more of the work on feature/held");

    // The closeout: a publication carrying no reason lifts the draft and lands under
    // the policy, and the session closes with it as every landing publication does.
    let lifted = onevcs::publish(&providers, &session.token, &PublishRequest::default())
        .expect("the third publication runs");
    assert_eq!(lifted.outcome, PublishOutcome::ChangeOpen(url.clone()));
    assert_eq!(host.state().made_ready, vec![opened.id.clone()]);
    let events = world.events_of(&session.token.0, "draft-lifted");
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["payload"]["url"], url.to_string());
    assert_eq!(
        onevcs::session(&providers, &session.token)
            .expect("the record reads")
            .lifecycle,
        onevcs::Lifecycle::Closed,
        "a landing publication closes the session as it always did"
    );
}

#[test]
fn a_draft_of_either_kind_is_refused_under_local_direct_before_anything_is_pushed() {
    // The policy that cannot express a draft at all, refused by name for both kinds:
    // it squashes the branch onto its base and opens no change request, so there is
    // nothing to draft under it.
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, LOCAL);
    let host = MemoryHost::new();
    let base = origin_tip(&world, &origin, "main");

    for (kind, reason) in every_kind_of_draft() {
        let session = worked(&world, &format!("feature/undraftable-{kind}"));
        let published = onevcs::publish(
            &Providers {
                vcs: &Git,
                hosting: &host,
            },
            &session.token,
            &PublishRequest {
                policy: None,
                title: None,
                body: None,
                draft: Some(reason.clone()),
                term_scope: Default::default(),
                defer_checks: false,
                adopt: None,
            },
        )
        .expect("the publication runs and reports what stopped it");
        let PublishOutcome::Failed {
            kind: failure,
            reason: refusal,
            ..
        } = &published.outcome
        else {
            panic!("local-direct cannot draft a {kind} draft: {published:?}");
        };
        assert_eq!(*failure, FailureKind::Invalid);
        assert!(
            refusal.contains("local-direct") && names_the_reason(refusal, &reason),
            "the refusal names the policy and the {kind} reason: {refusal}"
        );
        assert_eq!(
            origin_tip(&world, &origin, "main"),
            base,
            "nothing was pushed and nothing landed for the {kind} draft"
        );
    }
    assert!(host.state().changes.is_empty());
}

#[test]
fn a_draft_of_either_kind_is_refused_over_a_change_request_already_open_for_review() {
    // The other refusal both kinds meet: a change the host holds open for review can
    // land, so reporting it as a draft would say the work is held back when nothing
    // is holding it. Refused before anything reaches the remote, and spelled per kind.
    let world = World::new();
    inhabit(&world);
    let (_origin, _identity) = hosted(&world, OPEN);
    let host = MemoryHost::new();
    let providers = || Providers {
        vcs: &Git,
        hosting: &host,
    };

    for (kind, reason) in every_kind_of_draft() {
        let session = worked(&world, &format!("feature/reviewed-{kind}"));
        let opened = onevcs::publish(&providers(), &session.token, &PublishRequest::default())
            .expect("the publication runs");
        assert!(matches!(opened.outcome, PublishOutcome::ChangeOpen(_)));
        let before = host.state().changes.len();

        let refused = onevcs::publish(
            &providers(),
            &session.token,
            &PublishRequest {
                policy: None,
                title: None,
                body: None,
                draft: Some(reason.clone()),
                term_scope: Default::default(),
                defer_checks: false,
                adopt: None,
            },
        )
        .expect("the publication runs and reports what stopped it");
        let PublishOutcome::Failed {
            kind: failure,
            reason: refusal,
            ..
        } = &refused.outcome
        else {
            panic!("an open change request is not put back into a {kind} draft: {refused:?}");
        };
        assert_eq!(*failure, FailureKind::Invalid);
        assert!(
            refusal.contains("open for review") && names_the_reason(refusal, &reason),
            "the refusal names the state it found and the {kind} reason: {refusal}"
        );
        assert_eq!(
            host.state().changes.len(),
            before,
            "no second change request"
        );
        assert!(host.state().drafts.is_empty(), "nothing recorded a draft");
        assert!(
            reasons_recorded(&world, &session.token.0).is_empty(),
            "nothing wrote a {kind} reason into the record"
        );
    }
}

/// The description a closeout writes once the evidence is in.
const DESCRIBED: &str = "## What\n\nThe work, with the CI run that proves it.\n\n## Why\n\n\
                         Because the reviewer reads this and nothing else.\n";

#[test]
fn a_session_reads_describes_and_readies_its_own_change_request() {
    // The three thin calls over the host, driven the way a closeout drives them:
    // read what the change request says, replace its description, and lift the
    // draft — each addressed at the session's own change request, so nothing here
    // names a URL. Real git for the session, a supplied host for the change request.
    let world = World::new();
    inhabit(&world);
    let (_origin, _identity) = hosted(&world, REVIEWED);
    let host = MemoryHost::new();
    let providers = Providers {
        vcs: &Git,
        hosting: &host,
    };
    let session = worked(&world, "feature/described");

    // Before anything is published there is no change request, and the read says
    // so rather than inventing one; the two writes refuse, naming what opens one.
    assert_eq!(
        onevcs::session_change(&providers, &session.token).expect("the read runs"),
        None
    );
    let description = onevcs::ChangeDescription {
        title: None,
        body: DESCRIBED.to_owned(),
        term_scope: Default::default(),
    };
    for refused in [
        onevcs::describe_change(&providers, &session.token, &description)
            .expect_err("nothing to describe")
            .to_string(),
        onevcs::ready_change(&providers, &session.token)
            .expect_err("nothing to ready")
            .to_string(),
    ] {
        assert!(
            refused.contains("no open change request")
                && refused.contains(&format!("onevcs publish {} --draft", session.token.0)),
            "the refusal names the publication that opens one: {refused}"
        );
    }
    assert!(
        host.state().changes.is_empty(),
        "nothing opened one on the way"
    );
    assert!(world
        .events_of(&session.token.0, "change-described")
        .is_empty());

    let drafted = onevcs::publish(
        &providers,
        &session.token,
        &PublishRequest {
            policy: None,
            title: Some(
                onevcs::Subject::try_from("feat: the described work".to_owned())
                    .expect("a subject"),
            ),
            body: None,
            draft: Some(held_by_the_session()),
            term_scope: Default::default(),
            defer_checks: false,
            adopt: None,
        },
    )
    .expect("the publication runs");
    let PublishOutcome::ChangeDraft(url) = drafted.outcome.clone() else {
        panic!("a held draft: {drafted:?}");
    };
    let opened = host.state().changes[0].clone();

    // The read answers everything a closeout needs: where, which, into what, held
    // as a draft, and the description as the host holds it — no body, because none
    // was given.
    let shown = onevcs::session_change(&providers, &session.token)
        .expect("the read runs")
        .expect("the session has a change request now");
    assert_eq!(
        shown,
        onevcs::SessionChange {
            url: url.clone(),
            id: opened.id.clone(),
            base: "main".to_owned(),
            draft: true,
            title: "feat: the described work".to_owned(),
            body: String::new(),
        }
    );

    // The description replaces the body, verbatim, and the read after the write
    // reports what the host now holds.
    let described = onevcs::describe_change(&providers, &session.token, &description)
        .expect("the description is written");
    assert_eq!(described.body, DESCRIBED);
    assert_eq!(
        described.title, "feat: the described work",
        "the title was left"
    );
    assert!(described.draft, "describing a draft does not lift it");
    assert_eq!(
        host.state().bodies.get(&opened.id).map(String::as_str),
        Some(DESCRIBED),
        "the host was handed exactly the caller's bytes"
    );
    assert_eq!(host.state().described.len(), 1);
    assert_eq!(host.state().described[0].title, None);
    // …and the record names the body as an artifact `onevcs artifact cat` reads
    // back byte for byte, with no title because none replaced it.
    let events = world.events_of(&session.token.0, "change-described");
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["phase"], "review");
    assert_eq!(events[0]["payload"]["url"], url.to_string());
    assert_eq!(events[0]["payload"]["id"], opened.id.0);
    assert_eq!(events[0]["payload"]["base"], "main");
    assert!(events[0]["payload"].get("title").is_none());
    let artifact = events[0]["payload"]["artifact"]
        .as_str()
        .expect("the body's artifact id")
        .to_owned();
    assert_eq!(events[0]["artifacts"][0]["id"], artifact);
    assert_eq!(events[0]["artifacts"][0]["kind"], "body");
    world
        .onevcs()
        .args(["artifact", "cat", &artifact])
        .assert()
        .success()
        .stdout(DESCRIBED);

    // A second description with a title replaces both, and the record says the
    // title moved.
    let retitled = onevcs::describe_change(
        &providers,
        &session.token,
        &onevcs::ChangeDescription {
            title: Some(
                onevcs::Subject::try_from("feat: the described work, finished".to_owned())
                    .expect("a subject"),
            ),
            body: "## What\n\nFinished.\n".to_owned(),
            term_scope: Default::default(),
        },
    )
    .expect("the second description is written");
    assert_eq!(retitled.title, "feat: the described work, finished");
    assert_eq!(retitled.body, "## What\n\nFinished.\n");
    assert_eq!(
        host.state().titles.get(&opened.id).map(String::as_str),
        Some("feat: the described work, finished")
    );
    let events = world.events_of(&session.token.0, "change-described");
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(
        events[1]["payload"]["title"],
        "feat: the described work, finished"
    );

    // Readying lifts the draft, records the lift, and reports the change as it
    // stands; readying again asks the host for nothing and records nothing more.
    let ready = onevcs::ready_change(&providers, &session.token).expect("the lift runs");
    assert!(!ready.draft, "the change is open for review now");
    assert_eq!(ready.body, "## What\n\nFinished.\n");
    assert_eq!(host.state().made_ready, vec![opened.id.clone()]);
    let lifted = world.events_of(&session.token.0, "draft-lifted");
    assert_eq!(lifted.len(), 1, "{lifted:?}");
    assert_eq!(lifted[0]["payload"]["url"], url.to_string());
    assert_eq!(lifted[0]["phase"], "review");
    let again = onevcs::ready_change(&providers, &session.token).expect("a no-op lift runs");
    assert_eq!(
        again, ready,
        "a change that is not a draft is reported as it stands"
    );
    assert_eq!(
        host.state().made_ready,
        vec![opened.id.clone()],
        "no second lift"
    );
    assert_eq!(world.events_of(&session.token.0, "draft-lifted").len(), 1);
    // The session is still open: a lift lands nothing and closes nothing.
    assert_eq!(
        onevcs::session(&providers, &session.token)
            .expect("the record reads")
            .lifecycle,
        onevcs::Lifecycle::Open
    );
    assert!(host.state().merges.is_empty());
}

#[test]
fn a_described_title_is_held_to_the_repositorys_own_commit_msg_hook() {
    // The title a description replaces is the squash subject a change-auto merge
    // lands under, and no local hook ever sees it otherwise — so it is put to the
    // repository's own commit-msg hook exactly as a publication's subject is, and a
    // title the hook turns down never reaches the host.
    let world = World::new();
    inhabit(&world);
    let (_origin, _identity) = hosted(&world, REVIEWED);
    // Stated on the checkout before the session is cut from it, which is how a
    // session's clone comes to carry the repository's policy.
    world.install_commit_msg(
        &world.path("hosted"),
        "case \"$(head -n1 \"$1\")\" in feat:*|fix:*) exit 0 ;; *) echo \"only feat and fix release here\" >&2; exit 3 ;; esac",
    );
    let host = MemoryHost::new();
    let providers = Providers {
        vcs: &Git,
        hosting: &host,
    };
    let session = worked(&world, "feature/titled");
    let drafted = onevcs::publish(
        &providers,
        &session.token,
        &PublishRequest {
            policy: None,
            title: None,
            body: None,
            draft: Some(held_by_the_session()),
            term_scope: Default::default(),
            defer_checks: false,
            adopt: None,
        },
    )
    .expect("the publication runs");
    assert!(matches!(drafted.outcome, PublishOutcome::ChangeDraft(_)));
    let opened = host.state().changes[0].clone();

    let refused = onevcs::describe_change(
        &providers,
        &session.token,
        &onevcs::ChangeDescription {
            title: Some(
                onevcs::Subject::try_from("docs: the described work".to_owned())
                    .expect("a subject"),
            ),
            body: DESCRIBED.to_owned(),
            term_scope: Default::default(),
        },
    )
    .expect_err("the hook turns the subject down");
    assert!(
        matches!(refused, onevcs::Error::GateFailed { .. }),
        "a rejection is the repository's own verdict: {refused:?}"
    );
    let reason = refused.to_string();
    assert!(
        reason.contains("commit-msg hook")
            && reason.contains("docs: the described work")
            && reason.contains("only feat and fix release here"),
        "the refusal names the hook, the title, and what the hook said: {reason}"
    );
    assert!(
        host.state().described.is_empty() && !host.state().bodies.contains_key(&opened.id),
        "nothing reached the host"
    );
    assert!(
        world
            .events_of(&session.token.0, "change-described")
            .is_empty(),
        "and nothing was recorded"
    );

    // A title the hook accepts is written, and a description with no title asks the
    // hook nothing — there is no subject to judge.
    let accepted = onevcs::describe_change(
        &providers,
        &session.token,
        &onevcs::ChangeDescription {
            title: Some(
                onevcs::Subject::try_from("feat: the described work".to_owned())
                    .expect("a subject"),
            ),
            body: DESCRIBED.to_owned(),
            term_scope: Default::default(),
        },
    )
    .expect("the hook accepts a releasing subject");
    assert_eq!(accepted.title, "feat: the described work");
    assert_eq!(host.state().described.len(), 1);
}

#[test]
fn a_consumer_drives_a_whole_closeout_against_the_providers() {
    // The consumer's closeout, on the providers alone: show → describe → publish
    // without a reason, with no git and no host. What it proves is that the three
    // calls and the publication are one path whichever implementations are behind
    // them — the change request the provided host opened is the one the description
    // reaches and the one the reasonless publication lifts and lands.
    let world = World::new();
    inhabit(&world);
    let (_origin, identity) = hosted(&world, REVIEWED);
    // No approval required, so the reasonless publication lifts the draft once its
    // checks are green rather than keeping it for review.
    let vcs = MemoryVcs::seeded(VcsState {
        identities: vec![identity.clone()],
        approvals: Some(Approvals::None),
        ..VcsState::default()
    });
    let host = MemoryHost::new();
    let providers = Providers {
        vcs: &vcs,
        hosting: &host,
    };
    let session = open(&vcs, "feature/closeout");

    assert_eq!(
        onevcs::session_change(&providers, &session.token).expect("the read runs"),
        None,
        "a session that has not published has no change request"
    );
    let drafted = onevcs::publish(
        &providers,
        &session.token,
        &PublishRequest {
            policy: None,
            title: None,
            body: None,
            draft: Some(held_by_the_session()),
            term_scope: Default::default(),
            defer_checks: false,
            adopt: None,
        },
    )
    .expect("the publication runs");
    let PublishOutcome::ChangeDraft(url) = drafted.outcome.clone() else {
        panic!("a held draft: {drafted:?}");
    };
    let recorded = world.events_of(&session.token.0, "change-drafted");
    assert_eq!(recorded.len(), 1, "{recorded:?}");
    assert_eq!(recorded[0]["payload"]["kind"], "held");
    assert!(
        !vcs.state().closed_sessions.contains(&session.token),
        "a held draft leaves the provided session open too"
    );

    let shown = onevcs::session_change(&providers, &session.token)
        .expect("the read runs")
        .expect("the session has a change request");
    assert_eq!(shown.url, url);
    assert!(shown.draft);
    assert_eq!(shown.body, "");

    // The title goes through the same check a publication's does, and the provided
    // repository side has no hook to ask — so it is asked nothing, exactly as it
    // publishes a requested title.
    let described = onevcs::describe_change(
        &providers,
        &session.token,
        &onevcs::ChangeDescription {
            title: Some(
                onevcs::Subject::try_from("feat: the closeout".to_owned()).expect("a subject"),
            ),
            body: DESCRIBED.to_owned(),
            term_scope: Default::default(),
        },
    )
    .expect("the description is written");
    assert_eq!(described.title, "feat: the closeout");
    assert_eq!(described.body, DESCRIBED);
    assert_eq!(host.state().described.len(), 1);
    assert_eq!(
        host.state().described[0].title.as_deref(),
        Some("feat: the closeout")
    );
    let events = world.events_of(&session.token.0, "change-described");
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["payload"]["title"], "feat: the closeout");
    let artifact = events[0]["payload"]["artifact"]
        .as_str()
        .expect("the body's artifact")
        .to_owned();
    world
        .onevcs()
        .args(["artifact", "cat", &artifact])
        .assert()
        .success()
        .stdout(DESCRIBED);

    let landed = onevcs::publish(&providers, &session.token, &PublishRequest::default())
        .expect("the closeout publication runs");
    assert_eq!(landed.outcome, PublishOutcome::ChangeOpen(url.clone()));
    assert_eq!(host.state().made_ready.len(), 1, "the draft was lifted");
    assert_eq!(world.events_of(&session.token.0, "draft-lifted").len(), 1);
    assert_eq!(
        host.state().changes.len(),
        1,
        "one change request throughout"
    );
    let shown = onevcs::session_change(&providers, &session.token)
        .expect("the read runs")
        .expect("the change request is still open");
    assert!(!shown.draft, "open for review now");
    assert_eq!(
        shown.body, DESCRIBED,
        "with the description the closeout wrote"
    );
}

/// The kind an event this build handed back names, in this build's own vocabulary.
fn kind_of(event: &onevcs::Envelope) -> onevcs::EventKind {
    serde_json::from_value(serde_json::json!(event.kind)).expect("a kind this build names")
}

/// The phase an event this build handed back was stamped at, which every one carries.
fn stamped(event: &onevcs::Envelope) -> Phase {
    event
        .dimensions
        .phase
        .expect("every event a reader hands back carries its phase")
}

#[test]
fn a_stream_written_before_the_shared_envelope_reads_as_values_at_the_phases_that_build_read() {
    // The typed half of `filter.rs`'s journey over the same checked-in stream: every
    // filter 0.23.0 was asked is asked of `EventStream` here, and it hands back the
    // same events — with a phase on every one of them, the one a phase-less line's
    // kind decides where the line carried none.
    let (stream, answers) = crate::filter::pre_adoption_stream();
    let token = SessionToken(
        answers["stream"]
            .as_str()
            .expect("the stream names its token")
            .to_owned(),
    );
    let world = World::new();
    inhabit(&world);
    let streams = world.home().join("streams");
    std::fs::create_dir_all(&streams).expect("a streams directory");
    // llmlint: ignore-block[tests_mirror_real_usage] as in `filter.rs`: the record an
    // earlier build left is the input, and no interface of this build writes one in its
    // shape. Every read below goes through the public `EventStream`.
    std::fs::write(streams.join(format!("{}.ndjson", token.0)), &stream)
        .expect("the earlier build's stream, where it left it");
    // llmlint: ignore-end[tests_mirror_real_usage]
    let written: Vec<serde_json::Value> = stream
        .lines()
        .map(|line| serde_json::from_str(line).expect("every line is an envelope"))
        .collect();

    for answer in answers["answers"].as_array().expect("a list of answers") {
        let filter: EventFilter = match &answer["filter"] {
            serde_json::Value::Null => EventFilter::default(),
            spec => serde_json::from_value(spec.clone()).expect("a filter 0.23.0 took"),
        };
        let read = EventStream::open_filtered(&token, filter)
            .expect("the stream opens")
            .read()
            .expect("every line of it reads");
        let seqs: Vec<u64> = read.iter().map(|event| event.seq).collect();
        let expected: Vec<u64> = answer["seqs"]
            .as_array()
            .expect("the events that build answered")
            .iter()
            .map(|seq| seq.as_u64().expect("a seq"))
            .collect();
        assert_eq!(seqs, expected, "{}", answer["filter"]);
        for event in &read {
            let line = &written[usize::try_from(event.seq).expect("a line") - 1];
            let phase = match line.get("phase") {
                Some(named) => serde_json::from_value(named.clone()).expect("a phase"),
                None => Phase::of(kind_of(event)).unwrap_or(Phase::Development),
            };
            assert_eq!(stamped(event), phase, "seq {}", event.seq);
        }
    }
}

/// Append bytes to a stream file as a writer part-way through a line leaves them.
fn tear(path: &std::path::Path, text: &str) {
    use std::io::Write;
    std::fs::OpenOptions::new()
        .append(true)
        .open(path)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .expect("the stream takes the bytes");
}

#[test]
fn an_event_stream_reads_a_record_its_writer_has_not_finished_once_it_is_whole() {
    // A final line no newline has ended is a record still being written, not a line
    // that is not an envelope: the reader hands back nothing for it and refuses
    // nothing, and the same reader hands it back on the read after its writer finishes.
    let world = World::new();
    inhabit(&world);
    let (_origin, identity) = hosted(&world, REVIEWED);
    let vcs = knowing(&identity);
    let session = open(&vcs, "feature/half-written");
    let mut reader = EventStream::open(&session.token).expect("the session's stream");
    let before = reader.read().expect("what the session recorded");
    assert!(!before.is_empty(), "the session recorded something");

    let path = world
        .home()
        .join("streams")
        .join(format!("{}.ndjson", session.token.0));
    let written = std::fs::read_to_string(&path).expect("the stream");
    let mut next: serde_json::Value =
        serde_json::from_str(written.lines().last().expect("a last event")).expect("an envelope");
    let seq = next["seq"].as_u64().expect("a seq") + 1;
    next["seq"] = serde_json::Value::from(seq);
    let next = next.to_string();
    let (head, tail) = next.split_at(next.len() / 2);

    // llmlint: ignore-block[tests_mirror_real_usage] the file *is* the input under test: a
    // record half-way through its write is a state no interface can hold still for a
    // reader to meet, because a writer finishes a line in the call that starts it. Every
    // read below goes through the public `EventStream`.
    tear(&path, head);
    // llmlint: ignore-end[tests_mirror_real_usage]
    assert!(
        reader
            .read()
            .expect("a record still being written is not a refusal")
            .is_empty(),
        "a record nobody has finished was handed back"
    );
    assert_eq!(
        EventStream::open(&session.token)
            .expect("the stream")
            .read()
            .expect("a fresh reader refuses nothing either")
            .len(),
        before.len(),
        "a fresh reader reads every whole record before the torn one"
    );

    // llmlint: ignore-block[tests_mirror_real_usage] as above: the writer finishing its line.
    tear(&path, &format!("{tail}\n"));
    // llmlint: ignore-end[tests_mirror_real_usage]
    let after = reader.read().expect("the finished record");
    assert_eq!(
        after.iter().map(|event| event.seq).collect::<Vec<_>>(),
        vec![seq],
        "the record, once whole, is handed back once"
    );
}

#[test]
fn a_release_record_its_writer_has_not_finished_still_hands_back_the_releases_before_it() {
    // The correlated read takes the identity's release record whole on every read, so
    // a record being appended to it at that moment ends in a line no newline has ended.
    // The releases before it are this session's all the same, and refusing the whole
    // record over a write in progress would have a consumer wait on releases it has.
    let world = World::new();
    inhabit(&world);
    let (_origin, _identity) = hosted(&world, LOCAL);
    releasing(&world);
    let session = landed(&world, "feature/half-recorded", "one.txt");
    EventStream::open(&session.token)
        .expect("the session's stream")
        .read()
        .expect("everything through the close");
    let container = "container".parse().expect("a target name");
    onevcs::acknowledge_release(&session.token.0, &container, "2.0.0", false)
        .expect("this landing's release is recorded");

    // llmlint: ignore-block[tests_mirror_real_usage] the file *is* the input under test: a
    // release record part-way through an append is a state no release verb can hold still
    // for a reader to meet. The read below goes through the public `EventStream`.
    tear(&release_record_of(&world), "{\"v\":1,\"ts\":\"2026-");
    // llmlint: ignore-end[tests_mirror_real_usage]
    let read = EventStream::open(&session.token)
        .expect("the session's stream")
        .read()
        .expect("a release record still being written is not a refusal");
    assert_eq!(
        read.iter()
            .filter(|event| event.stream.starts_with("releases-"))
            .map(kind_of)
            .collect::<Vec<_>>(),
        vec![
            onevcs::EventKind::ReleaseAcknowledged,
            onevcs::EventKind::ReleaseObserved
        ],
        "the releases recorded before the torn line are still this session's"
    );
}

#[test]
fn preserving_a_branch_answers_what_it_did_and_the_enumeration_beside_it_names_it() {
    // The two seams `onepipeline shutdown` is written against, driven the way it
    // drives them: the shutdown asks each live dispatch to commit, preserves the
    // branch it committed to, and then reads the enumeration to report what it kept.
    // Both answer values, because a shutdown routing on *what happened* to each of
    // fifty branches cannot parse fifty sentences.
    let world = World::new();
    inhabit(&world);
    let (origin, identity) = hosted(&world, LOCAL);
    // Installed so that reaching a host would be possible, which is what makes the
    // assertion below that none was reached mean something.
    world.install_fake_host(&origin);

    let session = open(&Git, "feature/preserved-by-the-library");
    world.commit_file(
        &session.worktree,
        "one.txt",
        "one\n",
        "feat: what a shutdown must keep",
    );
    let clone = session
        .worktree
        .parent()
        .expect("a worktree lives under its run root")
        .join("clone");
    let tip = world
        .git(
            &clone,
            &["rev-parse", &format!("refs/heads/{}", session.branch)],
        )
        .trim()
        .to_owned();

    let request = onevcs::PreserveRequest {
        repo: "hosted".to_owned(),
        branch: session.branch.clone(),
        term_scope: Default::default(),
    };
    let preserved = onevcs::preserve(&request).expect("the branch is preserved");
    assert_eq!(preserved.outcome, onevcs::Preservation::Pushed);
    assert_eq!(preserved.identity, identity.origin);
    assert_eq!(preserved.branch, session.branch);
    assert_eq!(preserved.commit.as_deref(), Some(tip.as_str()));
    assert_eq!(
        preserved.remote.as_deref(),
        Some(origin.to_string_lossy().as_ref()),
        "a run clone's `origin` is the identity's own origin rather than the checkout \
         that lent it objects"
    );
    assert_eq!(
        preserved.from, clone,
        "the branch is pushed from the run clone that holds it: {preserved:?}"
    );
    // The one thing it asks the host is whether the origin is public, which decides
    // whether the branch is held to the public boundary before it is pushed.
    let asked: Vec<String> = world
        .host_calls()
        .into_iter()
        .filter(|call| call != "api repos/acme-corp/hosted --include")
        .collect();
    assert!(
        asked.is_empty(),
        "a preservation reaches git and nothing else: {asked:?}"
    );

    // The same request again finds the work already kept and pushes nothing, which is
    // what lets a shutdown re-run over a list it has already worked through.
    let again = onevcs::preserve(&request).expect("preserving it again is an answer");
    assert_eq!(again.outcome, onevcs::Preservation::AlreadyOnOrigin);
    assert_eq!(again.commit, preserved.commit);
    assert_eq!(again.remote, preserved.remote);

    // …and the enumeration this is read beside, which had no library form at all: the
    // row says the work is somewhere that outlives the host, and still names the verb
    // that lands it.
    for scope in [Scope::Repo("hosted".to_owned()), Scope::All] {
        let rows = onevcs::recoverable(&scope).expect("the enumeration answers");
        let row = rows
            .iter()
            .find(|row| row.branch.branch == session.branch)
            .unwrap_or_else(|| panic!("{scope:?} names the preserved branch: {rows:?}"));
        let on_origin = row
            .on_origin
            .as_ref()
            .unwrap_or_else(|| panic!("the row says where the work is: {row:?}"));
        assert_eq!(on_origin.commit, tip);
        assert_eq!(Some(on_origin.remote.clone()), preserved.remote);
        assert_eq!(row.identity, identity.origin);
        assert!(
            !row.recover_command.is_empty(),
            "being on the origin is not being published: {row:?}"
        );
        assert_eq!(row.landed, Landed::No);
    }
}

#[test]
fn preserving_a_branch_with_nowhere_to_go_still_names_the_commit_at_risk() {
    // The answer a shutdown acts on hardest: this host holds work and there is nowhere
    // for it to go, so the machine going away takes it. The engine reports each branch
    // it kept and each it could not, and it reads both off this value — so a `NoRemote`
    // answer that named no commit would leave it re-reading git for what the verb had
    // already had in hand, and would name a branch at risk without naming which work.
    let world = World::new();
    inhabit(&world);
    let checkout = world.path("stranded");
    std::fs::create_dir_all(&checkout).expect("a scratch checkout");
    world.git(&checkout, &["init", "-q", "."]);
    world.commit_file(&checkout, "base.txt", "base\n", "chore: the first commit");
    world.git(&checkout, &["checkout", "-q", "-b", "feature/stranded"]);
    world.commit_file(
        &checkout,
        "one.txt",
        "one\n",
        "feat: work with nowhere to go",
    );
    world.git(&checkout, &["checkout", "-q", "main"]);
    // Registered under an origin an operator named, which the repository itself does not
    // have: what decides this outcome is whether the *location holding the branch* has an
    // `origin` to push to, and never what the registry or the policy says.
    assert_eq!(
        run(
            &[
                "onevcs",
                "register",
                &checkout.to_string_lossy(),
                "--origin",
                "https://github.com/acme-corp/stranded.git",
            ],
            Providers::real(),
        ),
        0,
        "the repository registers"
    );
    let stranded = world
        .git(&checkout, &["rev-parse", "refs/heads/feature/stranded"])
        .trim()
        .to_owned();

    let preserved = onevcs::preserve(&onevcs::PreserveRequest {
        repo: "stranded".to_owned(),
        branch: "feature/stranded".to_owned(),
        term_scope: Default::default(),
    })
    .expect("a branch with nowhere to go is an answer rather than a failure");
    assert_eq!(preserved.outcome, onevcs::Preservation::NoRemote);
    assert_eq!(
        preserved.commit.as_deref(),
        Some(stranded.as_str()),
        "the commit nothing outside this host carries is the one this names: {preserved:?}"
    );
    assert_eq!(
        preserved.remote, None,
        "and there is no remote it went to, which is the one field an outcome drops: \
         {preserved:?}"
    );
    assert_eq!(preserved.from, checkout);
}

#[test]
fn preserving_a_branch_no_checkout_of_the_identity_holds_is_refused_by_name() {
    let world = World::new();
    inhabit(&world);
    let (_origin, identity) = hosted(&world, LOCAL);

    let refused = onevcs::preserve(&onevcs::PreserveRequest {
        repo: "hosted".to_owned(),
        branch: "feature/nobody-has-this".to_owned(),
        term_scope: Default::default(),
    })
    .expect_err("a branch nothing holds is nothing to preserve")
    .to_string();
    assert!(
        refused.contains("feature/nobody-has-this")
            && refused.contains(&identity.origin)
            && refused.contains("onevcs recoverable"),
        "the refusal names the branch, the identity, and what lists the branches there \
         are: {refused}"
    );
}

/// A publication that closed `checks-unsettled`, and the merge the host performed
/// after it had stopped watching.
///
/// `onevcs` issue 162, as its reporter met it: a `change-auto` publication's fixed
/// watch ran out, the host merged the change five seconds later, and every read
/// afterwards went on saying `closed without landing` — so a second attempt
/// republished work the base already carried.
///
/// Nothing about the merge is visible to the reads that follow. It is performed out
/// of a clone of its own, so no repository this host reads has seen it; its subject
/// names no change request, so the base's history cannot decide it; and no landing
/// was recorded, because the publication that would have recorded one had already
/// ended. The only thing that knows is the host.
struct LateMerge {
    world: World,
    session: Session,
    /// The host as it stood at the close: the change request open and unmerged.
    before: MemoryHost,
    /// The same host once it has merged the change on its own clock.
    after: MemoryHost,
    /// The commit it merged at, which is a real commit on the real base.
    merged: String,
}

/// The policy that hands the merge to the host, which is the one this can happen
/// under: the host lands the change on its own clock and the publication watches.
const HOST_LANDS: &str = "{publication: change-auto, approvals: required}";

fn late_merge(branch: &str) -> LateMerge {
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, HOST_LANDS);
    world.install_pre_push(&world.path("hosted"), "exit 0");
    let host = MemoryHost::new();

    // The host declares no required check on the change, so it never lands it: the
    // watch runs out, and the publication closes `checks-unsettled`.
    std::env::set_var("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1");
    let session = open(&Git, branch);
    world.commit_file(
        &session.worktree,
        "one.txt",
        "one\n",
        "feat: add the thing the host merges late",
    );
    let published = onevcs::publish(
        &Providers {
            vcs: &Git,
            hosting: &host,
        },
        &session.token,
        &PublishRequest::default(),
    )
    .expect("a bound that elapsed is an outcome");
    std::env::set_var("ONEVCS_CHECKS_TIMEOUT_SECONDS", "20");
    let PublishOutcome::Failed { kind, .. } = &published.outcome else {
        panic!("the watch must run out: {published:?}");
    };
    assert_eq!(*kind, FailureKind::ChecksUnsettled);

    // …and then the host merges, out of a clone of its own.
    let merger = world.clone_of(&origin, "merger");
    world.git(&merger, &["fetch", "-q", "origin", branch]);
    let head = world
        .git(&merger, &["rev-parse", "FETCH_HEAD"])
        .trim()
        .to_owned();
    world.git(&merger, &["merge", "--squash", "FETCH_HEAD"]);
    world.git(
        &merger,
        &[
            "commit",
            "-q",
            "-m",
            "feat: add the thing the host merges late",
        ],
    );
    world.git(&merger, &["push", "-q", "origin", "main"]);
    let merged = world.git(&merger, &["rev-parse", "HEAD"]).trim().to_owned();

    let state = host.state();
    let change = state.changes[0].id.clone();
    let mut merged_state = state.clone();
    merged_state
        .merges
        .insert(change, MergeOutcome::Merged(onevcs::Sha(merged.clone())));
    // …from the head the publication pushed, which is what a host reports a merge was
    // of: the in-memory host never saw the push, so the scenario says what it merged.
    merged_state.changes[0].head_sha = onevcs::Sha(head);
    LateMerge {
        world,
        session,
        before: MemoryHost::seeded(state),
        after: MemoryHost::seeded(merged_state),
        merged,
    }
}

/// A host that counts what it is asked about a merge, and answers everything else
/// exactly as the host behind it does.
///
/// Nothing is stood in for: every answer is the in-memory host's own. What is added
/// is a tally, because "the host is asked **once** per read" is a property of the
/// caller that no answer can show — a second ask returns the same thing as the first.
#[derive(Debug)]
struct Counting<'a> {
    behind: &'a MemoryHost,
    asked: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl<'a> Counting<'a> {
    fn over(behind: &'a MemoryHost) -> Self {
        Counting {
            behind,
            asked: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        }
    }

    /// How many times the host has been asked where the change request merged,
    /// resetting the tally for the next read.
    fn asks(&self) -> usize {
        self.asked.swap(0, std::sync::atomic::Ordering::AcqRel)
    }
}

impl Hosting for Counting<'_> {
    fn for_repo(&self, slug: &str) -> onevcs::Result<Box<dyn RemoteHost>> {
        Ok(Box::new(CountingHost {
            behind: self.behind.for_repo(slug)?,
            asked: std::sync::Arc::clone(&self.asked),
        }))
    }
}

struct CountingHost {
    behind: Box<dyn RemoteHost>,
    asked: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl RemoteHost for CountingHost {
    fn authenticated_user(&self) -> onevcs::Result<String> {
        self.behind.authenticated_user()
    }

    fn open_change(&self, req: onevcs::ChangeSpec) -> onevcs::Result<ChangeRequest> {
        self.behind.open_change(req)
    }

    fn find_changes(&self, head: &str, base: &str) -> onevcs::Result<Vec<ChangeRequest>> {
        self.behind.find_changes(head, base)
    }

    fn change_checks(&self, cr: &ChangeRequest) -> onevcs::Result<onevcs::ChangeChecks> {
        self.behind.change_checks(cr)
    }

    fn check_log(&self, cr: &ChangeRequest, check: &Check) -> onevcs::Result<onevcs::ArtifactId> {
        self.behind.check_log(cr, check)
    }

    fn merge(&self, cr: &ChangeRequest, policy: MergePolicy) -> onevcs::Result<MergeOutcome> {
        self.behind.merge(cr, policy)
    }

    fn merged_at(&self, cr: &ChangeRequest) -> onevcs::Result<Option<onevcs::Sha>> {
        self.asked
            .fetch_add(1, std::sync::atomic::Ordering::Release);
        self.behind.merged_at(cr)
    }

    // The question a late merge is now asked as: where it merged and at which head, in
    // the one read — counted as the same one question.
    fn merged_head(&self, cr: &ChangeRequest) -> onevcs::Result<Option<onevcs::MergedChange>> {
        self.asked
            .fetch_add(1, std::sync::atomic::Ordering::Release);
        self.behind.merged_head(cr)
    }

    fn ready_for_review(&self, cr: &ChangeRequest) -> onevcs::Result<()> {
        self.behind.ready_for_review(cr)
    }

    fn is_draft(&self, cr: &ChangeRequest) -> onevcs::Result<bool> {
        self.behind.is_draft(cr)
    }

    fn required_checks_on(&self, base: &str) -> onevcs::Result<onevcs::RequiredChecks> {
        self.behind.required_checks_on(base)
    }

    fn describe_change(
        &self,
        cr: &ChangeRequest,
        title: Option<&str>,
        body: &str,
    ) -> onevcs::Result<()> {
        self.behind.describe_change(cr, title, body)
    }

    fn change_description(&self, cr: &ChangeRequest) -> onevcs::Result<onevcs::Description> {
        self.behind.change_description(cr)
    }
}

#[test]
fn a_change_request_merged_after_the_checks_bound_is_landed_by_the_next_status() {
    let scenario = late_merge("feature/late-merge");
    let world = &scenario.world;

    // A read taken while the change request is still open and unmerged: the host is
    // asked its one question, answers "not yet", and the record is left exactly as
    // it stands — which is what an open or closed-unmerged change request gets.
    let open = Counting::over(&scenario.before);
    let before = report(world, "feature/late-merge", &open);
    assert_ne!(
        before["publication"]["landed"]["state"], "yes",
        "an unmerged change request must not be reported as landed: {before}"
    );
    assert_eq!(
        open.asks(),
        1,
        "the read asks the host where the change merged exactly once"
    );

    // The next read meets the same recorded change request on a host that has since
    // merged it: it asks once, and takes the answer into *this* report — landed, at
    // the host's own merge commit, decided by the tier a recorded landing decides.
    let merged = Counting::over(&scenario.after);
    let after = report(world, "feature/late-merge", &merged);
    assert_eq!(
        merged.asks(),
        1,
        "the read asks the host where the change merged exactly once"
    );
    assert_eq!(after["publication"]["state"], "landed", "{after}");
    assert_eq!(after["publication"]["landed"]["state"], "yes", "{after}");
    assert_eq!(
        after["publication"]["landed"]["evidence"]["commit"], scenario.merged,
        "the landing is the host's own merge commit: {after}"
    );
    // The guidance a planner acts on is recomputed from that state rather than left
    // saying there is something to publish — which is what sent a second worker at
    // work the base already carried.
    assert!(
        after["next"]["because"]
            .as_str()
            .expect("a next step says why")
            .contains("the work landed"),
        "{after}"
    );
    assert_eq!(after["next"]["command"], serde_json::Value::Null, "{after}");

    // The publication checkout was fast-forwarded onto the landing, which is what
    // makes the commit readable at all for every later read.
    assert_eq!(
        world
            .git(&world.path("hosted"), &["rev-parse", "HEAD"])
            .trim(),
        scenario.merged,
        "the publication checkout is fast-forwarded onto the landing"
    );

    // …and it was *recorded*, not re-derived: a host that has forgotten the merge
    // entirely answers the same, because the next read reads the landing this one
    // wrote and asks the host nothing at all.
    let forgetful = MemoryHost::new();
    let nothing_to_ask = Counting::over(&forgetful);
    let again = report(world, "feature/late-merge", &nothing_to_ask);
    assert_eq!(again["publication"]["landed"]["state"], "yes", "{again}");
    assert_eq!(
        again["publication"]["landed"]["evidence"]["commit"], scenario.merged,
        "{again}"
    );
    assert_eq!(
        nothing_to_ask.asks(),
        0,
        "a landing already on the record asks the host nothing"
    );
}

#[test]
fn a_change_request_merged_after_the_checks_bound_is_landed_by_the_next_release_status() {
    // The read a consumer is waiting on, and the one that cost the report its hour:
    // a release is sequenced against the landing commit, so a change reported
    // unlanded holds every consumer of that release indefinitely.
    let scenario = late_merge("feature/late-release");
    let world = &scenario.world;
    std::fs::write(
        world.home().join("releases.yml"),
        format!(
            r#"version: 1
default:
  adoption: fast
repositories:
  - match: {{path: "{checkout}"}}
    adoption: published
    default_target: crate
    targets:
      - name: crate
        style: automated
        probe:
          shell: 'cat "$HOME/answers/crate"'
          timeout_seconds: 20
"#,
            checkout = world.path("hosted").to_string_lossy(),
        ),
    )
    .expect("a release-targets file");
    let answers = world.path("answers");
    std::fs::create_dir_all(&answers).expect("an answers directory");
    std::fs::write(answers.join("crate"), "1.0.0\n").expect("what the probe answers");

    let merged = Counting::over(&scenario.after);
    let said = stdout_of(|| {
        assert_eq!(
            run(
                &["onevcs", "release", "status", "feature/late-release"],
                Providers {
                    vcs: &Git,
                    hosting: &merged,
                },
            ),
            0,
            "the release status is reported"
        );
    });
    assert_eq!(
        merged.asks(),
        1,
        "the read asks the host where the change merged exactly once"
    );
    assert!(
        !said.contains("not landed"),
        "a release read must not report a merged change as unlanded: {said}"
    );
    assert!(said.contains("not released"), "{said}");

    // …and it recorded the landing where it found it, so the read after it answers
    // from the record rather than asking again.
    let forgetful = MemoryHost::new();
    let nothing_to_ask = Counting::over(&forgetful);
    let after = report(world, "feature/late-release", &nothing_to_ask);
    assert_eq!(after["publication"]["landed"]["state"], "yes", "{after}");
    assert_eq!(
        after["publication"]["landed"]["evidence"]["commit"], scenario.merged,
        "{after}"
    );
    assert_eq!(nothing_to_ask.asks(), 0);
}

#[test]
fn a_change_request_merged_after_the_checks_bound_is_not_republished_by_the_next_publish() {
    // What the unreconciled record actually cost: the retry opened a second change
    // request for work the base already carried, and a worker spent an attempt on it.
    let scenario = late_merge("feature/late-publish");
    let merged = Counting::over(&scenario.after);

    let again = onevcs::publish(
        &Providers {
            vcs: &Git,
            hosting: &merged,
        },
        &scenario.session.token,
        &PublishRequest::default(),
    )
    .expect("a second publication runs");
    assert_eq!(
        again.outcome,
        PublishOutcome::NothingToPublish,
        "the base already carries this work: {again:?}"
    );
    assert_eq!(
        scenario.after.state().changes.len(),
        1,
        "no second change request was opened for work already on the base"
    );

    // …and the landing it met is on the record, so every later read answers from it.
    let forgetful = MemoryHost::new();
    let nothing_to_ask = Counting::over(&forgetful);
    let after = report(&scenario.world, "feature/late-publish", &nothing_to_ask);
    assert_eq!(after["publication"]["landed"]["state"], "yes", "{after}");
    assert_eq!(
        after["publication"]["landed"]["evidence"]["commit"], scenario.merged,
        "{after}"
    );
    assert_eq!(nothing_to_ask.asks(), 0);
}

/// The two issues, in two repositories, GitHub reports a change request closing.
const CLOSED_ISSUES: [&str; 2] = ["acme-corp/hosted#12", "acme-corp/tracker#3"];

/// A session on a change-request identity ruled `policy`, against the substituted host,
/// holding one commit of work ready to publish.
fn session_with_work_to_publish(policy: &str, branch: &str) -> (World, Session) {
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, policy);
    world.install_fake_host(&origin);
    world.install_pre_push(&world.path("hosted"), "exit 0");
    let session = open(&Git, branch);
    world.commit_file(
        &session.worktree,
        "closing.txt",
        "closing\n",
        "feat: add the thing that closes two issues",
    );
    (world, session)
}

/// The `change-merged` events `token`'s stream carries for change request `url`, read
/// back the way a consumer re-reads a closed session's persisted stream.
fn merges_recorded(token: &SessionToken, url: &str) -> (Vec<serde_json::Value>, usize) {
    let events = EventStream::open(token)
        .expect("the closed session's stream")
        .read()
        .expect("its events");
    let merged = events
        .iter()
        .filter(|event| kind_of(event) == onevcs::EventKind::ChangeMerged)
        .filter(|event| event.payload["url"] == url)
        .map(|event| serde_json::Value::Object(event.payload.clone()))
        .collect();
    let completed = events
        .iter()
        .filter(|event| kind_of(event) == onevcs::EventKind::MergeCompleted)
        .count();
    (merged, completed)
}

#[test]
fn a_change_merged_after_its_session_closed_is_recorded_by_the_next_status_with_the_issues_it_closes(
) {
    let (world, session) = session_with_work_to_publish(
        "{publication: change-auto, approvals: required, drafts: {disabled: true}}",
        "feature/closes-late",
    );
    // The required check never settles while the publication watches, so the watch
    // runs out and the change request is left open, armed to merge. A poll longer than
    // the bound reads the host at most twice however fast this host runs, so the calls
    // the watch makes are a count the baseline can hold rather than a race.
    world.host_checks(&[crate::world::Check {
        name: "gate",
        status: "in_progress",
        conclusion: None,
        required: true,
    }]);
    std::env::set_var("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1");
    std::env::set_var("ONEVCS_CHECKS_POLL_SECONDS", "2");
    let published = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("a bound that elapsed is an outcome");
    std::env::set_var("ONEVCS_CHECKS_TIMEOUT_SECONDS", "20");
    std::env::set_var("ONEVCS_CHECKS_POLL_SECONDS", "0.02");
    assert!(
        matches!(
            &published.outcome,
            PublishOutcome::Failed {
                kind: FailureKind::ChecksUnsettled,
                ..
            }
        ),
        "{published:?}"
    );
    onevcs::close_session(&Providers::real(), &session.token).expect("the session closes");

    // A person merges it on the host, which reports it closing two issues.
    world.host_closes(1, &CLOSED_ISSUES);
    let landed = world.person_merges(
        1,
        crate::world::PersonMerge::Squash,
        "2026-10-11T09:30:00Z",
        crate::world::HeadAfter::Kept,
    );

    // The status after the merge asks for the open change in one query, which is answered in
    // this process; the baseline holds that query where it once held the REST listing.
    let _host = world.serve_reviews("acme-corp/hosted");
    let after = report(&world, "feature/closes-late", Providers::real().hosting);
    assert_eq!(after["publication"]["landed"]["state"], "yes", "{after}");
    crate::call_baseline::assert_no_call_beyond(&world, "late-merge-status");

    let url = "https://github.com/acme-corp/hosted/pull/1";
    let (merged, completed) = merges_recorded(&session.token, url);
    assert_eq!(
        merged.len(),
        1,
        "exactly one landing on the session's stream: {merged:#?}"
    );
    assert_eq!(merged[0]["sha"], landed, "{merged:#?}");
    assert_eq!(
        merged[0]["closes"],
        serde_json::json!(CLOSED_ISSUES),
        "{merged:#?}"
    );
    assert_eq!(completed, 0, "a late merge records no merge-completed");
}

#[test]
fn a_change_merged_after_its_session_closed_is_recorded_by_the_standings_read_with_the_issues_it_closes(
) {
    let (world, session) = session_with_work_to_publish(REVIEWED, "feature/closes-standing");
    world.host_visibility("acme-corp/hosted", "private");
    let _reviews = world.serve_reviews("acme-corp/hosted");
    let published = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("the publication runs");
    let PublishOutcome::ChangeReviewDraft(url) = &published.outcome else {
        panic!("change-open leaves its change request open for review: {published:?}");
    };
    let url = url.clone();
    // Closing a session whose publication already closed it is answered, not refused.
    let _ = onevcs::close_session(&Providers::real(), &session.token);

    world.host_closes(1, &CLOSED_ISSUES);
    let landed = world.person_merges(
        1,
        crate::world::PersonMerge::Squash,
        "2026-10-11T09:30:00Z",
        crate::world::HeadAfter::Kept,
    );

    let read = onevcs::change_standings(
        &Providers::real(),
        &onevcs::ChangeStandingsRequest {
            repo: "github.com/acme-corp/hosted".to_owned(),
            root: "main".to_owned(),
            changes: vec![url.clone()],
        },
    )
    .expect("the standings read answers");
    assert!(
        matches!(
            &read.standings[0].state,
            onevcs::ChangeState::Merged { landing: true, .. }
        ),
        "{read:?}"
    );
    crate::call_baseline::assert_no_call_beyond(&world, "late-merge-standings");

    let (merged, completed) = merges_recorded(&session.token, url.as_str());
    assert_eq!(
        merged.len(),
        1,
        "exactly one landing on the session's stream: {merged:#?}"
    );
    assert_eq!(merged[0]["sha"], landed, "{merged:#?}");
    assert_eq!(
        merged[0]["closes"],
        serde_json::json!(CLOSED_ISSUES),
        "{merged:#?}"
    );
    assert_eq!(completed, 0, "a standings read records no merge-completed");
}

/// The landing events `token`'s persisted stream holds, by kind, each read back through
/// `landing_closes` the way a consumer reads what it relays.
fn closures_on_stream(token: &SessionToken) -> Vec<(onevcs::EventKind, Vec<String>)> {
    EventStream::open(token)
        .expect("the session's stream")
        .read()
        .expect("its events")
        .iter()
        .filter(|event| {
            matches!(
                kind_of(event),
                onevcs::EventKind::ChangeMerged | onevcs::EventKind::MergeCompleted
            )
        })
        .map(|event| {
            let closes = onevcs::landing_closes(event).expect("the landing's closures read");
            (kind_of(event), closes)
        })
        .collect()
}

#[test]
fn landing_events_an_older_release_wrote_without_closes_read_as_closing_nothing() {
    // A consumer adopting a run re-reads streams written before `closes` existed. Those
    // landings are this build's own lines with the field absent, so the journey records
    // a real watched merge and then takes `closes` out of its persisted landing lines —
    // every other byte stays what a release wrote.
    let (world, session) = session_with_work_to_publish(DIRECT, "feature/closes-legacy");
    world.host_closes(1, &CLOSED_ISSUES);
    let published = onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("the publication runs");
    assert!(
        matches!(published.outcome, PublishOutcome::Merged(_)),
        "{published:?}"
    );
    let current = closures_on_stream(&session.token);
    let issues: Vec<String> = CLOSED_ISSUES
        .iter()
        .map(|&issue| issue.to_owned())
        .collect();
    assert_eq!(
        current,
        vec![
            (onevcs::EventKind::ChangeMerged, issues.clone()),
            (onevcs::EventKind::MergeCompleted, issues),
        ],
        "this build's landings read back with what they closed"
    );

    let path = world
        .home()
        .join("streams")
        .join(format!("{}.ndjson", session.token.0));
    let written = std::fs::read_to_string(&path).expect("the session's stream");
    let without = |line: &str| -> String {
        let Some(start) = line.find(",\"closes\":[") else {
            return line.to_owned();
        };
        let end = start + line[start..].find(']').expect("the list ends") + 1;
        format!("{}{}", &line[..start], &line[end..])
    };
    // llmlint: ignore-block[tests_mirror_real_usage] the file *is* the input under test:
    // no interface of this build writes a landing without `closes`, so the line an older
    // release wrote can only be put there directly. The lines are this build's own real
    // landings less that one member (and, below, with a `closes` no build writes), and
    // every read goes through the real typed reader.
    let legacy: String = written
        .lines()
        .map(|line| format!("{}\n", without(line)))
        .collect();
    assert_eq!(
        legacy.matches("\"closes\"").count(),
        0,
        "no landing line carries `closes` now: {legacy}"
    );
    assert_ne!(legacy, written, "the landing lines carried `closes` before");
    std::fs::write(&path, &legacy).expect("the stream an older release wrote");
    assert_eq!(
        closures_on_stream(&session.token),
        vec![
            (onevcs::EventKind::ChangeMerged, Vec::new()),
            (onevcs::EventKind::MergeCompleted, Vec::new()),
        ],
        "a landing with no `closes` reads as closing nothing, and is not refused"
    );

    // A `closes` that is present but is not a list of issues is refused, never read as
    // part of a set.
    let malformed = legacy.replacen(
        "\"payload\":{",
        "\"payload\":{\"closes\":\"acme-corp/hosted#12\",",
        usize::MAX,
    );
    std::fs::write(&path, &malformed).expect("a stream whose `closes` is not a list");
    // llmlint: ignore-end[tests_mirror_real_usage]
    let events = EventStream::open(&session.token)
        .expect("the session's stream")
        .read()
        .expect("its events");
    let landing = events
        .iter()
        .find(|event| kind_of(event) == onevcs::EventKind::MergeCompleted)
        .expect("the landing is still on the stream");
    let refused = onevcs::landing_closes(landing).expect_err("a string is not a list");
    assert!(
        refused.to_string().contains("`closes` is not a list"),
        "{refused}"
    );
}

/// A change request a `checks-unsettled` close stopped watching, which a person then
/// merged at an older head than was published — so no read records that merge as the
/// branch's landing, and `release status` finds it in the base's history instead.
///
/// Two reads in this one process: a `status` that asks the host about the merge while the
/// host says the change closes `acme-corp/hosted#12` and records nothing, then — once
/// `between` has changed what the host says — a `release status` that asks again and
/// records the landing. Answers that landing's `change-merged` payload.
fn read_twice_at_an_older_head(between: impl FnOnce(&World)) -> serde_json::Value {
    let hosted = crate::host::Hosted::new(crate::host::AUTOMATED_READY);
    let world = &hosted.world;
    std::fs::write(
        world.home().join("releases.yml"),
        "version: 1\ndefault:\n  adoption: fast\nrepositories:\n  - match: {name: '*'}\n    \
         default_target: crate\n    targets:\n      - {name: crate, style: human-step, action: \
         push the tag}\n",
    )
    .expect("a release-targets file");
    world.install_pre_push(&hosted.checkout, "exit 0");
    world.host_checks(&[crate::world::Check {
        name: "gate",
        status: "in_progress",
        conclusion: None,
        required: true,
    }]);
    let opened = world
        .onevcs()
        .args([
            "session",
            "open",
            "hosted",
            "--branch",
            "feature/read-twice",
        ])
        .output()
        .expect("the binary runs");
    let token = crate::world::token_of(&opened.stdout);
    let worktree = crate::world::worktree_of(&opened.stdout);
    world.commit_file(&worktree, "first.txt", "first\n", "feat: the first half");
    let older = world.git(&worktree, &["rev-parse", "HEAD"]);
    world.commit_file(&worktree, "second.txt", "second\n", "feat: the second half");
    let published = world
        .onevcs()
        .env("ONEVCS_CHECKS_TIMEOUT_SECONDS", "1")
        .args(["publish", &token])
        .output()
        .expect("the binary runs");
    assert_eq!(published.status.code(), Some(1), "{published:?}");
    let closed = world
        .onevcs()
        .args(["session", "close", &token])
        .output()
        .expect("the binary runs");
    assert!(closed.status.success(), "{closed:?}");
    world.person_force_pushes(1, &older);
    world.host_closes(1, &["acme-corp/hosted#12"]);
    world.person_merges(
        1,
        crate::world::PersonMerge::SquashSaying("Closes #5"),
        "2026-10-11T09:30:00Z",
        crate::world::HeadAfter::Kept,
    );
    let synced = world
        .onevcs()
        .args(["sync"])
        .current_dir(&hosted.checkout)
        .output()
        .expect("the binary runs");
    assert!(synced.status.success(), "{synced:?}");

    inhabit(world);
    let read = |args: &[&str]| {
        stdout_of(|| assert_eq!(run(args, Providers::real()), 0, "{args:?}"));
    };
    read(&["onevcs", "status", "feature/read-twice", "--json"]);
    assert!(
        world.events_of(&token, "change-merged").is_empty(),
        "the first read records no landing"
    );
    between(world);
    read(&[
        "onevcs",
        "release",
        "status",
        "feature/read-twice",
        "--json",
    ]);
    let merged = world.events_of(&token, "change-merged");
    assert_eq!(merged.len(), 1, "{merged:#?}");
    merged[0]["payload"].clone()
}

#[test]
fn a_later_read_of_a_merges_closures_replaces_what_an_earlier_read_in_the_process_heard() {
    let merged = read_twice_at_an_older_head(|world| {
        world.host_closes(1, &["acme-corp/tracker#3"]);
    });
    assert_eq!(
        merged["closes"],
        serde_json::json!(["acme-corp/tracker#3"]),
        "the latest answer, not the first read's: {merged}"
    );
}

#[test]
fn a_later_read_refused_the_closures_leaves_none_of_what_an_earlier_read_heard() {
    let merged = read_twice_at_an_older_head(|world| {
        world.refuse_closing_references("permission");
    });
    assert_eq!(
        merged["closes"],
        serde_json::json!([]),
        "neither the first read's answer nor the commit's text stands in: {merged}"
    );
}

/// `onevcs status --json` about one branch, run against these implementations and
/// read back as the object a consumer reads.
fn report(world: &World, branch: &str, hosting: &dyn Hosting) -> serde_json::Value {
    let printed = stdout_of(|| {
        assert_eq!(
            run(
                &["onevcs", "status", branch, "--json"],
                Providers { vcs: &Git, hosting },
            ),
            0,
            "the status of {branch} in {} is reported",
            world.home().display(),
        );
    });
    serde_json::from_str(&printed).unwrap_or_else(|e| panic!("status wrote JSON: {e}\n{printed}"))
}

#[test]
fn the_landing_read_refuses_session_records_it_cannot_read_rather_than_deciding_without_them() {
    // `landing_status` is the read a consumer sequences its own work behind, and what
    // it answers is *did this reach the base*. Which copies of the branch this host
    // holds is read out of the session records, and a run clone is one of them — so a
    // listing nobody got would leave the read deciding from the copies it happened to
    // find, and `no` from a partial search is what puts a paste-ready publication
    // under work the base already carries.
    let world = World::new();
    inhabit(&world);
    let (_origin, _identity) = hosted(&world, LOCAL);

    let held = open(&Git, "feature/only-in-its-clone");
    world.commit_file(
        &held.worktree,
        "held.txt",
        "held\n",
        "feat: the work nobody landed",
    );

    // The premise: the read answers while the records read.
    assert_eq!(
        onevcs::landing_status("feature/only-in-its-clone", None).expect("the landing is decided"),
        Landed::No,
    );

    let refused = world.with_unreadable_records(|| {
        onevcs::landing_status("feature/only-in-its-clone", None)
            .expect_err("a landing decided from a listing nobody got is what this refuses")
    });
    let reason = refused.to_string();
    assert!(
        reason.contains(&format!(
            "cannot list the session records in {}",
            world.sessions_dir().display()
        )),
        "the refusal names the directory it could not read: {reason}"
    );

    // And a record that will not read is refused by name, for the same reason.
    let torn = world.unreadable_record();
    let refused = onevcs::landing_status("feature/only-in-its-clone", None)
        .expect_err("a landing decided past a record it could not read is what this refuses");
    let reason = refused.to_string();
    assert!(
        reason.contains(&torn.display().to_string()),
        "the refusal names the record it could not read: {reason}"
    );

    std::fs::remove_file(&torn).expect("the journey takes its own staging back");
    assert_eq!(
        onevcs::landing_status("feature/only-in-its-clone", None).expect("the landing is decided"),
        Landed::No,
        "and the same read answers again once the records read"
    );
    onevcs::close_session(&Providers::real(), &held.token).expect("the session closes");
}

/// The identities `onevcs repos` lists: the first field of each line it does not
/// indent, which is the identity key, in the order it printed them.
///
/// Read off the command's own bytes rather than composed, because what this journey
/// compares is the library answer against the display line a consumer parses today.
fn identities_printed_by(repos: &str) -> Vec<String> {
    repos
        .lines()
        .filter(|line| !line.starts_with(char::is_whitespace) && !line.is_empty())
        .filter(|line| line.contains('\t'))
        .map(|line| line.split('\t').next().expect("a first field").to_owned())
        .collect()
}

/// What `onevcs repos` prints on this host, taken off this process's own stdout.
fn repos_listing() -> String {
    stdout_of(|| {
        assert_eq!(
            run(&["onevcs", "repos"], Providers::real()),
            0,
            "the listing succeeds"
        );
    })
}

/// A registered hosted checkout, under the origin it should normalize to.
fn registered(world: &World, name: &str, origin_url: &str) {
    let origin = world.bare_origin(name);
    let checkout = world.clone_of(&origin, name);
    assert_eq!(
        run(
            &[
                "onevcs",
                "register",
                &checkout.to_string_lossy(),
                "--origin",
                origin_url,
            ],
            Providers::real(),
        ),
        0,
        "the repository registers"
    );
}

#[test]
fn the_registered_identities_are_the_ones_the_command_lists_over_either_registry() {
    let world = World::new();
    inhabit(&world);

    // A host that has registered nothing: an empty answer, and the command's own
    // listing carries no identity line either. Empty is an answer here — the
    // refusal below is what a registry this build cannot read gives instead.
    assert_eq!(
        onevcs::registered_identities().expect("a host with no registry answers"),
        Vec::<String>::new(),
    );
    assert_eq!(
        identities_printed_by(&repos_listing()),
        Vec::<String>::new()
    );

    // Registered out of order on purpose: the promise is the command's order, which
    // is the registry document's, and registration order would pass a comparison
    // that has nothing to say.
    registered(&world, "zeta", "https://github.com/acme-corp/zeta.git");
    registered(&world, "alpha", "ssh://git@github.com/acme-corp/alpha.git");

    let listed = identities_printed_by(&repos_listing());
    assert_eq!(
        listed,
        vec![
            "github.com/acme-corp/alpha".to_owned(),
            "github.com/acme-corp/zeta".to_owned(),
        ],
        "the command lists both identities, normalized, in the registry's order"
    );
    assert_eq!(
        onevcs::registered_identities().expect("the identities"),
        listed,
        "the library answers exactly what the command prints, in its order"
    );

    // …and each of them is a key the rest of this surface takes, which is the whole
    // reason a consumer asks for the list at all.
    for identity in onevcs::registered_identities().expect("the identities") {
        onevcs::session_holders(&identity).expect("each identity resolves as a repository");
    }
}

#[test]
fn a_registry_older_than_this_build_is_migrated_by_the_library_read_as_it_is_by_the_command() {
    let world = World::new();
    inhabit(&world);
    let origin = world.bare_origin("v2");
    let checkout = world.clone_of(&origin, "v2");
    let key = std::fs::canonicalize(&origin)
        .expect("the origin exists")
        .to_string_lossy()
        .trim_end_matches(".git")
        .to_owned();
    // A document at the oldest version this build still migrates, and one identity
    // whose two inferred fields version 6 took away: unread until something reads
    // it, which here is the library rather than the command.
    crate::registry::write_registry(
        &world,
        &serde_json::json!({
            "version": 2,
            "identities": {&key: {"origin": &key, "workflow": "local"}},
            "checkouts": {"v2": {"path": checkout.to_string_lossy(), "identity": &key}},
        }),
    );

    assert_eq!(
        onevcs::registered_identities().expect("the unmigrated document reads"),
        vec![key.clone()],
        "the library read migrates the document exactly as the command does"
    );
    assert!(
        std::fs::read_to_string(world.home().join("registry.json"))
            .expect("a registry")
            .contains("\"version\": 7"),
        "and leaves it at the version this build writes"
    );

    // The same answer once the document has been migrated, and the command's own
    // listing of it agrees — over the migrated registry as over the one it was.
    let listed = identities_printed_by(&repos_listing());
    assert_eq!(listed, vec![key.clone()]);
    assert_eq!(
        onevcs::registered_identities().expect("the migrated document reads"),
        listed,
    );
}

#[test]
fn a_registry_this_build_cannot_read_refuses_the_identity_read_rather_than_answering_none() {
    let world = World::new();
    inhabit(&world);
    // Below the oldest version this build migrates: there is no shape to read it
    // into. An empty list here would be read as a host that has registered nothing,
    // which is the opposite fact.
    crate::registry::write_registry(
        &world,
        &serde_json::json!({"version": 1, "identities": {}, "checkouts": {}}),
    );
    let refused = onevcs::registered_identities()
        .expect_err("a document this build cannot read is refused, never answered empty");
    let reason = refused.to_string();
    assert!(
        reason.contains("declares version 1"),
        "the refusal names what could not be read: {reason}"
    );
    assert_eq!(
        stderr_of(|| assert_eq!(run(&["onevcs", "repos"], Providers::real()), 2)).trim(),
        format!("onevcs: {reason}"),
        "and the command refuses the same read with the same words"
    );
}

#[test]
fn the_registry_operations_answer_the_values_the_registry_commands_render() {
    let world = World::new();
    inhabit(&world);
    let origin = world.bare_origin("hosted");
    let checkout = world.clone_of(&origin, "hosted");
    configure_rules(
        &world,
        "version: 1\nrules:\n  - match: {host: github.com, owner: acme-corp}\n    \
         publication: change-open\n    approvals: none\ndefault: \
         {publication: local-direct, approvals: none}\n",
    );

    // The registration itself, as a value: what was recorded, what it publishes
    // under, and what covers its merge path.
    let url = onevcs::Url::parse("https://github.com/acme-corp/hosted.git").expect("a URL");
    let registered =
        onevcs::register_checkout(&checkout, Some(&url)).expect("the checkout registers");
    assert_eq!(registered.identity, "github.com/acme-corp/hosted");
    assert_eq!(registered.alias, "hosted");
    assert_eq!(registered.checkout, checkout);
    assert_eq!(registered.policy.publication, MergePolicy::ChangeOpen);
    assert_eq!(registered.policy.publication_from, "rule 1");
    assert_eq!(registered.policy.approvals_from, "rule 1");
    // No `pre-push` hook, and a policy that opens a change request: the host's
    // required checks are what would rule on it.
    assert_eq!(
        registered.coverage,
        onevcs::MergePathCoverage::RequiredChecks
    );

    // …and the command is a rendering of exactly that.
    let printed = stdout_of(|| {
        assert_eq!(
            run(&["onevcs", "repos", "--audit-gates"], Providers::real()),
            0
        );
    });
    assert!(
        printed.contains("publication: change-open (from rule 1)")
            && printed.contains("merge-path coverage: the host's required checks"),
        "{printed}"
    );

    // The listing, with and without the audit. Without it nothing reads the rules
    // file and no host is asked, so neither answer is invented.
    let plain =
        onevcs::repositories(&Providers::real(), onevcs::GateAudit::Skipped).expect("the listing");
    assert_eq!(plain.len(), 1);
    assert_eq!(plain[0].identity, "github.com/acme-corp/hosted");
    assert_eq!(plain[0].required_checks, None);
    assert_eq!(plain[0].checkouts.len(), 1);
    assert_eq!(plain[0].checkouts[0].alias, "hosted");
    assert_eq!(plain[0].checkouts[0].path, checkout);
    assert_eq!(plain[0].checkouts[0].audit, None);

    world.install_fake_host(&origin);
    world.host_checks(&[
        crate::world::Check {
            name: "gate",
            status: "completed",
            conclusion: Some("success"),
            required: true,
        },
        crate::world::Check {
            name: "advisory",
            status: "completed",
            conclusion: Some("failure"),
            required: false,
        },
    ]);
    let audited = onevcs::repositories(&Providers::real(), onevcs::GateAudit::Asked)
        .expect("the audited listing");
    match audited[0]
        .required_checks
        .as_ref()
        .expect("the audit asked the host")
    {
        onevcs::RequiredChecksAnswer::Answered { base, checks } => {
            assert_eq!(base, "main");
            assert!(
                checks.checks.contains("gate") && !checks.checks.contains("advisory"),
                "the required ones and only those: {:?}",
                checks.checks
            );
        }
        other => panic!("the host answered, so this is not: {other:?}"),
    }
    let audit = audited[0].checkouts[0]
        .audit
        .as_ref()
        .expect("the audit resolved the checkout");
    assert_eq!(audit.policy.publication, MergePolicy::ChangeOpen);
    assert_eq!(audit.coverage, onevcs::MergePathCoverage::RequiredChecks);

    // One repository argument, resolved: the same identity through the seam, with
    // the policy that decides how it publishes travelling with it.
    let resolved = onevcs::resolve_repository(&Providers::real(), "hosted").expect("it resolves");
    assert_eq!(resolved.identity, "github.com/acme-corp/hosted");
    assert_eq!(resolved.alias, "hosted");
    assert_eq!(resolved.publication_checkout, checkout);
    assert_eq!(resolved.policy.publication, MergePolicy::ChangeOpen);
    let printed = stdout_of(|| {
        assert_eq!(run(&["onevcs", "resolve", "hosted"], Providers::real()), 0);
    });
    let rendered: serde_json::Value = serde_json::from_str(&printed).expect("resolve prints JSON");
    assert_eq!(rendered["identity"], resolved.identity);
    assert_eq!(rendered["alias"], resolved.alias);
    assert_eq!(rendered["origin"], resolved.origin);
    assert_eq!(rendered["gate"], resolved.gate);
    assert_eq!(rendered["publication"], "change-open");
    assert_eq!(rendered["approvals"], "none");

    // How that policy was decided, which is the question asked before a publication
    // rather than deduced from one afterwards.
    let checked = onevcs::rules_check("hosted").expect("the rules resolve");
    assert_eq!(checked.identity, resolved.identity);
    assert_eq!(checked.checkout, checkout);
    assert_eq!(
        checked.matched.as_ref().map(|matched| matched.index),
        Some(1),
        "the first matching rule is what decided it"
    );
    assert_eq!(
        checked
            .matched
            .expect("a matched rule")
            .criteria
            .owner
            .as_deref(),
        Some("acme-corp")
    );
    assert_eq!(
        checked.trailer_prefix_source,
        onevcs::TrailerPrefixSource::BuiltIn
    );
    assert!(!checked.trailer_prefix.is_empty());

    // And the refusal: a repository nothing resolves is an `Err` from the operation
    // and exit code 2 from the command, in the same words.
    let refused = onevcs::resolve_repository(&Providers::real(), "nobody-registered-this")
        .expect_err("an unregistered repository is refused rather than invented");
    assert_eq!(
        stderr_of(|| assert_eq!(
            run(
                &["onevcs", "resolve", "nobody-registered-this"],
                Providers::real()
            ),
            2
        ))
        .trim(),
        format!("onevcs: {refused}"),
    );
}

#[test]
fn the_branch_operations_answer_values_where_their_commands_print_prose() {
    let fixture = crate::lifecycle::Fixture::local(&crate::lifecycle::local_direct());
    inhabit(&fixture.world);
    let checkout = fixture.checkout.clone();

    // A branch only a live session's run clone has, which is exactly what `import`
    // is for: nothing outside that clone can reach it yet.
    let session = Git
        .open_session(SessionRequest {
            placement: onevcs::Placement::Shared,
            resume_bundle: None,
            worktree_of: None,
            repo: "project".to_owned(),
            branch: Some("feature/stranded".to_owned()),
            branch_name: None,
            branch_prefix: None,
            base: None,
            execution_checkout: None,
            pool: None,
            overflow: None,
            labels: Default::default(),
            refuse_conflicts: false,
            caller_merges_base: false,
        })
        .expect("a session over the registered repository");
    fixture.world.commit_file(
        &session.worktree,
        "one.txt",
        "one\n",
        "feat: strand the work",
    );

    let imported = onevcs::import_branch(&onevcs::ImportRequest {
        repo: checkout.clone(),
        branch: "feature/stranded".to_owned(),
        from: None,
        under: None,
    })
    .expect("the branch imports");
    assert_eq!(imported.wrote, onevcs::Wrote::Created);
    assert_eq!(imported.destination, checkout);
    assert_eq!(
        fixture
            .world
            .git(&checkout, &["rev-parse", "feature/stranded"]),
        imported.tip,
        "the ref the checkout now has is the commit the value names"
    );

    // Run again, the same import writes nothing — and the command is a rendering of
    // that same value, which is how the two are held to one answer.
    let printed = stdout_of(|| {
        assert_eq!(
            run(
                &[
                    "onevcs",
                    "import",
                    "feature/stranded",
                    "--repo",
                    &checkout.to_string_lossy(),
                ],
                Providers::real(),
            ),
            0
        );
    });
    assert!(
        printed.starts_with(&format!(
            "already had feature/stranded in {}",
            checkout.display()
        )),
        "{printed}"
    );

    // The refusal: a branch nobody has is named rather than reported as imported.
    let refused = onevcs::import_branch(&onevcs::ImportRequest {
        repo: checkout.clone(),
        branch: "feature/nobody-has".to_owned(),
        from: None,
        under: None,
    })
    .expect_err("a branch nothing holds is refused");
    assert!(
        refused.to_string().contains("feature/nobody-has"),
        "{refused}"
    );

    // The fast-forward, which is one of the two verbs that answer for "here".
    std::env::set_current_dir(&checkout)
        .expect("both verbs answer for the checkout they are run in");
    let elsewhere = fixture.world.clone_of(&fixture.origin, "elsewhere");
    fixture.world.commit_file(
        &elsewhere,
        "two.txt",
        "two\n",
        "feat: somebody else's commit",
    );
    fixture.world.git(&elsewhere, &["push", "origin", "main"]);
    let moved = onevcs::sync(None).expect("the checkout fast-forwards");
    assert!(
        moved.moved(),
        "the origin moved, so the checkout did: {moved:?}"
    );
    assert_eq!(moved.branch, "main");
    assert_eq!(moved.checkout, checkout);
    assert_eq!(
        moved.after,
        fixture.world.git(&checkout, &["rev-parse", "HEAD"])
    );

    let level = onevcs::sync(None).expect("the checkout syncs again");
    assert!(!level.moved(), "nothing moved the second time: {level:?}");
    let printed = stdout_of(|| {
        assert_eq!(run(&["onevcs", "sync"], Providers::real()), 0);
    });
    assert!(
        printed.contains("was already level with origin/main"),
        "the command renders the same answer: {printed}"
    );

    // A branch name git would not accept is refused where it is handed over, rather
    // than by whichever git command met it first.
    let refused = onevcs::sync(Some("not a branch")).expect_err("a name git refuses is refused");
    assert!(
        refused.to_string().contains("not a valid branch name"),
        "{refused}"
    );

    // …and the train, which is the other: a local-direct identity's own merge path,
    // over the branch that was imported above.
    let integrated = onevcs::integrate(&onevcs::IntegrateRequest {
        branches: vec!["feature/stranded".to_owned()],
        push: onevcs::BasePush::Keep,
        term_scope: Default::default(),
    })
    .expect("the train runs");
    assert_eq!(&*integrated.base, "main");
    assert_eq!(integrated.branches.len(), 1);
    assert!(
        integrated.ending.advanced() && !integrated.ending.pushed(),
        "asked not to push, the train advances the base and stops there: {:?}",
        integrated.ending
    );
}

#[test]
fn a_sessions_stream_reads_as_lines_through_the_library_exactly_as_the_command_prints_it() {
    let world = World::new();
    inhabit(&world);
    let session = ready_to_publish(
        &world,
        LOCAL,
        "feature/streamed",
        "echo the-gate-ran\nexit 0",
    );
    onevcs::publish(
        &Providers::real(),
        &session.token,
        &PublishRequest::default(),
    )
    .expect("the publication runs");

    let mut lines = onevcs::EventLines::open(&session.token, None).expect("the session's stream");
    let read = lines.read().expect("every line of it");
    let printed = stdout_of(|| {
        assert_eq!(
            run(&["onevcs", "events", &session.token.0], Providers::real()),
            0
        );
    });
    assert_eq!(
        read.iter()
            .map(|line| format!("{}\n", line.text))
            .collect::<String>(),
        printed,
        "the library reads the file the command prints, byte for byte"
    );
    assert!(
        read.iter().all(|line| line.envelope.is_some()),
        "every line this build wrote is an envelope it can read"
    );
    assert!(
        lines.read().expect("nothing since").is_empty(),
        "reading again yields what has been appended since, which is nothing"
    );

    // With a filter it is the same file, less the events nobody asked for — and the
    // command's own filtered output is that same subset.
    let only_pushes = EventFilter {
        include: vec![EventMatcher {
            kind: Some("push".to_owned()),
            ..EventMatcher::default()
        }],
        exclude: Vec::new(),
    };
    let filtered = onevcs::EventLines::open(&session.token, Some(only_pushes.clone()))
        .expect("the stream again")
        .read()
        .expect("the events it was asked for");
    assert!(!filtered.is_empty(), "the publication pushed something");
    let spec = serde_json::to_string(&only_pushes).expect("a filter document");
    let printed = stdout_of(|| {
        assert_eq!(
            run(
                &["onevcs", "events", &session.token.0, "--filter", &spec],
                Providers::real(),
            ),
            0
        );
    });
    assert_eq!(
        filtered
            .iter()
            .map(|line| format!("{}\n", line.text))
            .collect::<String>(),
        printed,
        "a filtered read is a subset of the unfiltered one, byte for byte"
    );

    // The evidence a publication kept, read by its id: what the merge path wrote.
    let artifact = world
        .events(&session.token.0)
        .into_iter()
        .filter_map(|event| {
            event["artifacts"]
                .as_array()?
                .first()?
                .get("id")?
                .as_str()
                .map(str::to_owned)
        })
        .next()
        .expect("the publication stored at least one artifact");
    let contents =
        onevcs::read_artifact(&onevcs::ArtifactId(artifact.clone())).expect("the artifact reads");
    let printed = stdout_of(|| {
        assert_eq!(
            run(&["onevcs", "artifact", "cat", &artifact], Providers::real()),
            0
        );
    });
    assert_eq!(
        contents, printed,
        "the command prints what the library reads"
    );
    assert!(
        contents.contains("the-gate-ran"),
        "the merge path's own output is what was kept: {contents}"
    );

    // Both refusals: an id that is not one, and a session that wrote nothing.
    assert!(onevcs::read_artifact(&onevcs::ArtifactId("../escape".to_owned())).is_err());
    let refused = onevcs::EventLines::open(&SessionToken("s-nobody-opened".to_owned()), None)
        .expect_err("a session with no stream is refused rather than read as empty");
    assert!(refused.to_string().contains("s-nobody-opened"), "{refused}");
}

#[test]
fn the_status_and_sweep_reads_answer_the_values_their_commands_render() {
    let world = World::new();
    inhabit(&world);
    let session = ready_to_publish(&world, LOCAL, "feature/reported", "exit 0");

    let report =
        onevcs::work_status(&Providers::real(), &session.token.0).expect("the report is answered");
    let printed = stdout_of(|| {
        assert_eq!(
            run(&["onevcs", "status", &session.token.0], Providers::real()),
            0
        );
    });
    assert_eq!(
        report.render(),
        printed,
        "the human form is the value's own rendering"
    );
    let printed = stdout_of(|| {
        assert_eq!(
            run(
                &["onevcs", "status", &session.token.0, "--json"],
                Providers::real(),
            ),
            0
        );
    });
    assert_eq!(
        format!(
            "{}\n",
            serde_json::to_string(&report).expect("the report serializes")
        ),
        printed,
        "and `--json` is the value's own serialization, which is the versioned document"
    );

    // A reference nothing resolves is refused, by both surfaces and in one wording.
    let refused = onevcs::work_status(&Providers::real(), "s-nobody-opened")
        .expect_err("a reference nothing resolves is refused");
    assert_eq!(
        stderr_of(|| assert_eq!(
            run(&["onevcs", "status", "s-nobody-opened"], Providers::real()),
            2
        ))
        .trim(),
        format!("onevcs: {refused}"),
    );

    // The sweep, decided but not performed: its text form is the command's output.
    let report = onevcs::sweep(
        onevcs::Sweeping::Rehearse,
        std::time::Duration::from_secs(24 * 3600),
    )
    .expect("the sweep decides");
    let printed = stdout_of(|| {
        assert_eq!(run(&["onevcs", "sweep", "--dry-run"], Providers::real()), 0);
    });
    assert_eq!(format!("{report}\n"), printed);
}

#[test]
fn the_branch_keyed_publications_answer_typed_outcomes_through_the_library() {
    let world = World::new();
    inhabit(&world);
    // A finished branch no session holds: worked in a session, then closed, which is
    // what hands the branch back to the execution checkout.
    let (origin, _identity) = hosted(&world, REVIEWED);
    world.install_fake_host(&origin);
    world.install_pre_push(&world.path("hosted"), "exit 0");
    let session = worked(&world, "feature/finished");
    onevcs::close_session(&Providers::real(), &session.token).expect("the session closes");

    let checkout = world.path("hosted");
    // `recover` is refused on it, because provenance is the whole of what separates
    // the two branch-keyed verbs — and the refusal names the verb that takes it.
    let refused = onevcs::recover(
        &Providers::real(),
        &onevcs::RecoverRequest {
            repo: checkout.clone(),
            branch: "feature/finished".to_owned(),
            title: None,
            body: None,
            term_scope: Default::default(),
        },
    )
    .expect_err("a branch carrying no incomplete-step marker is not recoverable work");
    assert!(
        refused
            .to_string()
            .contains("carries no unattested incomplete provenance"),
        "{refused}"
    );

    let outcome = onevcs::publish_branch(
        &Providers::real(),
        &onevcs::BranchPublishRequest {
            repo: checkout.clone(),
            branch: "feature/finished".to_owned(),
            title: None,
            body: None,
            policy: None,
            term_scope: Default::default(),
        },
    )
    .expect("the completed branch publishes");
    assert!(
        matches!(outcome, PublishOutcome::ChangeReviewDraft(_)),
        "an identity that publishes through a change request opens one: {outcome:?}"
    );
    assert!(
        origin_tip(&world, &origin, "feature/finished").is_some(),
        "and the branch the change request was opened from is on the origin"
    );

    // …and the other half of the pairing: work a step was interrupted in the middle
    // of, committed behind an unattested incomplete-step marker. `publish-branch`
    // refuses it — publishing it would mean attesting that a green verification
    // cleared what stopped — and `recover` is the verb that writes that attestation.
    let interrupted = open(&Git, "feature/interrupted");
    std::fs::write(interrupted.worktree.join("work.txt"), "half-done\n")
        .expect("work left in the tree");
    Git.preserve(&interrupted, onevcs::Provenance::IncompleteStep)
        .expect("the interrupted work is preserved behind its marker");
    onevcs::close_session(&Providers::real(), &interrupted.token).expect("the session closes");

    let refused = onevcs::publish_branch(
        &Providers::real(),
        &onevcs::BranchPublishRequest {
            repo: checkout.clone(),
            branch: "feature/interrupted".to_owned(),
            title: None,
            body: None,
            policy: None,
            term_scope: Default::default(),
        },
    )
    .expect_err("completed work is what publish-branch takes");
    assert!(
        refused.to_string().contains("incomplete provenance"),
        "{refused}"
    );

    // …and the report says so of it before the recovery, which is what makes the
    // assertion after it mean anything.
    assert!(
        onevcs::recoverable(&Scope::All)
            .expect("the report")
            .iter()
            .any(|row| row.branch.branch == "feature/interrupted"
                && row.branch.provenance == onevcs::Provenance::IncompleteStep),
        "the branch is interrupted work until something attests it"
    );

    let outcome = onevcs::recover(
        &Providers::real(),
        &onevcs::RecoverRequest {
            repo: checkout,
            branch: "feature/interrupted".to_owned(),
            title: Some(subject("feat: land the interrupted work")),
            body: None,
            term_scope: Default::default(),
        },
    )
    .expect("the interrupted branch recovers");
    assert!(
        matches!(outcome, PublishOutcome::ChangeReviewDraft(_)),
        "recovery publishes under the identity's own policy: {outcome:?}"
    );
    assert!(
        origin_tip(&world, &origin, "feature/interrupted").is_some(),
        "the recovered branch is on the origin, under the change request it opened"
    );
}

#[test]
fn a_stream_read_as_lines_hands_on_what_a_read_as_values_refuses() {
    // The two readers of one file, over the lines that separate them. `EventStream`
    // is a reader of *values*, so a line that is not one is a gap it must announce;
    // `EventLines` is a reader of the file, and the line it cannot parse is the line
    // an operator most needs to see — which is why `onevcs events` prints it.
    let world = World::new();
    inhabit(&world);
    let (_origin, identity) = hosted(&world, REVIEWED);
    let vcs = knowing(&identity);
    let mine = open(&vcs, "feature/mine");
    let theirs = open(&vcs, "feature/theirs");
    let stream_of = |token: &SessionToken| {
        world
            .home()
            .join("streams")
            .join(format!("{}.ndjson", token.0))
    };

    // llmlint: ignore-block[tests_mirror_real_usage] the file *is* the input under test,
    // exactly as in the two journeys above: no interface of this crate can write a line
    // that is not an envelope, or one session's envelope into another's file — a `Stream`
    // is opened by the token it writes under and only ever appends whole envelopes. What
    // a torn write or a damaged disk leaves can only be put there directly, and that it
    // is unreachable through the API is why the readers check the file at all.
    let intruder = std::fs::read_to_string(stream_of(&theirs.token)).expect("their stream");
    let mut mixed = std::fs::read_to_string(stream_of(&mine.token)).expect("my stream");
    mixed.push_str("{\"v\": 1}\n");
    mixed.push_str(&intruder);
    std::fs::write(stream_of(&mine.token), &mixed).expect("a stream carrying both");
    // llmlint: ignore-end[tests_mirror_real_usage]

    let read = onevcs::EventLines::open(&mine.token, None)
        .expect("the stream")
        .read()
        .expect("a reader of the file refuses none of it");
    assert_eq!(
        read.iter()
            .map(|line| format!("{}\n", line.text))
            .collect::<String>(),
        mixed,
        "every line of the file comes back as its writer left it"
    );
    assert_eq!(
        read.iter()
            .map(|line| line.envelope.is_some())
            .collect::<Vec<_>>(),
        vec![true, false, false],
        "the envelope is offered for this session's own line, and for neither the line \
         that is not one nor the line belonging to another session"
    );
    // …and the command prints exactly that, which is the whole reason the reader
    // tolerates them.
    assert_eq!(
        stdout_of(|| assert_eq!(
            run(&["onevcs", "events", &mine.token.0], Providers::real()),
            0
        )),
        mixed,
    );

    // Given a filter it is the stricter of the two, because an event has to be read
    // to be judged: both lines are refused where they are read, naming the line.
    let everything = EventFilter {
        include: Vec::new(),
        exclude: Vec::new(),
    };
    let refused = onevcs::EventLines::open(&mine.token, Some(everything))
        .expect("the stream")
        .read()
        .expect_err("a filter cannot judge a line it cannot read");
    assert!(refused.to_string().contains("line 2"), "{refused}");

    // The same line, read as a value: refused whether or not anything is filtering.
    let refused = EventStream::open(&mine.token)
        .expect("the stream")
        .read()
        .expect_err("a reader of values refuses a line that is not one");
    assert!(refused.to_string().contains("line 2"), "{refused}");
}

#[test]
fn the_gate_audit_answers_an_unhosted_identity_and_a_host_it_could_not_read() {
    // Three answers, and none of them is another: a consumer that reads "nothing
    // required" stops waiting on a check, and one that reads "unreadable" or "no host
    // answers for this" knows it has not been told.
    let world = World::new();
    inhabit(&world);
    let hosted_origin = world.bare_origin("hosted");
    let hosted_checkout = world.clone_of(&hosted_origin, "hosted");
    let url = onevcs::Url::parse("https://github.com/acme-corp/hosted.git").expect("a URL");
    onevcs::register_checkout(&hosted_checkout, Some(&url)).expect("the checkout registers");

    // No program answers as `gh` on this host yet, so the host cannot be read — which
    // is an answer that says so, never an empty list of required checks.
    let audited = onevcs::repositories(&Providers::real(), onevcs::GateAudit::Asked)
        .expect("the audited listing");
    let reason = match audited[0]
        .required_checks
        .as_ref()
        .expect("the audit asked")
    {
        onevcs::RequiredChecksAnswer::Unreadable { reason } => reason.clone(),
        other => panic!("a host that could not be read is not: {other:?}"),
    };
    let printed = stdout_of(|| {
        assert_eq!(
            run(&["onevcs", "repos", "--audit-gates"], Providers::real()),
            0
        );
    });
    assert!(
        printed.contains(&format!("  required checks: unreadable — {reason}\n")),
        "the command renders that answer as the refusal it is: {printed}"
    );

    // An identity with no host at all is a different answer again: nothing was asked,
    // because there is nobody to ask.
    let local_origin = world.bare_origin("unhosted");
    let local_checkout = world.clone_of(&local_origin, "unhosted");
    onevcs::register_checkout(&local_checkout, None).expect("the local checkout registers");
    let audited = onevcs::repositories(&Providers::real(), onevcs::GateAudit::Asked)
        .expect("the audited listing");
    let unhosted = audited
        .iter()
        .find(|repository| repository.identity.contains("unhosted"))
        .expect("the local identity is listed");
    assert_eq!(
        unhosted.required_checks,
        Some(onevcs::RequiredChecksAnswer::NotHosted)
    );
    let printed = stdout_of(|| {
        assert_eq!(
            run(&["onevcs", "repos", "--audit-gates"], Providers::real()),
            0
        );
    });
    assert!(
        printed.contains(&format!(
            "  required checks: none: {:?} is not a github.com repository, so no host answers \
             for it\n",
            unhosted.identity
        )),
        "{printed}"
    );
}

#[test]
fn the_release_read_the_engine_links_answers_a_retired_squash_landing_as_the_command_does() {
    // The engine decides a `published` hold through `release_status`, so a landing the
    // command line can answer after its branch retired is one this has to answer too —
    // by the change request's URL, and by the squash commit it landed as.
    let (hosted, url, landed) = crate::releases::retired_landing();
    inhabit(&hosted.world);
    let command = |reference: &str, target: &str| -> onevcs::ReleaseStatus {
        let output = hosted
            .world
            .onevcs()
            .args(["release", "status", reference, "--target", target, "--json"])
            .output()
            .expect("the binary runs");
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice(&output.stdout).expect("a release status")
    };
    let crate_target = TargetName::try_from("crate".to_owned()).expect("a target name");
    let wheel = TargetName::try_from("wheel".to_owned()).expect("a target name");
    for reference in [url.as_str(), landed.as_str()] {
        let answered = onevcs::release_status(reference, Some(&crate_target))
            .expect("the retired landing resolves");
        assert!(
            matches!(answered, onevcs::ReleaseStatus::NotReleased { .. }),
            "{answered:?}"
        );
        assert_eq!(answered, command(reference, "crate"));
        let answered =
            onevcs::release_status(reference, Some(&wheel)).expect("the retired landing resolves");
        assert!(
            matches!(answered, onevcs::ReleaseStatus::NotAnswered { .. }),
            "{answered:?}"
        );
        assert_eq!(answered, command(reference, "wheel"));
    }

    // The acknowledgement the library records is the one the command then reads.
    std::env::set_var("ONEVCS_ACTOR", "operator");
    let acknowledged = onevcs::acknowledge_release(&url, &wheel, "2.0.0", false)
        .expect("the retired landing takes an acknowledgement");
    assert_eq!(acknowledged.landing_commit, landed);
    let answered = onevcs::release_status(&url, Some(&wheel)).expect("it resolves");
    assert!(
        matches!(
            &answered,
            onevcs::ReleaseStatus::Released { version, .. } if version == "2.0.0"
        ),
        "{answered:?}"
    );
    assert_eq!(answered, command(&url, "wheel"));
}

#[test]
fn the_boundary_operations_answer_what_the_boundary_commands_print() {
    use onevcs::boundary::{
        derive_terms, Evidence, InspectRequest, PublicNames, Surface, TermMatcher, TermSource,
    };
    use onevcs::{BoundaryInput, BoundaryVerdict, TermMode, TermRule, TermScope, Visibility};

    let host = crate::boundary::Boundary::new(LOCAL);
    let checkout = host.private(
        "hiddenco/quietharbor",
        &[("Cargo.toml", "[package]\nname = \"quietharbor-core\"\n")],
    );
    inhabit(&host.world);

    // What one repository contributes: nothing for a public one, its terms for a
    // private one — refreshed and recorded as `inspect` refreshes it.
    let public = onevcs::repository_boundary("openwidget").expect("the public repository");
    assert_eq!(public.visibility, Visibility::Public);
    assert!(public.terms.is_empty());
    let private = onevcs::repository_boundary("github.com/hiddenco/quietharbor")
        .expect("the private repository");
    assert_eq!(private.visibility, Visibility::Private);
    for (term, mode) in [
        ("hiddenco/quietharbor", TermMode::Substring),
        ("quietharbor", TermMode::WholeWord),
        ("quietharbor-core", TermMode::WholeWord),
        ("hiddenco", TermMode::WholeWord),
    ] {
        assert!(
            private.terms.contains(&TermRule {
                term: term.to_owned(),
                mode,
                case_sensitive: false,
            }),
            "{term}: {:?}",
            private.terms
        );
    }
    assert_eq!(
        onevcs::inspect_repository(&InspectRequest {
            repository: "openwidget".to_owned(),
        })
        .expect("inspected")
        .visibility,
        Visibility::Public
    );

    // The verdict, and the private detail only its caller holds.
    let mut evidence = Vec::new();
    let verdict = onevcs::check_public_output_with_evidence(
        BoundaryInput {
            destination: Visibility::Public,
            text: vec![
                "a generic line".to_owned(),
                "uses quietharbor-core".to_owned(),
            ],
            paths: Vec::new(),
            metadata: Vec::new(),
            scope: TermScope::Registry,
        },
        &mut evidence,
    )
    .expect("checked");
    assert_eq!(
        verdict,
        BoundaryVerdict::Refuse {
            surface: Surface::Text
        }
    );
    assert!(evidence.iter().all(|found| matches!(
        found,
        Evidence::Term { surface: Surface::Text, at, identity, .. }
            if at == "1" && identity == "github.com/hiddenco/quietharbor"
    )));
    assert_eq!(
        onevcs::check_public_output(BoundaryInput {
            destination: Visibility::Unknown,
            text: vec!["uses quietharbor-core".to_owned()],
            paths: Vec::new(),
            metadata: Vec::new(),
            scope: TermScope::Registry,
        })
        .expect("checked"),
        BoundaryVerdict::Pass,
        "an unknown destination is private"
    );

    // A reader of a repository this host never registered derives and matches through
    // the same code the check runs — which is what the exposure audit does.
    let source = TermSource::from_committed(&checkout, "github.com/hiddenco/quietharbor")
        .expect("the committed tree reads");
    assert!(source.packages.contains("quietharbor-core"));
    let rules = derive_terms(&[source], &PublicNames::default()).expect("derived");
    let matcher = TermMatcher::new(rules).expect("compiled");
    assert!(!matcher
        .find("git@github.com:hiddenco/quietharbor.git")
        .is_empty());
    assert!(matcher.find("quietharborage").is_empty());
    assert!(TermSource::from_committed(&host.world.path("nowhere"), "github.com/a/b").is_err());

    // The matcher on its own: an owner-name-only rule is the qualified name standing
    // alone, `.git` after it included, and an empty rule matches nothing.
    let narrowed = TermMatcher::new(vec![
        TermRule {
            term: "hiddenco/docs".to_owned(),
            mode: TermMode::OwnerNameOnly,
            case_sensitive: false,
        },
        TermRule {
            term: String::new(),
            mode: TermMode::Substring,
            case_sensitive: false,
        },
    ])
    .expect("compiled");
    assert_eq!(narrowed.rules().len(), 2);
    for (text, found) in [
        ("hiddenco/docs", true),
        ("git@github.com:hiddenco/docs.git", true),
        ("(hiddenco/docs)", true),
        ("hiddenco/docs.", true),
        ("hiddenco/docsite", false),
        ("hiddenco/docs.site", false),
        ("hiddenco/docs.gitx", false),
        ("xhiddenco/docs", false),
    ] {
        assert_eq!(!narrowed.find(text).is_empty(), found, "{text}");
    }

    // A declaration this build refuses is an error from the derivation, and from the
    // repository's own boundary.
    let mut refused = TermSource::from_committed(&checkout, "github.com/hiddenco/quietharbor")
        .expect("the committed tree reads");
    refused.declaration = Some(onevcs::boundary::PrivateTerms {
        schema_version: 1,
        terms: vec![String::new()],
        exceptions: Vec::new(),
        replacements: Vec::new(),
        phrases: Vec::new(),
    });
    assert!(derive_terms(&[refused], &PublicNames::default()).is_err());
    host.private(
        "otherhold/meadowlark",
        &[("private-terms.toml", "schema_version = 1\nterms = [\"\"]\n")],
    );
    assert!(onevcs::repository_boundary("github.com/otherhold/meadowlark").is_err());
}

#[test]
fn a_consumer_assembles_a_stack_base_over_the_testing_hosts_and_opens_nothing_on_them() {
    // What a consumer of `onevcs-testing` has: its hosts, handed to the library
    // operation, over a real on-disk origin — the repository side of a stack base is
    // git's own, as `preserve`'s is, so nothing about it is supplied.
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, REVIEWED);
    let elsewhere = world.clone_of(&origin, "elsewhere");
    let mut heads = Vec::new();
    for (branch, file) in [("feature/a", "a.txt"), ("feature/c", "c.txt")] {
        world.git(&elsewhere, &["checkout", "-q", "-B", branch, "origin/main"]);
        world.commit_file(&elsewhere, file, "work\n", &format!("feat: {branch}"));
        world.git(&elsewhere, &["push", "-q", "origin", branch]);
        heads.push(world.git(&elsewhere, &["rev-parse", "HEAD"]));
    }
    let vcs = MemoryVcs::new();
    let host = MemoryHost::new();
    let providers = Providers {
        vcs: &vcs,
        hosting: &host,
    };
    let request = onevcs::StackBaseRequest {
        repo: "hosted".to_owned(),
        branch: "stack-base/plan/node".to_owned(),
        root: "main".to_owned(),
        parents: vec!["feature/a".to_owned(), "feature/c".to_owned()],
        labels: std::collections::BTreeMap::from([("run".to_owned(), "r1".to_owned())]),
    };

    let created = onevcs::assemble_stack_base(&providers, &request).expect("it assembles");
    assert_eq!(created.outcome, onevcs::StackBaseOutcome::Created);
    assert_eq!(
        created
            .parents
            .iter()
            .map(|parent| (parent.branch.as_str(), parent.head.0.as_str()))
            .collect::<Vec<_>>(),
        vec![
            ("feature/a", heads[0].as_str()),
            ("feature/c", heads[1].as_str())
        ]
    );
    assert_eq!(
        world.git(&origin, &["rev-parse", "refs/heads/stack-base/plan/node"]),
        created.head.0,
        "the origin carries what the answer names"
    );
    let unchanged = onevcs::assemble_stack_base(&providers, &request).expect("it answers");
    assert_eq!(unchanged.outcome, onevcs::StackBaseOutcome::Unchanged);
    assert_eq!(unchanged.head, created.head);

    // Neither host was asked to open anything, and the repository side it was handed
    // was not asked for a session: the one the assembly worked in is this host's own.
    assert!(
        host.state().changes.is_empty(),
        "{:?}",
        host.state().changes
    );
    assert!(vcs.state().sessions.is_empty());

    // …and a request the operation refuses is an error a caller can match on.
    let refused = onevcs::assemble_stack_base(
        &providers,
        &onevcs::StackBaseRequest {
            parents: vec!["feature/a".to_owned()],
            ..request
        },
    )
    .expect_err("one parent is no stack base");
    assert!(
        matches!(refused, onevcs::Error::Invalid { .. }),
        "{refused}"
    );
}

/// A host that answers exactly as the in-memory host behind it does, except that the
/// first time this one invocation reads its change request's checks, it waits there
/// until the journey lets it go.
///
/// Nothing is stood in for: every answer is the in-memory host's own. What is added is
/// a place to hold one publication mid-flight, because "two publications of one branch
/// are running at once" is a state no answer can make — and each invocation is handed
/// its own, so the journey decides which of them finishes first.
#[derive(Debug)]
struct Parked<'a> {
    behind: &'a MemoryHost,
    gate: std::sync::Arc<Gate>,
}

/// The two halves of one parked read: that it has been reached, and that it may go.
#[derive(Debug, Default)]
struct Gate {
    reached: std::sync::atomic::AtomicBool,
    released: std::sync::atomic::AtomicBool,
}

impl Gate {
    /// Wait until `flag` is set, failing the journey rather than hanging it.
    fn wait(flag: &std::sync::atomic::AtomicBool, what: &str) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !flag.load(std::sync::atomic::Ordering::Acquire) {
            assert!(
                std::time::Instant::now() < deadline,
                "{what} never happened"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// Wait until the publication behind this gate is parked at its checks, which is
    /// after it took its lease.
    fn reached(&self) {
        Self::wait(&self.reached, "the publication reaching its checks");
    }

    /// Let the parked publication read its checks and go on.
    fn release(&self) {
        self.released
            .store(true, std::sync::atomic::Ordering::Release);
    }
}

/// Lets every gate it names go when it is dropped, so a journey that fails while a
/// publication is parked ends rather than waiting out that publication's bound.
struct Releasing<'a>(Vec<&'a Gate>);

impl Drop for Releasing<'_> {
    fn drop(&mut self) {
        for gate in &self.0 {
            gate.release();
        }
    }
}

impl<'a> Parked<'a> {
    fn over(behind: &'a MemoryHost) -> Self {
        Parked {
            behind,
            gate: std::sync::Arc::default(),
        }
    }
}

impl Hosting for Parked<'_> {
    fn for_repo(&self, slug: &str) -> onevcs::Result<Box<dyn RemoteHost>> {
        Ok(Box::new(ParkedHost {
            behind: self.behind.for_repo(slug)?,
            gate: std::sync::Arc::clone(&self.gate),
        }))
    }
}

struct ParkedHost {
    behind: Box<dyn RemoteHost>,
    gate: std::sync::Arc<Gate>,
}

impl RemoteHost for ParkedHost {
    fn authenticated_user(&self) -> onevcs::Result<String> {
        self.behind.authenticated_user()
    }

    fn open_change(&self, req: onevcs::ChangeSpec) -> onevcs::Result<ChangeRequest> {
        self.behind.open_change(req)
    }

    fn find_changes(&self, head: &str, base: &str) -> onevcs::Result<Vec<ChangeRequest>> {
        self.behind.find_changes(head, base)
    }

    fn change_checks(&self, cr: &ChangeRequest) -> onevcs::Result<onevcs::ChangeChecks> {
        if !self
            .gate
            .reached
            .swap(true, std::sync::atomic::Ordering::AcqRel)
        {
            Gate::wait(&self.gate.released, "the journey releasing the publication");
        }
        self.behind.change_checks(cr)
    }

    fn check_log(&self, cr: &ChangeRequest, check: &Check) -> onevcs::Result<onevcs::ArtifactId> {
        self.behind.check_log(cr, check)
    }

    fn merge(&self, cr: &ChangeRequest, policy: MergePolicy) -> onevcs::Result<MergeOutcome> {
        self.behind.merge(cr, policy)
    }

    fn merged_at(&self, cr: &ChangeRequest) -> onevcs::Result<Option<onevcs::Sha>> {
        self.behind.merged_at(cr)
    }

    fn merged_head(&self, cr: &ChangeRequest) -> onevcs::Result<Option<onevcs::MergedChange>> {
        self.behind.merged_head(cr)
    }

    fn merge_time(&self, cr: &ChangeRequest) -> onevcs::Result<Option<String>> {
        self.behind.merge_time(cr)
    }

    fn mergeability(&self, cr: &ChangeRequest) -> onevcs::Result<onevcs::Mergeability> {
        self.behind.mergeability(cr)
    }

    fn ready_for_review(&self, cr: &ChangeRequest) -> onevcs::Result<()> {
        self.behind.ready_for_review(cr)
    }

    fn is_draft(&self, cr: &ChangeRequest) -> onevcs::Result<bool> {
        self.behind.is_draft(cr)
    }

    fn required_checks_on(&self, base: &str) -> onevcs::Result<onevcs::RequiredChecks> {
        self.behind.required_checks_on(base)
    }

    fn requires_up_to_date(&self, base: &str) -> onevcs::Result<bool> {
        self.behind.requires_up_to_date(base)
    }

    fn allows_auto_merge(&self) -> onevcs::Result<bool> {
        self.behind.allows_auto_merge()
    }

    fn visibility(&self) -> onevcs::Result<onevcs::Visibility> {
        self.behind.visibility()
    }

    fn head_activity(&self, cr: &ChangeRequest) -> onevcs::Result<onevcs::HeadActivity> {
        self.behind.head_activity(cr)
    }
}

const RESUMED: &str = "feature/resumed-twice";

/// A finished branch of a hosted identity that was published once — verified by its
/// hook, its change request opened — and stopped on a red required check, which is the
/// state a resume re-enters. Hands back the host to resume it on, seeded with what the
/// first publication left there.
///
/// `change-open`, because it asks for no merge and so takes no turn in the identity's
/// merge queue: two resumes of it both reach their checks, rather than the second
/// waiting its turn behind the first.
fn verified_and_red(world: &World) -> MemoryHost {
    let (_origin, _identity) = hosted(world, OPEN);
    world.install_pre_push(&world.path("hosted"), "exit 0");
    let session = worked(world, RESUMED);
    onevcs::close_session(&Providers::real(), &session.token).expect("the session closes");

    let red = vec![Check {
        name: "gate".to_owned(),
        status: "completed".to_owned(),
        conclusion: Some("failure".to_owned()),
        required: true,
        head: None,
        url: None,
        started_at: None,
        completed_at: None,
    }];
    let host = MemoryHost::seeded(HostState {
        authenticated_user: "tester".to_owned(),
        checks: [(ChangeId("1".to_owned()), red)].into_iter().collect(),
        ..HostState::default()
    });
    stopped_on_its_red_check(publish_resumed(&host), "the first publication");
    // The in-memory host never saw the push, so the change request's head is the one
    // thing the journey says: the commit the publication pushed and verified.
    let mut state = host.state();
    state.changes[0].head_sha = onevcs::Sha(world.git(
        &world.path("hosted"),
        &["rev-parse", &format!("refs/heads/{RESUMED}")],
    ));
    MemoryHost::seeded(state)
}

/// Publish the branch by name, as `onevcs publish-branch` does, on `hosting`.
fn publish_resumed(hosting: &dyn Hosting) -> onevcs::Result<PublishOutcome> {
    onevcs::publish_branch(
        &Providers { vcs: &Git, hosting },
        &onevcs::BranchPublishRequest {
            repo: std::path::PathBuf::from("hosted"),
            branch: RESUMED.to_owned(),
            title: None,
            body: None,
            policy: None,
            term_scope: Default::default(),
        },
    )
}

/// Hold a publication to having ended on its red required check, which keeps the
/// boundary a later resume re-enters.
fn stopped_on_its_red_check(ended: onevcs::Result<PublishOutcome>, which: &str) {
    assert!(
        matches!(ended, Err(onevcs::Error::ChecksFailed { .. })),
        "{which} stops on its red check: {ended:?}"
    );
}

/// What the inventory says holds the branch, where anything does. This branch was
/// pushed, so it has a row only while something holds it, and no row says nothing does.
fn held(branch: &str) -> Option<onevcs::HeldBy> {
    let rows = onevcs::recoverable(&Scope::All).expect("the inventory reads");
    rows.iter()
        .find(|row| row.branch.branch == branch)
        .and_then(|row| row.held_by.clone())
}

/// Hold `branch` to being held by a running publication.
fn held_by_a_publication(branch: &str, when: &str) {
    let holder = held(branch).unwrap_or_else(|| panic!("{when}, the branch reads as unheld"));
    assert_eq!(
        holder.holding,
        Holding::PublicationRunning,
        "{when}: {holder:?}"
    );
    assert!(holder.token.is_none(), "{when}: {holder:?}");
}

#[test]
fn two_overlapping_resumes_of_one_branch_each_hold_it_until_the_last_one_ends() {
    let world = World::new();
    inhabit(&world);
    let host = verified_and_red(&world);
    assert!(
        held(RESUMED).is_none(),
        "nothing holds it between publications"
    );

    let first = Parked::over(&host);
    let second = Parked::over(&host);
    std::thread::scope(|scope| {
        let _released = Releasing(vec![&first.gate, &second.gate]);
        // Two resumes of the one verified branch, from the one checkout that keeps it:
        // both hold the same shared lease, and neither has finished.
        let running_first = scope.spawn(|| publish_resumed(&first));
        first.gate.reached();
        let running_second = scope.spawn(|| publish_resumed(&second));
        second.gate.reached();
        held_by_a_publication(RESUMED, "while both resumes run");

        // The first one ends — on its red check, as a resume does — and the second is
        // still working on the branch, so the branch is still held, by it.
        first.gate.release();
        stopped_on_its_red_check(
            running_first.join().expect("the first resume ends"),
            "the first resume",
        );
        held_by_a_publication(
            RESUMED,
            "after the first resume ended and the second had not",
        );

        second.gate.release();
        stopped_on_its_red_check(
            running_second.join().expect("the second resume ends"),
            "the second resume",
        );
    });
    assert!(
        held(RESUMED).is_none(),
        "once the last resume has ended nothing holds the branch"
    );
}

/// The records under the state root that say a publication of a branch is running.
fn publication_records(world: &World) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(world.home().join("publishing"))
        .expect("a publication recorded itself")
        .flat_map(|branch| std::fs::read_dir(branch.expect("a branch's records").path()))
        .flatten()
        .map(|entry| entry.expect("a record").path())
        .collect()
}

#[test]
fn a_holder_record_an_earlier_build_named_by_its_lease_alone_still_holds_the_branch() {
    let world = World::new();
    inhabit(&world);
    let host = verified_and_red(&world);

    let running = Parked::over(&host);
    std::thread::scope(|scope| {
        let _released = Releasing(vec![&running.gate]);
        let resume = scope.spawn(|| publish_resumed(&running));
        running.gate.reached();

        let records = publication_records(&world);
        assert_eq!(records.len(), 1, "one holder, one record: {records:?}");
        let name = records[0]
            .file_name()
            .expect("a record has a name")
            .to_string_lossy()
            .into_owned();
        let parts: Vec<&str> = name.split('.').collect();
        assert_eq!(
            parts.len(),
            3,
            "named by the lease's digest and then this invocation's own name: {name}"
        );

        // llmlint: ignore-block[tests_mirror_real_usage] the premise is a record an
        // earlier onevcs wrote — named by its lease's digest alone — for a publication
        // still running on this host, and this build writes no such name. The running
        // publication's own record is given that name, under the state root, which is
        // exactly what that build would have left for this lease; the real inventory
        // then meets it.
        let earlier = records[0].with_file_name(format!("{}.json", parts[0]));
        std::fs::rename(&records[0], &earlier).expect("name the record as a build before");
        // llmlint: ignore-end[tests_mirror_real_usage]
        held_by_a_publication(RESUMED, "with the holder recorded under the earlier name");

        running.gate.release();
        stopped_on_its_red_check(resume.join().expect("the resume ends"), "the resume");
    });
    // Its holder has ended, so the lease is free, and a record whose lease is free is
    // one nobody is behind — whatever it is named.
    assert!(held(RESUMED).is_none(), "nothing holds the branch now");
}

/// One branch of every landing the read answers with — landed by a recorded landing
/// and by a trailer, landed in part, not landed, and undecidable — registered under one
/// identity, and the spelling of that identity's repository a caller passes.
fn every_landing(fixture: &crate::lifecycle::Fixture) -> (Vec<&'static str>, String) {
    let branches = crate::cost::tiered(fixture).into_keys().collect();
    (branches, fixture.checkout.to_string_lossy().into_owned())
}

/// A landing as the JSON consumers read it: its state, and the tier that decided it.
fn state_and_tier(landed: &Landed) -> (String, Option<String>) {
    let value = serde_json::to_value(landed).expect("a landing serializes");
    (
        value["state"].as_str().expect("a state").to_owned(),
        value["evidence"]["tier"].as_str().map(str::to_owned),
    )
}

/// Every answer of one read of several, held to the read of each alone; the answers
/// that were landings, by state and tier.
fn held_to_each_alone(references: &[&str], repo: &str) -> BTreeSet<(String, Option<String>)> {
    let together = onevcs::landing_statuses(references, repo).expect("the repository resolves");
    assert_eq!(together.len(), references.len(), "one answer per reference");
    let mut seen = BTreeSet::new();
    for (reference, answer) in references.iter().zip(&together) {
        let alone = onevcs::landing_status(reference, Some(repo));
        match (answer, &alone) {
            (Ok(together), Ok(alone)) => {
                assert_eq!(
                    together, alone,
                    "{reference} is answered as its own read answers it"
                );
                seen.insert(state_and_tier(together));
            }
            (Err(together), Err(alone)) => assert_eq!(
                together.to_string(),
                alone.to_string(),
                "{reference} is refused as its own read refuses it"
            ),
            _ => panic!("{reference} under {repo}: read together {answer:?}, alone {alone:?}"),
        }
    }
    seen
}

#[test]
fn several_landings_read_together_answer_each_as_its_own_read_does() {
    // onepipeline re-reads the landing of every unlanded node on each render, so the
    // read of several is what a view acts on — and it must say, for each one, exactly
    // what the read of that one alone says. The fixture is real: real sessions, real
    // publications, a squash made on the host and the base moved under all of it.
    let fixture = crate::lifecycle::Fixture::local(&crate::lifecycle::local_direct());
    let (mut references, repo) = every_landing(&fixture);

    // Work a session still holds, so the other spellings of a reference are asked too:
    // its token, and the commit it is at.
    let (token, worktree) = fixture.open(&["--branch", "feature/held"]);
    fixture
        .world
        .commit_file(&worktree, "held.txt", "held\n", "feat: work still held");
    let commit = fixture
        .world
        .git(&worktree, &["rev-parse", "HEAD"])
        .trim()
        .to_owned();

    // A second registered repository with work of its own: named under the first, it
    // is refused — as that reference's answer, not the call's.
    let other = fixture.world.bare_origin("other");
    let elsewhere = fixture.world.clone_of(&other, "other");
    fixture
        .world
        .onevcs()
        .args(["register", &elsewhere.to_string_lossy()])
        .assert()
        .success();
    fixture
        .world
        .git(&elsewhere, &["checkout", "-q", "-b", "feature/elsewhere"]);
    fixture
        .world
        .commit_file(&elsewhere, "elsewhere.txt", "e\n", "feat: other work");
    fixture.world.git(&elsewhere, &["checkout", "-q", "main"]);

    references.extend([
        token.as_str(),
        commit.as_str(),
        // A change request's URL nothing here opened, and a branch nothing cut.
        "https://github.com/acme-corp/project/pull/42",
        "feature/nobody-cut-this",
        "feature/elsewhere",
    ]);
    inhabit(&fixture.world);

    // Every spelling of the repository the single read takes: its checkout, and the
    // alias it was registered under.
    let mut seen = BTreeSet::new();
    for repo in [repo.as_str(), "project"] {
        seen.extend(held_to_each_alone(&references, repo));
    }
    // The comparison is only as strong as the answers it covered.
    for wanted in [
        ("yes", Some("recorded-landing")),
        ("yes", Some("trailer")),
        ("in-part", Some("recorded-landing")),
        ("no", None),
        ("unknown", None),
    ] {
        let wanted = (wanted.0.to_owned(), wanted.1.map(str::to_owned));
        assert!(seen.contains(&wanted), "{wanted:?} is among {seen:?}");
    }
    let together = onevcs::landing_statuses(&references, &repo).expect("the repository resolves");
    let answer = |reference: &str| {
        &together[references
            .iter()
            .position(|named| *named == reference)
            .expect("asked about")]
    };
    for spelling in [token.as_str(), commit.as_str()] {
        assert_eq!(
            answer(spelling).as_ref().ok(),
            Some(&Landed::No),
            "{spelling}"
        );
    }
    for refused in ["feature/nobody-cut-this", "feature/elsewhere"] {
        assert!(answer(refused).is_err(), "{refused}: {:?}", answer(refused));
    }
    // …and the other repository answers for its own work.
    assert_eq!(
        onevcs::landing_statuses(&["feature/elsewhere"], "other").expect("it resolves")[0]
            .as_ref()
            .ok(),
        Some(&Landed::No)
    );
}

#[test]
fn several_landings_read_together_are_refused_as_each_read_alone_is() {
    // The refusals, through the same state the single read meets: one every reference
    // would meet is the call's, and one a shared read meets is met again by each
    // reference rather than being remembered, or answered past, for the rest.
    let fixture = crate::lifecycle::Fixture::local(&crate::lifecycle::local_direct());
    let (mut references, repo) = every_landing(&fixture);
    references.push("feature/nobody-cut-this");
    inhabit(&fixture.world);

    // A repository nobody registered.
    let refused = onevcs::landing_statuses(&references, "nobody/registered-this")
        .expect_err("an unregistered repository is refused");
    let alone = onevcs::landing_status(references[0], Some("nobody/registered-this"))
        .expect_err("and so is one reference of it");
    assert_eq!(refused.to_string(), alone.to_string());

    // Asked about nothing, a registered repository answers nothing, and one nobody
    // registered is still refused: the repository is resolved before any reference.
    assert!(
        onevcs::landing_statuses(&[], &repo)
            .expect("a registered repository resolves")
            .is_empty(),
        "no reference, no answer"
    );
    assert_eq!(
        onevcs::landing_statuses(&[], "nobody/registered-this")
            .expect_err("an unregistered repository is refused with nothing to ask")
            .to_string(),
        alone.to_string()
    );

    // A rules file that is not one: every reference that resolves meets it, each on
    // its own read, and the one that does not resolve keeps its own refusal.
    let rules = fixture.world.home().join("rules.yml");
    let kept = std::fs::read_to_string(&rules).expect("the fixture's rules file");
    std::fs::write(&rules, "version: [\n").expect("a rules file nothing can read");
    let together = onevcs::landing_statuses(&references, &repo).expect("the repository resolves");
    let mut reasons = BTreeSet::new();
    for (reference, answer) in references.iter().zip(&together) {
        let alone = onevcs::landing_status(reference, Some(&repo))
            .expect_err("no landing is decided without the rules");
        let answer = answer.as_ref().expect_err("nor together");
        assert_eq!(answer.to_string(), alone.to_string(), "{reference}");
        reasons.insert(answer.to_string());
    }
    assert_eq!(
        reasons.len(),
        2,
        "the rules file's refusal for the references that resolve, and its own for the \
         one that does not: {reasons:?}"
    );
    std::fs::write(&rules, kept).expect("the rules file put back");
    held_to_each_alone(&references, &repo);

    // A registry that is not one: the call's refusal, as it is each reference's.
    let registry = fixture.world.home().join("registry.json");
    std::fs::write(&registry, "not json").expect("a registry nothing can read");
    let refused = onevcs::landing_statuses(&references, &repo).expect_err("refused");
    let alone = onevcs::landing_status(references[0], Some(&repo)).expect_err("refused");
    assert_eq!(refused.to_string(), alone.to_string());
}

#[cfg(target_os = "linux")]
#[test]
fn several_landings_read_together_load_the_store_and_resolve_the_repository_once() {
    // What the read of several removes is the repetition, counted where it lands: the
    // kernel's record of every open of the registry and the rules file and every listing
    // of the event streams and the session records, and the real git's record of each
    // time the repository's base and object store were resolved. Read one at a time,
    // each grows with the number of references; read together, it is what one costs.
    let fixture = crate::lifecycle::Fixture::local(&crate::lifecycle::local_direct());
    let (references, repo) = every_landing(&fixture);
    let counting = crate::cost::Counting::installed(&fixture.world);
    inhabit(&fixture.world);
    counting.inhabit();
    let home = fixture.world.home();

    // The work a read does once per repository, whatever it is asked about — and one
    // read the decision also makes per reference (the session records, listed again to
    // find which session holds a branch), so that one is reported whole and compared by
    // what readings differ by. The repository's base and object store are resolved in
    // process on every read, so what is held of them is that none starts git.
    let measure = |read: &dyn Fn()| {
        use crate::listings::Listings;
        let registry = Listings::opens_of(&home.join("registry.json"));
        let rules = Listings::opens_of(&home.join("rules.yml"));
        let streams = Listings::of(&home.join("streams"));
        let sessions = Listings::of(&home.join("sessions"));
        counting.clear();
        read();
        let calls = counting.calls();
        let asked = |args: &str| calls.iter().filter(|call| call.args == args).count();
        let resolutions = asked("symbolic-ref --short refs/remotes/origin/HEAD")
            + asked("ls-remote --symref origin HEAD")
            + asked("rev-parse --git-path objects");
        assert_eq!(
            resolutions, 0,
            "the base and the store are resolved without git"
        );
        (
            [registry.taken(), rules.taken(), streams.taken()],
            sessions.taken(),
        )
    };

    let (one, _) = measure(&|| {
        onevcs::landing_status(references[0], Some(&repo)).expect("the landing is decided");
    });
    assert_eq!(one, [1; 3], "one read loads and lists once each");
    let (apart, partly_apart) = measure(&|| {
        for reference in &references {
            onevcs::landing_status(reference, Some(&repo)).expect("the landing is decided");
        }
    });
    let n = references.len();
    assert_eq!(
        apart[..2],
        [n; 2],
        "read one at a time, the work grows with the {n} references"
    );
    // The streams directory is listed again only until its listing has settled, and the
    // index this process keeps stands for it from then on.
    assert!(
        (1..=n).contains(&apart[2]),
        "the streams were listed {} times over {n} reads",
        apart[2]
    );
    let (together, partly_together) = measure(&|| {
        for answer in onevcs::landing_statuses(&references, &repo).expect("the repository resolves")
        {
            answer.expect("the landing is decided");
        }
    });
    assert_eq!(
        together, one,
        "read together, {n} references cost what one does"
    );
    assert_eq!(
        partly_apart - partly_together,
        n - 1,
        "the session records are listed once for the whole read, not once per reference"
    );
}

/// Each branch worked in a session of its own and closed, published first where it
/// `lands`; the branches, in the order given. Linux only, like the journeys that use
/// it.
#[cfg(target_os = "linux")]
fn worked_branches(world: &World, branches: &[(&'static str, bool)]) -> Vec<&'static str> {
    let mut references = Vec::new();
    for &(branch, lands) in branches {
        let session = open(&Git, branch);
        world.commit_file(&session.worktree, "work.txt", branch, "feat: the work");
        if lands {
            onevcs::publish(
                &Providers::real(),
                &session.token,
                &PublishRequest::default(),
            )
            .expect("the publication runs");
        }
        onevcs::close_session(&Providers::real(), &session.token).expect("the session closes");
        references.push(branch);
    }
    references
}

#[cfg(target_os = "linux")]
#[test]
fn several_landings_read_together_resolve_the_repository_once() {
    // The repository a caller names is resolved by walking paths, which neither the
    // registry's opens nor `git` see, so it is counted where the walk lands: a mount of
    // this suite's own that counts each name looked up in it. The caller spells the
    // repository through a link on that mount, and the mount is the working directory,
    // which is where an identity key that is a relative path — `github.com/acme-corp/
    // hosted` — is looked for when it is resolved. So each resolution of the spelling
    // is a lookup of the link, and each resolution of the identity a lookup of
    // `github.com`.
    let world = World::new();
    inhabit(&world);
    let (origin, _) = hosted(&world, LOCAL);
    let checkout = world.path("hosted");
    let references = worked_branches(
        &world,
        &[
            ("feature/landed", true),
            ("feature/held", false),
            ("feature/other", false),
        ],
    );

    let mount = world.path("resolving");
    std::fs::create_dir_all(&mount).expect("a mount point");
    let lookups = crate::lookups::Lookups::mount(&mount, "checkout", &checkout);
    let repo = lookups.through("checkout").to_string_lossy().into_owned();
    let repo = repo.as_str();
    let resolved = |counted: &std::collections::HashMap<std::ffi::OsString, usize>| {
        let named = |name: &str| counted.get(std::ffi::OsStr::new(name)).copied();
        [
            named("checkout").unwrap_or(0),
            named("github.com").unwrap_or(0),
        ]
    };

    // One reference alone: its repository spelling, then its identity.
    let (answer, counted) = lookups.counting(|| onevcs::landing_status(references[0], Some(repo)));
    assert!(
        matches!(answer, Ok(Landed::Yes { .. })),
        "the published work landed: {answer:?}"
    );
    assert_eq!(
        resolved(&counted),
        [1, 2],
        "one read resolves the spelling, and the identity twice — to find the branch, \
         and to judge it: {counted:?}"
    );

    // Each alone: both grow with the references.
    let n = references.len();
    let (_, counted) = lookups.counting(|| {
        for reference in &references {
            onevcs::landing_status(reference, Some(repo)).expect("the landing is decided");
        }
    });
    assert_eq!(resolved(&counted), [n, 2 * n], "{counted:?}");

    // Together: the spelling once and the identity once, however many references ask
    // for it. The identity is resolved even though the spelling named the checkout it
    // selects, because only resolving the key says so — a key can also be the path of
    // another registered checkout — and each answer is judged against what it selects.
    let (answers, counted) = lookups.counting(|| onevcs::landing_statuses(&references, repo));
    assert_eq!(
        resolved(&counted),
        [1, 1],
        "the spelling and the identity are each resolved once: {counted:?}"
    );
    for (reference, answer) in references.iter().zip(answers.expect("it resolves")) {
        assert_eq!(
            answer.expect("decided"),
            onevcs::landing_status(reference, Some(repo)).expect("decided"),
            "{reference}"
        );
    }

    // Named by its identity key, the repository is resolved once in all: the spelling
    // a caller passed is the key every reference's own resolution asks for.
    let key = "github.com/acme-corp/hosted";
    let (answers, counted) = lookups.counting(|| onevcs::landing_statuses(&references, key));
    assert_eq!(
        resolved(&counted),
        [0, 1],
        "the repository is resolved once in total: {counted:?}"
    );
    for (reference, answer) in references.iter().zip(answers.expect("it resolves")) {
        assert_eq!(
            answer.expect("decided"),
            onevcs::landing_status(reference, Some(key)).expect("decided"),
            "{reference}"
        );
    }

    // A second registered checkout of the same identity, named directly: it is not the
    // checkout the identity resolves to, and what each reference is judged against is
    // that one — so the identity is resolved too, once for the whole read.
    let second = world.clone_of(&origin, "hosted-second");
    assert_eq!(
        onevcs::run_with(
            &<onevcs::cli::Cli as clap::Parser>::parse_from([
                "onevcs",
                "register",
                &second.to_string_lossy(),
                "--origin",
                "https://github.com/acme-corp/hosted.git",
            ]),
            Providers::real(),
        ),
        0,
        "the second checkout registers under the same identity"
    );
    let second = second.to_string_lossy().into_owned();
    held_to_each_alone(&references, &second);
    let (_, together) = lookups.counting(|| onevcs::landing_statuses(&references, &second));
    assert_eq!(
        resolved(&together),
        [0, 1],
        "the identity's own checkout is resolved once, not once per reference: {together:?}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn several_landings_read_together_cost_the_same_however_many_there_are() {
    // What a read of several costs must not grow with how many it is asked about, for
    // every spelling of the repository a caller may hand it. Each is counted where it
    // lands: the kernel's record of each open of the registry, which is the store's
    // load, and the lookups a mount of this suite's own sees, which is the repository's
    // resolution. The mount is the working directory and holds a link to the checkout,
    // so a path spelled through the link is a lookup of `checkout`, an origin URL —
    // which is tried as a relative path before it is read as a URL — a lookup of
    // `https:`, and an identity key, tried the same way, a lookup of `github.com`. An
    // alias is a name the registry holds, answered without walking anything, so no
    // mount sees it: every resolution is also counted where it is made, through the
    // line `ONEVCS_RESOLUTION_DIAGNOSTICS` has the library write for each one by the
    // form of its spelling — an alias's included.
    let world = World::new();
    inhabit(&world);
    hosted(&world, LOCAL);
    let checkout = world.path("hosted");
    let references = worked_branches(
        &world,
        &[
            ("feature/first", true),
            ("feature/second", false),
            ("feature/third", true),
            ("feature/fourth", false),
        ],
    );
    let mount = world.path("resolving");
    std::fs::create_dir_all(&mount).expect("a mount point");
    let lookups = crate::lookups::Lookups::mount(&mount, "checkout", &checkout);
    let registry = world.home().join("registry.json");
    let resolutions = world.path("resolutions.ndjson");
    std::env::set_var("ONEVCS_RESOLUTION_DIAGNOSTICS", &resolutions);
    let measure = |read: &dyn Fn()| {
        std::fs::write(&resolutions, "").expect("the resolutions file is emptied");
        let opens = crate::listings::Listings::opens_of(&registry);
        let ((), counted) = lookups.counting(read);
        let named = |name: &str| {
            counted
                .get(std::ffi::OsStr::new(name))
                .copied()
                .unwrap_or(0)
        };
        let recorded = std::fs::read_to_string(&resolutions).expect("the resolutions file");
        let resolved = |form: &str| {
            recorded
                .lines()
                .map(|line| {
                    serde_json::from_str::<serde_json::Value>(line).expect("a resolution line")
                })
                .filter(|line| line["resolution"] == form)
                .count()
        };
        [
            opens.taken(),
            named("checkout"),
            named("https:"),
            named("github.com"),
            resolved("alias"),
            resolved("path"),
            resolved("origin"),
            resolved("identity-key"),
            recorded.lines().count(),
        ]
    };

    let path = lookups.through("checkout").to_string_lossy().into_owned();
    for (form, repo, walks) in [
        (
            "identity key",
            "github.com/acme-corp/hosted",
            [1, 0, 0, 1, 0, 0, 0, 1, 1],
        ),
        ("path", path.as_str(), [1, 1, 0, 1, 0, 1, 0, 1, 2]),
        ("alias", "hosted", [1, 0, 0, 1, 1, 0, 0, 1, 2]),
        (
            "origin URL",
            "https://github.com/acme-corp/hosted.git",
            [1, 0, 1, 1, 0, 0, 1, 1, 2],
        ),
    ] {
        for n in 1..=references.len() {
            let asked = &references[..n];
            let together = measure(&|| {
                for answer in onevcs::landing_statuses(asked, repo).expect("it resolves") {
                    answer.expect("the landing is decided");
                }
            });
            assert_eq!(
                together, walks,
                "named by its {form}, {n} references load the store once and resolve each \
                 spelling at most once — [registry opens, then lookups of `checkout`, \
                 `https:` and `github.com`, then resolutions of an alias, a path, an \
                 origin URL and an identity key, then every resolution]"
            );
        }
        // The instrument sees the repetition it is there to catch: read one at a time,
        // every reference pays the whole of what one read costs, and one read costs at
        // least what the read of all of them together does.
        let one = measure(&|| {
            onevcs::landing_status(references[0], Some(repo)).expect("the landing is decided");
        });
        assert!(
            one.iter()
                .zip(walks)
                .all(|(alone, together)| *alone >= together),
            "named by its {form}, one read alone costs {one:?}"
        );
        let apart = measure(&|| {
            for reference in &references {
                onevcs::landing_status(reference, Some(repo)).expect("the landing is decided");
            }
        });
        assert_eq!(
            apart,
            one.map(|count| count * references.len()),
            "named by its {form}, read apart the cost grows with the references"
        );
        held_to_each_alone(&references, repo);
    }
}

/// A host factory that, asked for a host, waits for sibling threads of this process to
/// take the same identity's read turns through the public pool operations — the shape
/// an engine dispatching several nodes of one repository from several threads has —
/// and then has other processes, the real binary, read and tear down that identity
/// while this thread still holds its turn.
struct WaitingOnSiblings {
    inner: MemoryHost,
    repo: &'static str,
    /// `onevcs pool status`, and `onevcs pool prune`, against the same identity.
    reader: std::sync::Mutex<std::process::Command>,
    teardown: std::sync::Mutex<std::process::Command>,
    met: std::sync::Mutex<Option<Result<(), String>>>,
    /// The other process's teardown, still waiting when the host was handed back.
    waiting: std::sync::Mutex<Option<std::process::Child>>,
}

impl WaitingOnSiblings {
    fn meet(&self) -> Result<(), String> {
        let bound = std::time::Duration::from_secs(20);
        let (done, finished) = std::sync::mpsc::channel();
        let repo = self.repo;
        let pruning = done.clone();
        // A teardown of the identity, and a reader of it beside that teardown.
        std::thread::spawn(move || {
            let _ = pruning.send(
                onevcs::pool_prune(repo)
                    .map(drop)
                    .map_err(|e| e.to_string()),
            );
        });
        std::thread::spawn(move || {
            let _ = done.send(
                onevcs::pool_status(repo)
                    .map(drop)
                    .map_err(|e| e.to_string()),
            );
        });
        for _ in 0..2 {
            finished.recv_timeout(bound).map_err(|_| {
                format!(
                    "a sibling thread's read turn on {repo} did not finish within {bound:?} \
                     while this thread held one"
                )
            })??;
        }
        // The sibling's teardown is over, and this thread still reads: another process
        // reads beside it, and another process's teardown waits for it.
        let mut reader = self
            .reader
            .lock()
            .expect("the reader")
            .spawn()
            .expect("spawn");
        let read = wait_within(&mut reader, bound)
            .ok_or("another process's reader waited on this one's read turn")?;
        if !read.success() {
            return Err(format!("another process's reader failed: {read}"));
        }
        let mut teardown = self
            .teardown
            .lock()
            .expect("the teardown")
            .spawn()
            .expect("spawn");
        if let Some(ended) = wait_within(&mut teardown, std::time::Duration::from_secs(1)) {
            return Err(format!(
                "another process's teardown ran while this thread read: {ended}"
            ));
        }
        *self.waiting.lock().expect("the child") = Some(teardown);
        Ok(())
    }
}

/// How a child ended, if it ended within `bound`.
fn wait_within(
    child: &mut std::process::Child,
    bound: std::time::Duration,
) -> Option<std::process::ExitStatus> {
    let deadline = std::time::Instant::now() + bound;
    loop {
        if let Some(status) = child.try_wait().expect("the child's state") {
            return Some(status);
        }
        if std::time::Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

impl Hosting for WaitingOnSiblings {
    fn for_repo(&self, slug: &str) -> onevcs::Result<Box<dyn RemoteHost>> {
        *self.met.lock().expect("the record") = Some(self.meet());
        self.inner.for_repo(slug)
    }
}

#[test]
fn threads_of_one_process_take_an_identitys_read_turns_while_a_sibling_holds_one() {
    // `session_change` holds the identity's read turn while it asks the supplied host
    // factory for a host, and this factory waits there on two sibling threads — one
    // tearing the identity's pool down, one reading it. Each of those is a lease on the
    // same identity taken by another thread of this process, so a lease that conflicted
    // across threads as it does across processes would hold them behind this one, which
    // is waiting on them: the deadlock an embedding engine met in 0.56.6. Once they are
    // done, the process's hold is shared again — another process reads beside it — and
    // still excludes another process's teardown until this thread's read ends.
    let world = World::new();
    inhabit(&world);
    hosted(&world, OPEN);
    let session = worked(&world, "feature/threaded");
    let mut reader = world.onevcs_std();
    reader.args(["pool", "status", "hosted"]);
    let mut teardown = world.onevcs_std();
    teardown.args(["pool", "prune", "hosted"]);
    for command in [&mut reader, &mut teardown] {
        command
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
    }
    let host = WaitingOnSiblings {
        inner: MemoryHost::default(),
        repo: "hosted",
        reader: std::sync::Mutex::new(reader),
        teardown: std::sync::Mutex::new(teardown),
        met: std::sync::Mutex::new(None),
        waiting: std::sync::Mutex::new(None),
    };
    let providers = Providers {
        vcs: &Git,
        hosting: &host,
    };

    let read = onevcs::session_change(&providers, &session.token).expect("the read runs");

    assert_eq!(read, None, "nothing has opened a change request yet");
    let met = host.met.lock().expect("the record").take();
    assert_eq!(
        met,
        Some(Ok(())),
        "both siblings took and released their turns while this thread held its own, \
         and other processes read beside it and waited to tear down"
    );
    let mut waiting = host
        .waiting
        .lock()
        .expect("the child")
        .take()
        .expect("waiting");
    let ended = wait_within(&mut waiting, std::time::Duration::from_secs(20));
    assert!(
        ended.is_some_and(|status| status.success()),
        "the other process's teardown ran once this thread's read ended: {ended:?}"
    );
}

// llmlint: ignore[expensive_tests_stay_behind_their_own_edge] the library's boundary
// journeys live in this module beside `the_boundary_operations_answer_...`, on the
// onevcs-e2e edge they share; what reruns that tier is its `e2eInputs` in `nx.json`, which
// no test in it declares or can narrow.
#[test]
fn the_hosts_public_phrases_are_read_by_the_library_and_exempt_through_the_one_matcher() {
    use onevcs::boundary::{PublicNames, TermMatcher, TermSource};
    use onevcs::{BoundaryInput, BoundaryVerdict, PublicPhrases, TermScope, Visibility};

    let host = crate::boundary::Boundary::new(LOCAL);
    let checkout = host.private(
        "hiddenco/quietharbor",
        &[("Cargo.toml", "[package]\nname = \"zorv\"\n")],
    );
    inhabit(&host.world);
    let file = host.world.home().join(onevcs::PUBLIC_PHRASES_FILE);
    let input = || BoundaryInput {
        destination: Visibility::Public,
        text: vec!["verified on rig-zorv".to_owned()],
        paths: Vec::new(),
        metadata: Vec::new(),
        scope: TermScope::Registry,
    };

    // A missing file is no phrases, and the check is what it always was.
    assert_eq!(
        onevcs::public_phrases().expect("no file is no phrases"),
        PublicPhrases::default()
    );
    assert!(matches!(
        onevcs::check_public_output(input()).expect("checked"),
        BoundaryVerdict::Refuse { .. }
    ));

    // The phrases as written, in file order, each kept once.
    std::fs::write(
        &file,
        "version: 1\nphrases:\n  - \"rig-zorv\"\n  - \"bench-zorv\"\n  - \"RIG-ZORV\"\n",
    )
    .expect("the phrase file");
    let phrases = onevcs::public_phrases().expect("the file reads");
    assert_eq!(phrases.phrases, ["rig-zorv", "bench-zorv"]);
    assert_eq!(
        onevcs::check_public_output(input()).expect("checked"),
        BoundaryVerdict::Pass
    );

    // The audit's route: a matcher compiled with the phrases, which counts what it
    // exempted, beside one compiled without them.
    let source = TermSource::from_committed(&checkout, "github.com/hiddenco/quietharbor")
        .expect("the committed tree reads");
    let rules =
        onevcs::boundary::derive_terms(&[source], &PublicNames::default()).expect("derived");
    let exempting = TermMatcher::with_phrases(rules.clone(), &phrases).expect("compiled");
    let plain = TermMatcher::new(rules).expect("compiled");
    let text = "rig-zorv, bench-zorv and zorv";
    assert_eq!(exempting.exempted(text), 2);
    assert_eq!(exempting.find(text), plain.find(text));
    assert!(exempting.find("rig-zorv and bench-zorv").is_empty());
    assert!(!plain.find("rig-zorv and bench-zorv").is_empty());
    assert_eq!(plain.exempted(text), 0);

    // A refused file is an error naming the file and the problem, never a phrase.
    for (contents, problem) in [
        (
            "version: 1\nphrases: [\"rig-zorv\"]\nextra: 1\n",
            "a key other than",
        ),
        ("version: 2\nphrases: [\"rig-zorv\"]\n", "version 2"),
        (
            "version: 1\nphrases: [\"rig-zorv\", \"\"]\n",
            "phrase 2 is empty",
        ),
        ("version: 1\nphrases: [\"rig-zorv\"\n", "does not parse"),
        ("phrases: [\"rig-zorv\"]\n", "no `version`"),
        ("version: 1\n", "no `phrases`"),
        ("- rig-zorv\n", "not a mapping"),
        ("", "not a mapping"),
        (
            "version: one\nphrases: [\"rig-zorv\"]\n",
            "not a whole number",
        ),
        ("version: 1\nphrases: rig-zorv\n", "`phrases` is not a list"),
        (
            "version: 1\nphrases: [\"rig-zorv\", 7]\n",
            "phrase 2 is not a string",
        ),
        (
            "version: 1\nphrases: [{rig-zorv: 1}]\n",
            "phrase 1 is not a string",
        ),
    ] {
        std::fs::write(&file, contents).expect("the phrase file");
        let error = onevcs::public_phrases().expect_err(contents).to_string();
        assert!(error.contains("public-phrases.yml"), "{error}");
        assert!(error.contains(problem), "{problem}: {error}");
        assert!(!error.contains("zorv"), "{error}");
        assert_eq!(
            onevcs::check_public_output(input()).expect("checked"),
            BoundaryVerdict::Unavailable {
                reason: onevcs::boundary::Unavailability::PublicPhrases
            }
        );
    }
    std::fs::remove_file(&file).expect("removed");
    std::fs::create_dir(&file).expect("a directory at the path");
    let error = onevcs::public_phrases()
        .expect_err("a directory")
        .to_string();
    assert!(error.contains("not a regular file"), "{error}");
}

// llmlint: ignore[expensive_tests_stay_behind_their_own_edge] in-process and git-free,
// a matcher and nothing else, on the same onevcs-e2e edge; see the directive above.
#[test]
fn a_public_phrase_exempts_under_every_term_mode_and_never_beyond_what_it_spells() {
    use onevcs::{PublicPhrases, TermMatcher, TermMode, TermRule};

    let phrases = |listed: &[&str]| PublicPhrases {
        phrases: listed.iter().map(|p| (*p).to_owned()).collect(),
    };
    let rule = |term: &str, mode: TermMode, case_sensitive: bool| TermRule {
        term: term.to_owned(),
        mode,
        case_sensitive,
    };

    // A substring term is found inside a longer word, and a standing phrase covering
    // it still exempts it there; outside the phrase it is found as ever.
    let substring = TermMatcher::with_phrases(
        vec![rule("zorv", TermMode::Substring, false)],
        &phrases(&["rigzorvx"]),
    )
    .expect("compiled");
    assert!(substring.find("ran on rigzorvx").is_empty());
    assert_eq!(substring.exempted("ran on rigzorvx"), 1);
    for found in [
        "ran on rigzorvx2",
        "myrigzorvx",
        "zorvish",
        "rigzorvx and zorvish",
    ] {
        assert_eq!(substring.find(found), vec![0], "{found:?}");
    }

    // An owner-name-only term is the qualified name standing alone; a phrase that
    // spells it with its own surroundings exempts exactly that spelling.
    let qualified = TermMatcher::with_phrases(
        vec![rule("hiddenco/zorv", TermMode::OwnerNameOnly, false)],
        &phrases(&["mirror:hiddenco/zorv"]),
    )
    .expect("compiled");
    assert!(qualified
        .find("pulled from mirror:hiddenco/zorv")
        .is_empty());
    assert_eq!(qualified.exempted("pulled from mirror:hiddenco/zorv"), 1);
    for found in [
        "see hiddenco/zorv",
        // `.git` keeps the qualified name a hit and stops the phrase standing.
        "mirror:hiddenco/zorv.git",
        "xmirror:hiddenco/zorv",
        "mirror:hiddenco/zorv and hiddenco/zorv.git",
    ] {
        assert_eq!(qualified.find(found), vec![0], "{found:?}");
    }

    // A phrase occurrence whose edge falls inside a character that folds to two is no
    // occurrence at all, so it exempts nothing: `İ` folds to `i` and a combining dot,
    // and the phrase `zi` ends between the two.
    let expanded = TermMatcher::with_phrases(
        vec![rule("Zİ", TermMode::WholeWord, true)],
        &phrases(&["zi"]),
    )
    .expect("compiled");
    assert_eq!(expanded.find("on Zİ"), vec![0]);
    assert_eq!(expanded.exempted("on Zİ"), 0);
    // …while a phrase spelling the whole character exempts it.
    let whole = TermMatcher::with_phrases(
        vec![rule("Zİ", TermMode::WholeWord, true)],
        &phrases(&["zİ"]),
    )
    .expect("compiled");
    assert!(whole.find("on Zİ").is_empty());
    assert_eq!(whole.exempted("on Zİ"), 1);
}
