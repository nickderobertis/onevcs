//! Reaping the publication workspaces a host has finished with.
//!
//! Every journey here cuts **real** run roots the way the two branch-keyed verbs
//! cut them — a real `publish-branch` and a real `recover` over real bare origins
//! and real clones — and then runs the real `onevcs sweep` binary over the state
//! root they landed in. Nothing about the filesystem is stood in for: what a
//! journey asserts is that a directory is or is not there afterwards.
//!
//! The one substituted thing is the one the rest of this suite substitutes: the
//! remote host's own decisioning, which `world.rs` installs as `gh`. It is what a
//! publication has to get past to leave a run root behind at all, and it is not what
//! any journey here asserts about.

// llmlint: ignore-file[e2e_not_mocked] the remote host's own decisioning — which change
// requests exist, what their checks say, whether a merge is allowed — is the one boundary
// an offline, credential-free gate cannot drive, and `world.rs` installs a program that
// answers it as `gh`. Nothing this module is about is substituted: the run roots are the
// real ones `publish-branch` and `recover` cut, the clones inside them are real, the gates
// that ran in them are real programs that really started daemons, and the sweep under test
// is the real binary against the real filesystem. An assertion here that a directory is
// gone, or that a pid no longer answers, is therefore an assertion about this host.

use std::collections::BTreeSet;
use std::fs::{File, FileTimes};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use fs4::fs_std::FileExt;
use predicates::prelude::*;

use crate::lifecycle::{local_direct, Fixture};
use crate::pool::{configure_workspaces, sized, slot_of, status};
use crate::registry::configure_rules;
use crate::world::World;

const USAGE_ERROR: i32 = 2;

pub fn publications(world: &World) -> PathBuf {
    world.home().join("workspaces").join("publications")
}

pub fn recoveries(world: &World) -> PathBuf {
    world.home().join("workspaces").join("recoveries")
}

fn run_roots(family: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(family)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    found.sort();
    found
}

pub fn only_run_root(family: &Path) -> PathBuf {
    let found = run_roots(family);
    let [only] = found.as_slice() else {
        panic!(
            "exactly one run root must be under {}: {found:?}",
            family.display()
        );
    };
    only.clone()
}

/// Move a run root's timestamps back, so a journey can reach the age floor
/// without waiting a day out.
///
/// The world's clock, arranged — not the tool's state. When a workspace was last
/// written is a fact about the filesystem this verb *reads*, exactly as a commit's
/// date is a fact `World::git_raw_env` pins for the journeys about which of two
/// copies is newer, and the alternative here is a suite that waits a day out. The
/// decision itself is driven through the real interface from both sides:
/// `--min-age-hours` says which window, and the journeys below assert the retained
/// and the reclaimed answer under it.
///
/// The whole tree, because that is what `sweep` reads: no directory's timestamp
/// moves when a file inside it is rewritten, so a workspace is only as old as the
/// newest thing anywhere under it.
// llmlint: ignore-block[tests_mirror_real_usage] see the note above: what is arranged
// is the world's clock, which is this verb's input, and there is no product interface
// that makes a directory a day old.
fn backdate(run_root: &Path, hours: u64) {
    let when = SystemTime::now() - Duration::from_secs(hours * 3600);
    backdate_to(
        run_root,
        FileTimes::new().set_accessed(when).set_modified(when),
    );
}

/// Deepest first, so nothing a later write touches is left looking new.
fn backdate_to(path: &Path, times: FileTimes) {
    let meta = std::fs::symlink_metadata(path)
        .unwrap_or_else(|e| panic!("{} is readable: {e}", path.display()));
    // std cannot set a symbolic link's own times without following it, and nothing a
    // clone this journey cut carries is one — so meeting one here is this helper's
    // premise failing quietly rather than something to walk past.
    assert!(
        !meta.is_symlink(),
        "{} is a symbolic link, which this helper cannot age",
        path.display()
    );
    if meta.is_dir() {
        for entry in std::fs::read_dir(path)
            .unwrap_or_else(|e| panic!("{} is listable: {e}", path.display()))
        {
            let entry = entry.unwrap_or_else(|e| panic!("{} lists: {e}", path.display()));
            backdate_to(&entry.path(), times);
        }
    }
    let handle = File::options()
        .read(true)
        .open(path)
        .unwrap_or_else(|e| panic!("{} is openable: {e}", path.display()));
    handle
        .set_times(times)
        .unwrap_or_else(|e| panic!("{} is backdatable: {e}", path.display()));
}

// llmlint: ignore-end[tests_mirror_real_usage]

/// A complete, unpublished branch of the local fixture, handed back by a session
/// that closed without publishing.
pub fn finished_branch(fixture: &Fixture, branch: &str) {
    let (token, worktree) = fixture.open(&["--branch", branch]);
    let file = format!("{}.txt", branch.replace('/', "-"));
    fixture
        .world
        .commit_file(&worktree, &file, "one\n", "feat: the finished work");
    fixture
        .world
        .onevcs()
        .args(["session", "close", &token])
        .assert()
        .success();
}

/// A branch carrying an unattested incomplete marker: work a step stopped inside.
///
/// Uncommitted work at adoption is what writes the marker, which is the only way
/// one is ever written.
pub fn interrupted_branch(fixture: &Fixture, branch: &str) {
    let (token, worktree) = fixture.open(&["--branch", branch]);
    // Named after the branch, as the finished one's file is: two branches committing
    // the same content leave the second with nothing to commit once the first lands.
    let file = format!("{}.txt", branch.replace('/', "-"));
    fixture
        .world
        .commit_file(&worktree, &file, "one\n", "feat: the first half");
    std::fs::write(worktree.join(format!("half-{file}")), "half\n").expect("uncommitted work");
    for stage in [["session", "adopt"], ["session", "close"]] {
        fixture
            .world
            .onevcs()
            .args(stage)
            .arg(&token)
            .assert()
            .success();
    }
}

/// The merge path every journey here publishes through: `body`, after parking where a
/// journey that needs its landing held asks it to.
///
/// A landing releases its own build workspace when it ends, so what this verb reaps
/// is what outlived one — a landing that ended while somebody else held its run root,
/// and a publisher that died. Both need the landing caught inside its run, and the
/// repository's own `pre-push` hook is the place: it runs inside the real
/// publication, after its run root is cut and before its verdict is recorded. It
/// parks only while the gate's `park` file is there, so every other landing passes
/// straight through to `body`.
pub fn gated(fixture: &Fixture, body: &str) {
    let gate = Gate::of(fixture);
    fixture.verified_by(&format!(
        "if [ -e '{park}' ]; then\n  touch '{parked}'\n  while [ ! -e '{go}' ]; do sleep 0.02; \
         done\n  if [ -e '{refuse}' ]; then touch '{answered}'; exit 1; fi\nfi\n{body}",
        park = gate.park.display(),
        parked = gate.parked.display(),
        go = gate.go.display(),
        refuse = gate.refuse.display(),
        answered = gate.answered.display(),
    ));
    std::fs::write(&gate.installed, "").expect("the gate is installed");
}

/// The files [`gated`]'s hook and a journey talk to each other through.
struct Gate {
    installed: PathBuf,
    park: PathBuf,
    parked: PathBuf,
    go: PathBuf,
    refuse: PathBuf,
    answered: PathBuf,
}

impl Gate {
    fn of(fixture: &Fixture) -> Self {
        let world = &fixture.world;
        Self {
            installed: world.path("gate-installed"),
            park: world.path("gate-park"),
            parked: world.path("gate-parked"),
            go: world.path("gate-go"),
            refuse: world.path("gate-refuse"),
            answered: world.path("gate-answered"),
        }
    }

    /// Start `verb` over `branch` with the gate set to park it, and wait until it has.
    fn parked(fixture: &Fixture, verb: &str, branch: &str) -> (Self, std::process::Child) {
        let gate = Self::of(fixture);
        if !gate.installed.exists() {
            gated(fixture, "exit 0");
        }
        for stale in [&gate.parked, &gate.go, &gate.refuse, &gate.answered] {
            let _ = std::fs::remove_file(stale);
        }
        std::fs::write(&gate.park, "").expect("the gate is set to park");
        let mut running = fixture
            .world
            .onevcs_std()
            .args([verb, branch, "--repo", &fixture.checkout.to_string_lossy()])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("the binary must be built");
        World::until("the landing has reached its gate", || {
            if let Some(status) = running.try_wait().expect("ask after the landing") {
                panic!("the landing ended ({status}) before it reached its gate");
            }
            gate.parked.exists()
        });
        // Only this landing parks: the next one through passes straight to the body.
        std::fs::remove_file(&gate.park).expect("the gate is unset");
        (gate, running)
    }
}

/// Every lease somebody holds *shared* among `locks`, held shared here as well.
///
/// What a landing holds shared is its run root's occupancy lease and its branch's
/// publication lease; what it holds exclusively — its turn in the merge queue — a
/// shared take cannot join, and what it has let go of is left alone, since this
/// journey taking one of those would be standing in a queue the landing has yet to
/// join. Which lock guards which is a digest of what it guards, and not something a
/// journey may recompute — so the leases are found by how they are held.
fn joined(locks: &BTreeSet<PathBuf>) -> Vec<File> {
    locks
        .iter()
        .filter_map(|lock| {
            let open = || File::options().read(true).write(true).open(lock).ok();
            let probe = open()?;
            if FileExt::try_lock_exclusive(&probe).unwrap_or(false) {
                let _ = FileExt::unlock(&probe);
                return None;
            }
            let shared = open()?;
            FileExt::try_lock_shared(&shared)
                .unwrap_or(false)
                .then_some(shared)
        })
        .collect()
}

/// Run a branch-keyed verb whose landing ends while somebody else is inside its run
/// root, so it keeps that workspace whole — which is what this verb reaps afterwards.
///
/// Somebody else is a second holder of the run root's occupancy lease, taken while the
/// landing is parked at its gate and let go once it has ended: the landing meets it
/// when it comes to release the workspace, keeps it, and says why.
// llmlint: ignore-block[tests_mirror_real_usage] no verb holds an occupancy lease across
// a journey — a landing takes it and releases it as it ends — so the second holder is
// this journey, taking the leases in the shared mode a landing takes them in, found by
// how they are held rather than by a digest recomputed here. The landing that meets it
// is the real binary, deciding through its real release.
pub fn left_behind(fixture: &Fixture, verb: &str, branch: &str, code: i32) -> String {
    let before = fixture.world.locks();
    let (gate, running) = Gate::parked(fixture, verb, branch);
    let new: BTreeSet<PathBuf> = fixture.world.locks().difference(&before).cloned().collect();
    let occupants = joined(&new);
    assert!(
        !occupants.is_empty(),
        "the landing holds a lease on the run root it is working in"
    );
    std::fs::write(&gate.go, "").expect("the gate is released");
    let output = running.wait_with_output().expect("the landing ends");
    drop(occupants);
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(output.status.code(), Some(code), "{stderr}");
    assert!(
        stderr.contains("onevcs: kept the workspace this ")
            && stderr.contains("a live session holds its occupancy lease"),
        "the landing kept the workspace somebody else was inside, and said so:\n{stderr}"
    );
    stderr
}
// llmlint: ignore-end[tests_mirror_real_usage]

/// Start a branch-keyed verb, and kill it while it is parked at its gate — a publisher
/// that died before its merge path reached a verdict. The gate then refuses, so the
/// push the dead publisher had started lands nothing behind the journey's back.
fn killed_at_its_gate(fixture: &Fixture, verb: &str, branch: &str) {
    let (gate, mut running) = Gate::parked(fixture, verb, branch);
    running
        .kill()
        .expect("stop the landing this journey started");
    running.wait().expect("and reap it");
    std::fs::write(&gate.refuse, "").expect("the gate will refuse");
    std::fs::write(&gate.go, "").expect("the gate is released");
    World::until("the orphaned gate has answered", || gate.answered.exists());
}

/// Publish a finished branch, leaving the whole run root that publication cut behind.
fn publish_branch(fixture: &Fixture, branch: &str) {
    left_behind(fixture, "publish-branch", branch, 0);
}

/// Publish a finished branch the way an operator does, releasing what it built in.
fn publish_branch_released(fixture: &Fixture, branch: &str) {
    fixture
        .world
        .onevcs()
        .args([
            "publish-branch",
            branch,
            "--repo",
            &fixture.checkout.to_string_lossy(),
        ])
        .assert()
        .success();
}

/// What one `onevcs sweep` printed, and its exit code asserted at nought.
pub fn swept(fixture: &Fixture, extra: &[&str]) -> String {
    swept_with_diagnosis(fixture, extra).0
}

/// The report and the diagnosis beside it, with the exit code asserted at nought.
pub fn swept_with_diagnosis(fixture: &Fixture, extra: &[&str]) -> (String, String) {
    let assert = fixture
        .world
        .onevcs()
        .arg("sweep")
        .args(extra)
        .assert()
        .success();
    let output = assert.get_output();
    (
        String::from_utf8(output.stdout.clone()).expect("the report is UTF-8"),
        String::from_utf8(output.stderr.clone()).expect("the diagnosis is UTF-8"),
    )
}

/// The reason the report gives for retaining one directory.
fn retained_reason(report: &str, path: &Path) -> String {
    let opens = format!("  {} — ", path.display());
    report
        .lines()
        .find(|line| line.starts_with(&opens))
        .unwrap_or_else(|| {
            panic!(
                "the report retains nothing at {}:\n{report}",
                path.display()
            )
        })[opens.len()..]
        .to_owned()
}

#[test]
fn a_finished_publication_workspace_older_than_the_age_floor_is_reclaimed() {
    let fixture = Fixture::local(&local_direct());
    finished_branch(&fixture, "feature/landed");
    publish_branch(&fixture, "feature/landed");

    let run_root = only_run_root(&publications(&fixture.world));
    assert!(
        run_root.join("clone").is_dir(),
        "the premise: a landing somebody else was inside kept its clone, which is what \
         fills the disk"
    );
    backdate(&run_root, 72);

    // Run journals may point here even after the workspace that produced them is
    // gone. Age must not turn the host's history into reclaimable onevcs storage.
    let history = fixture
        .world
        .path(".local/state/oneharness/history/acme-corp-hosted");
    std::fs::create_dir_all(&history).expect("the host's history store");
    let session_file = history.join("retained-session.jsonl");
    let session_bytes = b"{\"session_id\":\"retained-session\"}\n";
    std::fs::write(&session_file, session_bytes).expect("a history session file");
    backdate(&history, 72);

    // An ordinary sweep: no flags, so the age floor is the documented default.
    let (report, diagnosis) = swept_with_diagnosis(&fixture, &[]);
    assert!(
        !run_root.exists(),
        "a publication that was gated and is nobody's is reclaimed:\n{report}"
    );
    assert_eq!(
        std::fs::read(&session_file).expect("sweep retains the aged history session"),
        session_bytes,
        "reclaiming a workspace preserves the history its journal points to"
    );
    assert_eq!(
        diagnosis, "",
        "a sweep that did everything it set out to diagnoses nothing"
    );
    assert!(
        report.contains(&format!("  {} — ", run_root.display())),
        "the report names what it reclaimed:\n{report}"
    );
    assert!(
        report.starts_with("onevcs sweep: reclaimed 1 workspace(s), "),
        "the report opens with what it reclaimed:\n{report}"
    );
    // The scope is the two families under the state root, and the report says so
    // rather than leaving a composing caller to read it as the whole host's.
    assert!(
        report.contains(&format!(
            "This answers for the publication and recovery workspaces onevcs owns under {}, \
             for the session records beside them, for the finished branches of the \
             registered identities, and for nothing else on this host.",
            fixture.world.home().join("workspaces").display()
        )),
        "the report states the scope it answered under:\n{report}"
    );
    assert!(
        report.contains(&format!(
            "  publications — 1 run root(s) in {}",
            publications(&fixture.world).display()
        )),
        "the report names every family it examined:\n{report}"
    );
    assert!(
        fixture.origin_log().len() == 2,
        "reclaiming the workspace does not un-publish what it landed"
    );
}

#[test]
fn what_a_landing_released_keeps_its_evidence_for_the_age_floor_and_then_goes() {
    // A landing that ends releases its own build output, so what it leaves under the
    // family is the evidence and nothing else — kept for the floor the sweep promises
    // it, and reclaimed by the same verb afterwards.
    let fixture = Fixture::local(&local_direct());
    finished_branch(&fixture, "feature/released");
    publish_branch_released(&fixture, "feature/released");
    let run_root = only_run_root(&publications(&fixture.world));
    let mut left: Vec<String> = std::fs::read_dir(&run_root)
        .expect("the run root")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    left.sort();
    assert_eq!(
        left,
        ["gate-logs", "released"],
        "the premise: the landing kept its preserved logs and released everything else"
    );

    let held = swept(&fixture, &[]);
    assert!(run_root.is_dir(), "the floor keeps the evidence:\n{held}");
    assert!(
        retained_reason(&held, &run_root)
            .contains("inside the 24 hour(s) the age floor leaves alone"),
        "and says the floor is why:\n{held}"
    );

    backdate(&run_root, 72);
    let report = swept(&fixture, &[]);
    assert!(
        !run_root.exists(),
        "past the floor, what a landing released is reclaimed with no clone to own it by \
         and no verdict to wait on:\n{report}"
    );
    assert!(
        report.starts_with("onevcs sweep: reclaimed 1 workspace(s), "),
        "and it is counted as reclaimed:\n{report}"
    );
}

#[test]
fn a_recovery_workspace_is_reaped_by_the_same_verb_as_a_publication() {
    let fixture = Fixture::local(&local_direct());
    // A recovery attests that what stopped was verified after all, so the identity
    // needs something on its merge path that could have verified it.
    gated(&fixture, "exit 0");
    interrupted_branch(&fixture, "feature/interrupted");
    fixture
        .world
        .onevcs()
        .args([
            "recover",
            "feature/interrupted",
            "--repo",
            &fixture.checkout.to_string_lossy(),
        ])
        .assert()
        .success();

    let run_root = only_run_root(&recoveries(&fixture.world));
    backdate(&run_root, 72);

    let report = swept(&fixture, &[]);
    assert!(
        !run_root.exists(),
        "a recovery cuts the same shape of run root and is reaped by the same verb:\n{report}"
    );
    assert!(
        report.contains(&format!(
            "  recoveries — 1 run root(s) in {}",
            recoveries(&fixture.world).display()
        )),
        "the report names the recoveries family it examined:\n{report}"
    );
}

#[test]
fn a_publication_somebody_is_still_making_is_retained_and_nothing_about_it_is_terminated() {
    let fixture = Fixture::local("{publication: local-direct, approvals: none}");
    // The gate runs at the publishing push, inside the landing, and holds it there
    // until this journey releases it — which is the only way a run root can be
    // observed while somebody is genuinely working in it.
    let release = fixture.world.path("release-the-gate");
    fixture.world.install_pre_push(
        &fixture.checkout,
        &format!(
            "while [ ! -e {release} ]; do sleep 0.05; done",
            release = release.to_string_lossy()
        ),
    );
    finished_branch(&fixture, "feature/in-flight");

    let mut publishing = fixture.world.onevcs();
    publishing.args([
        "publish-branch",
        "feature/in-flight",
        "--repo",
        &fixture.checkout.to_string_lossy(),
    ]);
    let landing = std::thread::spawn(move || publishing.output().expect("the publication runs"));

    let family = publications(&fixture.world);
    World::until(
        "the publication has cut its run root and reached the gate",
        || {
            run_roots(&family)
                .first()
                .is_some_and(|root| root.join("worktree").is_dir())
        },
    );
    let run_root = only_run_root(&family);

    // Every floor lowered: with a floor of nought, age cannot be what saves it and
    // nothing but the occupancy lease is left. Deliberately not backdated as well —
    // walking a tree a publication is writing into races its own lock files, and the
    // floor already says what the backdate would.
    let report = swept(&fixture, &["--min-age-hours", "0"]);
    assert!(
        run_root.is_dir(),
        "a run root somebody is publishing in survives the sweep:\n{report}"
    );
    assert_eq!(
        retained_reason(&report, &run_root),
        "a live session holds its occupancy lease; nothing was removed and nothing was terminated",
    );
    assert!(
        report.starts_with("onevcs sweep: reclaimed 0 workspace(s), "),
        "the sweep reclaimed nothing while the landing was live:\n{report}"
    );

    // Nothing was terminated: the landing it stepped over finishes on its own.
    std::fs::write(&release, "go\n").expect("the gate is released");
    let output = landing.join().expect("the publication thread");
    assert!(
        output.status.success(),
        "the publication the sweep stepped over lands as if nothing had happened:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fixture.origin_log().len(), 2, "the change reached its base");
}

#[test]
fn a_workspace_whose_merge_path_recorded_no_verdict_is_retained_with_that_reason() {
    let fixture = Fixture::local(&local_direct());
    finished_branch(&fixture, "feature/unjudged");
    // A publisher that died at its gate, before the merge path said anything — so what
    // it leaves behind is a workspace nothing ever judged, and nothing released.
    killed_at_its_gate(&fixture, "publish-branch", "feature/unjudged");

    let run_root = only_run_root(&publications(&fixture.world));
    assert!(
        !run_root.join("gate-logs").exists(),
        "the premise: nothing judged this workspace"
    );
    backdate(&run_root, 72);

    let report = swept(&fixture, &[]);
    assert!(
        run_root.is_dir(),
        "a workspace nothing judged is not one this verb can prove is finished:\n{report}"
    );
    assert_eq!(
        retained_reason(&report, &run_root),
        "its gate has recorded no verdict under gate-logs, so nothing here can say the \
         publication finished",
    );

    // And what proves a verdict is a file a gate wrote, not a name: a directory
    // wearing one would otherwise answer for a judgement nobody reached.
    std::fs::create_dir_all(run_root.join("gate-logs/feature-unjudged/gate-0001.log"))
        .expect("something shaped like a preserved log and holding nothing");
    backdate(&run_root, 72);
    let lookalike = swept(&fixture, &[]);
    assert!(
        run_root.is_dir(),
        "a directory named like a preserved gate log is no verdict:\n{lookalike}"
    );
    assert_eq!(
        retained_reason(&lookalike, &run_root),
        "its gate has recorded no verdict under gate-logs, so nothing here can say the \
         publication finished",
    );

    // Nor is a *file* spelled the way this crate never writes one. The attempts are
    // numbered `gate-0001.log` upwards, four digits wide; this directory is under a
    // state root a host shares, so `gate-1.log` and `gate-notes.log` are somebody
    // else's files and neither may answer that a publication was judged.
    let branch_logs = run_root.join("gate-logs/feature-unjudged");
    std::fs::create_dir_all(&branch_logs).expect("the branch's log directory");
    for name in ["gate-1.log", "gate-notes.log"] {
        std::fs::write(branch_logs.join(name), "not this crate's evidence\n")
            .expect("a file wearing a name no attempt is written under");
    }
    backdate(&run_root, 72);
    let misspelled = swept(&fixture, &[]);
    assert!(
        run_root.is_dir(),
        "a file this crate never wrote is no verdict:\n{misspelled}"
    );
    assert_eq!(
        retained_reason(&misspelled, &run_root),
        "its gate has recorded no verdict under gate-logs, so nothing here can say the \
         publication finished",
    );
}

#[test]
fn a_workspace_whose_merge_path_rejected_the_change_is_judged_and_keeps_the_work_it_never_landed() {
    // A merge path that said no said something, and what makes a workspace *judged*
    // is that it reached a verdict — not that the verdict was a pass. What it is not
    // is spent: the branch it refused never reached the origin, so the workspace
    // holding it is kept under the bound rather than reaped like a landing that
    // finished.
    let fixture = Fixture::local(&local_direct());
    gated(&fixture, "exit 1");
    finished_branch(&fixture, "feature/rejected");
    // 1 is the contract's code for a verification that rejected the change.
    left_behind(&fixture, "publish-branch", "feature/rejected", 1);

    let run_root = only_run_root(&publications(&fixture.world));
    assert!(
        run_root.join("gate-logs").is_dir(),
        "the premise: a rejecting gate preserves its verdict too"
    );
    backdate(&run_root, 72);

    // A verdict this host cannot read is not a verdict it can act on: made
    // unlistable, the same workspace is retained for the same reason an unjudged one
    // is, which is the conservative answer every unknown here resolves to.
    let logs = run_root.join("gate-logs");
    let readable = std::fs::metadata(&logs)
        .expect("the gate logs")
        .permissions();
    std::fs::set_permissions(&logs, std::fs::Permissions::from_mode(0o000))
        .expect("a verdict this user may not read");
    let unreadable = swept(&fixture, &[]);
    std::fs::set_permissions(&logs, readable).expect("the gate logs are restored");
    assert!(
        run_root.is_dir(),
        "a verdict nobody can read decides nothing:\n{unreadable}"
    );
    assert_eq!(
        retained_reason(&unreadable, &run_root),
        "its gate has recorded no verdict under gate-logs, so nothing here can say the \
         publication finished",
    );

    // Read again with the verdict readable: the workspace is kept, and the reason is
    // no longer that nothing judged it — a rejection is a verdict — but that the work
    // it was cut for never reached the origin.
    let report = swept(&fixture, &[]);
    assert!(
        run_root.is_dir(),
        "a workspace holding work no origin has is kept:\n{report}"
    );
    assert_eq!(
        retained_reason(&report, &run_root),
        "its clone holds work no origin has on \"feature/rejected\", and it is one of the 3 \
         most recently written workspaces of this family that do",
    );
    // And the branch it did not land is still where the publication left it too — a
    // workspace kept for holding work is not the only copy of it.
    assert!(
        fixture
            .world
            .git(&fixture.checkout, &["branch", "--list", "feature/rejected"])
            .contains("feature/rejected"),
        "the branch a red gate handed back is still in the checkout it was found in"
    );
}

#[test]
fn what_this_host_may_not_read_or_remove_is_reported_rather_than_failing_the_sweep() {
    let fixture = Fixture::local(&local_direct());
    finished_branch(&fixture, "feature/not-ours-to-remove");
    publish_branch(&fixture, "feature/not-ours-to-remove");
    let run_root = only_run_root(&publications(&fixture.world));
    // Build output under the worktree, which is what a gate leaves there and what
    // the incident found holding gigabytes.
    let hidden = run_root.join("worktree/build");
    std::fs::create_dir_all(&hidden).expect("a directory the gate built");
    std::fs::write(hidden.join("output.log"), "output\n").expect("what it built");
    backdate(&run_root, 72);

    // One directory deep inside the workspace first: what cannot be listed hides
    // whatever was written in it, so the age it answers is *now* and the workspace is
    // kept. Its own timestamp says nothing about what is under it, and reading that
    // instead would reap a directory nobody can see into for looking old.
    let listable = std::fs::metadata(&hidden)
        .expect("the directory the gate built")
        .permissions();
    std::fs::set_permissions(&hidden, std::fs::Permissions::from_mode(0o000))
        .expect("a directory this user may not list");
    let opaque = swept(&fixture, &[]);
    std::fs::set_permissions(&hidden, listable).expect("the built directory is restored");
    assert!(
        run_root.is_dir(),
        "a workspace holding something nobody can see into is kept:\n{opaque}"
    );
    assert!(
        retained_reason(&opaque, &run_root)
            .contains("inside the 24 hour(s) the age floor leaves alone"),
        "and the age it could not read is why:\n{opaque}"
    );

    // A state root several managers share holds directories this one may not write
    // to — the incident that motivated the verb left root-owned build output under
    // exactly such a workspace. The family is made unwritable, which is what makes
    // reaping anything in it somebody else's to do.
    let family = publications(&fixture.world);
    let original = std::fs::metadata(&family)
        .expect("the family")
        .permissions();
    std::fs::set_permissions(&family, std::fs::Permissions::from_mode(0o555))
        .expect("a family this user may read and not write");
    assert!(
        std::fs::create_dir(family.join("probe")).is_err(),
        "the premise: this user cannot write into the family. Run the suite as an \
         ordinary user rather than as root"
    );

    let (report, diagnosis) = swept_with_diagnosis(&fixture, &[]);
    std::fs::set_permissions(&family, original.clone()).expect("the family is restored");

    assert!(
        run_root.is_dir(),
        "the premise held: nothing was removed:\n{report}"
    );
    // Decided, not attempted. `remove_dir_all` works inwards, so a sweep that found
    // out by trying would have emptied the workspace and then failed at the directory
    // — destroying another manager's work to learn it was not its to destroy.
    assert!(
        run_root.join("clone").is_dir() && run_root.join("worktree").is_dir(),
        "nothing under a workspace this host may not remove was touched:\n{report}"
    );
    assert_eq!(
        retained_reason(&report, &run_root),
        "this host cannot show it may remove it: something it holds, or the directory it \
         sits in, did not answer that this user may write into it — so removing it belongs \
         to whoever can, and nothing under it was touched",
    );
    assert!(
        report.starts_with("onevcs sweep: reclaimed 0 workspace(s), "),
        "and it is not counted as reclaimed:\n{report}"
    );
    // The exit code answers whether the sweep ran, and every outcome it reports is a
    // decision — so a run that met somebody else's directory has nothing to diagnose.
    assert_eq!(
        diagnosis, "",
        "a directory that is not this host's to reap is a decision, not a failure"
    );

    // The other half of the same permission: a family this user may not even list.
    // A family that vanished from the report would read as one holding nothing.
    std::fs::set_permissions(&family, std::fs::Permissions::from_mode(0o000))
        .expect("a family this user may not read");
    let unreadable = swept(&fixture, &[]);
    std::fs::set_permissions(&family, original).expect("the family is restored");
    assert!(
        unreadable
            .lines()
            .any(|line| line
                .starts_with(&format!("  {} — cannot read this family", family.display()))),
        "a family this sweep could not examine is named as one:\n{unreadable}"
    );
    assert!(
        !unreadable.contains("  publications — "),
        "and it is not also claimed as a family that was examined:\n{unreadable}"
    );

    // The other shape of the same answer, and the one the incident actually found:
    // the family is this user's, and something *inside* the workspace is not. It is
    // decided the same way and before anything is removed — `remove_dir_all` works
    // inwards, so a sweep that found out by trying would have destroyed everything
    // above the file it could not unlink.
    let theirs = run_root.join("worktree/build");
    let closed = std::fs::metadata(&theirs)
        .expect("the directory the gate built")
        .permissions();
    std::fs::set_permissions(&theirs, std::fs::Permissions::from_mode(0o555))
        .expect("a directory this user may not unlink from");
    let (inside, quiet) = swept_with_diagnosis(&fixture, &[]);
    assert!(
        run_root.is_dir(),
        "a workspace holding something this user may not unlink is not reaped:\n{inside}"
    );
    assert!(
        retained_reason(&inside, &run_root).starts_with("this host cannot show it may remove it: "),
        "and it is the same answer, for the same reason:\n{inside}"
    );
    assert!(
        theirs.join("output.log").is_file(),
        "asked before anything is removed, so nothing under it went:\n{inside}"
    );
    // And asking left no mark: the question is put to a directory by writing in it,
    // so a sweep that did not put the clock back would make every workspace it asked
    // about look freshly written — and the next one would keep it for a day, for a
    // reason that is not the true one.
    let again = swept(&fixture, &[]);
    std::fs::set_permissions(&theirs, closed).expect("the built directory is restored");
    assert!(
        retained_reason(&again, &run_root).starts_with("this host cannot show it may remove it: "),
        "asking again gives the same answer, not one about the clock:\n{again}"
    );
    assert_eq!(
        quiet, "",
        "it is a decision like the other, so there is nothing to diagnose"
    );
    assert!(
        inside.starts_with("onevcs sweep: reclaimed 0 workspace(s), "),
        "and nothing is counted as reclaimed:\n{inside}"
    );
}

#[test]
fn a_workspace_the_sweep_could_not_ask_about_is_not_aged_by_the_asking() {
    let fixture = Fixture::local(&local_direct());
    finished_branch(&fixture, "feature/asked-about");
    publish_branch(&fixture, "feature/asked-about");
    let run_root = only_run_root(&publications(&fixture.world));
    let spool = run_root.join("worktree/spool");
    std::fs::create_dir_all(&spool).expect("a directory the gate left");
    backdate(&run_root, 72);

    // Whether emptying a workspace is this host's to do is asked by writing into every
    // directory under it, and putting the clock back needs times this host can set —
    // which a directory it may write into and may not read is not one of. That is the
    // shape which separates a question asked and undone from one asked and left
    // behind, and it is an ordinary thing to meet on a state root several managers
    // share.
    let listable = std::fs::metadata(&spool)
        .expect("the directory the gate left")
        .permissions();
    std::fs::set_permissions(&spool, std::fs::Permissions::from_mode(0o333))
        .expect("a directory this user may write into and may not list");
    assert!(
        std::fs::read_dir(&spool).is_err(),
        "the premise: this user cannot list the directory. Run the suite as an ordinary \
         user rather than as root"
    );

    // The operator's "reclaim what you can, now": the age floor is out of the way, so
    // the only question left about this workspace is whether emptying it is ours.
    let asked = swept(&fixture, &["--min-age-hours", "0"]);
    assert!(
        run_root.is_dir(),
        "a workspace holding a directory that could not be asked is kept:\n{asked}"
    );
    assert_eq!(
        retained_reason(&asked, &run_root),
        "this host cannot show it may remove it: something it holds, or the directory it \
         sits in, did not answer that this user may write into it — so removing it belongs \
         to whoever can, and nothing under it was touched",
        "and it is kept for the question that could not be finished:\n{asked}"
    );

    // The operator opens the directory the sweep could not ask about, and the next
    // ordinary sweep meets a workspace that is three days old and answerable. Had the
    // asking written into that directory, its clock would now say this sweep was the
    // last thing to touch the workspace — and the age floor would keep it for another
    // day, for a reason that is not the true one.
    std::fs::set_permissions(&spool, listable).expect("the directory is restored");
    let after = swept(&fixture, &[]);
    assert!(
        !run_root.exists(),
        "a workspace is as old as the work in it, not as old as the last sweep:\n{after}"
    );
    assert!(
        after.starts_with("onevcs sweep: reclaimed 1 workspace(s), "),
        "and it is reclaimed on its own age:\n{after}"
    );
}

#[test]
fn a_workspace_holding_a_directory_that_hands_unlinks_to_owners_is_retained() {
    let fixture = Fixture::local(&local_direct());
    finished_branch(&fixture, "feature/sticky");
    publish_branch(&fixture, "feature/sticky");
    let run_root = only_run_root(&publications(&fixture.world));
    let shared = run_root.join("worktree/shared");
    std::fs::create_dir_all(&shared).expect("a directory the gate left");
    backdate(&run_root, 72);

    // What an operator makes a directory sticky for: several users writing in one
    // place without unlinking each other's work. Writing into it is then no answer
    // about emptying it, because each entry there is its owner's to unlink and this
    // sweep asks nobody who owns what.
    let ordinary = std::fs::metadata(&shared)
        .expect("the directory the gate left")
        .permissions();
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o1755))
        .expect("a directory whose entries only their owners may unlink");

    let report = swept(&fixture, &[]);
    assert!(
        run_root.is_dir(),
        "a workspace holding one is kept rather than emptied on a permission that does \
         not answer for it:\n{report}"
    );
    assert!(
        retained_reason(&report, &run_root).starts_with("this host cannot show it may remove it: "),
        "and that is the reason it is kept for:\n{report}"
    );

    // The operator takes the bit off, and the workspace is reaped on its own age —
    // asking about it left neither a mark nor a claim.
    std::fs::set_permissions(&shared, ordinary).expect("the directory is restored");
    let after = swept(&fixture, &[]);
    assert!(
        !run_root.exists(),
        "and once every directory under it answers, it is reclaimed:\n{after}"
    );
}

/// Every entry one directory holds that a sweep's probe made and did not take away.
fn probes_left_in(directory: &Path) -> Vec<PathBuf> {
    let mut left: Vec<PathBuf> = std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(".sweep-probe-"))
        })
        .collect();
    left.sort();
    left
}

/// The newest thing anywhere under a path, which is what the age floor reads.
fn newest_write(path: &Path) -> SystemTime {
    let meta = std::fs::symlink_metadata(path)
        .unwrap_or_else(|e| panic!("{} is readable: {e}", path.display()));
    let mut newest = meta.modified().expect("a modified time");
    if meta.is_dir() {
        for entry in std::fs::read_dir(path)
            .unwrap_or_else(|e| panic!("{} is listable: {e}", path.display()))
        {
            let entry = entry.unwrap_or_else(|e| panic!("{} lists: {e}", path.display()));
            newest = newest.max(newest_write(&entry.path()));
        }
    }
    newest
}

/// A run root outside the world's scratch root, taken away when the journey ends
/// however it ends.
struct Reaped(PathBuf);

impl Drop for Reaped {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_directory_whose_clock_this_host_could_not_put_back_is_never_written_into() {
    // The one directory a journey can count on being writable and *not this user's*:
    // the shared temporary root every Unix has at mode 1777 owned by root. It is the
    // shape of a volume another manager owns — this user may add an entry to it and
    // may not set its timestamps — which is the shape a sweep meets when an operator
    // puts a family somewhere with room for it.
    let shared = Path::new("/var/tmp");
    let held = std::fs::metadata(shared).expect("the shared temporary root");
    assert!(
        held.permissions().mode() & 0o002 != 0,
        "the premise: {} is writable by this user",
        shared.display()
    );
    let unchanged = FileTimes::new().set_modified(held.modified().expect("its clock"));
    assert!(
        File::open(shared)
            .expect("the shared temporary root opens")
            .set_times(unchanged)
            .is_err(),
        "the premise: this user cannot set the times of {}, which it does not own. Run \
         the suite as an ordinary user rather than as root",
        shared.display()
    );

    let fixture = Fixture::local(&local_direct());
    let family = publications(&fixture.world);
    std::fs::create_dir_all(family.parent().expect("the workspaces root"))
        .expect("the workspaces root");
    std::os::unix::fs::symlink(shared, &family).expect("the family, put on that volume");

    finished_branch(&fixture, "feature/no-clock");
    publish_branch(&fixture, "feature/no-clock");
    let found: Vec<PathBuf> = run_roots(&family)
        .into_iter()
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("feature-no-clock-"))
        })
        .collect();
    let [run_root] = found.as_slice() else {
        panic!("the publication cut exactly one run root under {found:?}");
    };
    let run_root = Reaped(run_root.clone());
    let run_root = &run_root.0;
    backdate(run_root, 72);
    let work = newest_write(run_root);

    // Finished, unheld, and three days old, so the last question is whether emptying
    // it is this host's to do — and the directory it sits in is one whose clock this
    // host cannot put back.
    let (report, diagnosis) = swept_with_diagnosis(&fixture, &[]);
    assert!(
        run_root.is_dir() && run_root.join("clone").is_dir() && run_root.join("worktree").is_dir(),
        "a directory this could not leave as it found it is no answer, so nothing was \
         removed:\n{report}"
    );
    assert!(
        retained_reason(&report, run_root).starts_with("this host cannot show it may remove it: "),
        "and the workspace is kept for the question that could not be finished:\n{report}"
    );
    assert!(
        probes_left_in(shared).is_empty(),
        "nothing was written into a directory whose clock could not be put back:\n{report}"
    );
    assert_eq!(
        newest_write(run_root),
        work,
        "and the workspace still reads as old as the work in it, which is what the age \
         floor reads:\n{report}"
    );
    assert_eq!(
        diagnosis, "",
        "a directory this host cannot answer for is a decision, not a failure"
    );

    // Asked again, the answer is the same one — never one about the clock, which is
    // what a workspace aged by having been asked about would report.
    let again = swept(&fixture, &[]);
    assert!(
        retained_reason(&again, run_root).starts_with("this host cannot show it may remove it: "),
        "asking again gives the same answer, not one about the clock:\n{again}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_probe_entry_this_host_could_not_take_away_again_is_no_answer_about_the_workspace() {
    let fixture = Fixture::local(&local_direct());
    finished_branch(&fixture, "feature/probe-stays");
    publish_branch(&fixture, "feature/probe-stays");
    let family = publications(&fixture.world);
    let run_root = only_run_root(&family);
    let spool = run_root.join("worktree/spool");
    std::fs::create_dir_all(&spool).expect("a directory the gate left");
    backdate(&run_root, 72);

    // A directory an entry may be added to and not taken out of again. It is a real
    // mount rather than an arrangement: `refusing_fs` is the filesystem, the kernel
    // routes the binary's own calls to it, and it answers the removal the way an
    // append-only directory does. Aged with the workspace, so the sweep reaches the
    // question this journey is about rather than keeping it for its age.
    let mounted = crate::refusing_fs::mount_over(
        &spool,
        SystemTime::now() - Duration::from_secs(72 * 3600),
        crate::refusing_fs::Refuses::Directories,
    );

    let (report, diagnosis) = swept_with_diagnosis(&fixture, &[]);

    let left = probes_left_in(&spool);
    let [entry] = left.as_slice() else {
        panic!(
            "the premise: the probe's entry was created on that filesystem and could not \
             be taken away again, so exactly one is still in {}, not {left:?}:\n{report}",
            spool.display()
        );
    };
    assert_eq!(
        std::fs::read_dir(entry).into_iter().flatten().count(),
        0,
        "and the asking stopped there rather than going on inside the entry it could not \
         take away:\n{report}"
    );
    assert!(
        run_root.is_dir() && run_root.join("clone").is_dir() && run_root.join("worktree").is_dir(),
        "a question that could not be finished is no answer, so nothing was removed:\n{report}"
    );
    assert!(
        retained_reason(&report, &run_root).starts_with("this host cannot show it may remove it: "),
        "and the workspace is kept for the question that could not be finished:\n{report}"
    );
    assert!(
        report.starts_with("onevcs sweep: reclaimed 0 workspace(s), "),
        "nothing is counted as reclaimed:\n{report}"
    );
    // A decision rather than a failure: the sweep ran, and what it could not show is
    // a line in its report.
    assert_eq!(
        diagnosis, "",
        "a directory this host cannot answer for is a decision, not a failure"
    );

    crate::refusing_fs::unmount(mounted);
}

#[cfg(target_os = "linux")]
#[test]
fn a_probe_file_this_host_could_not_unlink_is_no_answer_about_the_workspace() {
    let fixture = Fixture::local(&local_direct());
    finished_branch(&fixture, "feature/file-stays");
    publish_branch(&fixture, "feature/file-stays");
    let family = publications(&fixture.world);
    let run_root = only_run_root(&family);
    let spool = run_root.join("worktree/spool");
    std::fs::create_dir_all(&spool).expect("a directory the gate left");
    backdate(&run_root, 72);

    // The other half of what a removal takes. This mount gives a directory back and
    // refuses to unlink a file, which is a real shape: `rmdir` and `unlink` are
    // separate rights in an NFSv4 ACL and separate bits in a Landlock policy, so a
    // host can answer for one and not the other.
    let mounted = crate::refusing_fs::mount_over(
        &spool,
        SystemTime::now() - Duration::from_secs(72 * 3600),
        crate::refusing_fs::Refuses::Files,
    );

    let (report, diagnosis) = swept_with_diagnosis(&fixture, &[]);

    let left = probes_left_in(&spool);
    let [entry] = left.as_slice() else {
        panic!(
            "the premise: the probe's file was created on that filesystem and could not \
             be unlinked, so exactly one entry is still in {}, not {left:?}:\n{report}",
            spool.display()
        );
    };
    assert!(
        entry.is_file(),
        "and it is the file, not the directory this mount did give back: the probe asks \
         both, and only the unlink was refused:\n{report}"
    );
    assert!(
        run_root.is_dir() && run_root.join("clone").is_dir() && run_root.join("worktree").is_dir(),
        "a question that could not be finished is no answer, so nothing was removed:\n{report}"
    );
    assert!(
        retained_reason(&report, &run_root).starts_with("this host cannot show it may remove it: "),
        "and the workspace is kept for the question that could not be finished:\n{report}"
    );
    assert!(
        report.starts_with("onevcs sweep: reclaimed 0 workspace(s), "),
        "nothing is counted as reclaimed:\n{report}"
    );
    assert_eq!(
        diagnosis, "",
        "a directory this host cannot answer for is a decision, not a failure"
    );

    crate::refusing_fs::unmount(mounted);
}

#[test]
fn a_directory_this_verb_cannot_show_it_cut_is_retained_with_that_reason() {
    let fixture = Fixture::local(&local_direct());
    let family = publications(&fixture.world);
    std::fs::create_dir_all(&family).expect("the publications family");

    // Another manager on the same host, or a run root somebody has already taken
    // apart by hand. Three of them, each carrying all but one of the things a run
    // root this crate cut always carries — because no single one of those is a
    // proof, and a sweep that guessed would destroy work this tool knows nothing
    // about.
    let strangers = [
        (
            "somebody-elses-workspace",
            "its name is not one this crate composes for a run root",
        ),
        (
            "feature-theirs-1a2b-3c4d-0",
            "it holds no run clone this crate would have cut",
        ),
        (
            "feature-borrowed-5e6f-7a8b-1",
            "the repository under it borrows no lender's objects, and every run clone this \
             crate cuts is a shared clone that does",
        ),
    ];
    for (name, _) in &strangers {
        std::fs::create_dir_all(family.join(name).join("worktree")).expect("their directory");
        std::fs::write(family.join(name).join("worktree/build.log"), "output\n")
            .expect("their contents");
    }
    // The second gets no clone at all; the third gets one that borrows nothing,
    // which is a repository anybody can make and no run clone this crate cuts.
    let unshared = family.join(strangers[2].0).join("clone");
    std::fs::create_dir_all(&unshared).expect("their repository");
    fixture.world.git(&unshared, &["init", "-q", "-b", "main"]);

    let report = swept(&fixture, &["--min-age-hours", "0"]);
    for (name, reason) in &strangers {
        let stranger = family.join(name);
        assert!(
            stranger.join("worktree/build.log").is_file(),
            "a directory this verb cannot show it cut is left exactly as it is:\n{report}"
        );
        assert_eq!(
            retained_reason(&report, &stranger),
            format!("its owner cannot be proven: {reason}"),
        );
    }
}

#[test]
fn a_dry_run_reports_what_it_would_reclaim_and_removes_nothing() {
    let fixture = Fixture::local(&local_direct());
    finished_branch(&fixture, "feature/rehearsed");
    publish_branch(&fixture, "feature/rehearsed");
    let run_root = only_run_root(&publications(&fixture.world));
    backdate(&run_root, 72);

    let rehearsed = swept(&fixture, &["--dry-run"]);
    assert!(
        run_root.is_dir(),
        "a rehearsal removes nothing:\n{rehearsed}"
    );
    assert!(
        rehearsed.starts_with("onevcs sweep: would reclaim 1 workspace(s), "),
        "a rehearsal says what it would have done:\n{rehearsed}"
    );
    assert!(
        rehearsed.contains("Nothing was removed: this was a rehearsal."),
        "a rehearsal says it removed nothing:\n{rehearsed}"
    );

    // And the run that is not a rehearsal decides exactly the same directory.
    let swept_for_real = swept(&fixture, &[]);
    assert!(
        !run_root.exists(),
        "the real run reclaims what the rehearsal named:\n{swept_for_real}"
    );
}

#[test]
fn the_age_floor_bounds_what_a_sweep_considers() {
    let fixture = Fixture::local(&local_direct());
    finished_branch(&fixture, "feature/just-landed");
    publish_branch(&fixture, "feature/just-landed");
    let run_root = only_run_root(&publications(&fixture.world));

    // Written moments ago, so the default floor leaves it alone whatever else is
    // true of it.
    let held = swept(&fixture, &[]);
    assert!(run_root.is_dir(), "the default floor retains it:\n{held}");
    assert!(
        retained_reason(&held, &run_root)
            .contains("inside the 24 hour(s) the age floor leaves alone"),
        "the report says the floor is why it was kept:\n{held}"
    );

    // No directory's timestamp moves when a file *inside* it is rewritten, so the age
    // is the newest write anywhere under the run root rather than the newest at its
    // top: a workspace whose every directory looks days old and one of whose files
    // was rewritten a moment ago is one somebody is working in.
    backdate(&run_root, 72);
    let deep = run_root.join("clone/.git/HEAD");
    let held = std::fs::read(&deep).expect("a file the clone already carries");
    std::fs::write(&deep, held).expect("a rewrite deep inside the clone");
    let written_inside = swept(&fixture, &[]);
    assert!(
        run_root.is_dir(),
        "a workspace written inside a moment ago is not a day old:\n{written_inside}"
    );
    assert!(
        retained_reason(&written_inside, &run_root)
            .contains("inside the 24 hour(s) the age floor leaves alone"),
        "and the floor is why it was kept:\n{written_inside}"
    );

    for (floor, window) in [("0.5", "30 minute(s)"), ("1.5", "1 hour(s) 30 minute(s)")] {
        let held = swept(&fixture, &[&format!("--min-age-hours={floor}")]);
        assert!(
            held.contains(&format!(
                "keeping anything written inside the last {window}."
            )),
            "the report states the window it was given:\n{held}"
        );
        assert!(run_root.is_dir(), "and keeps what is inside it:\n{held}");
    }

    // A floor a caller lowered is the same question asked over a wider window.
    let reclaimed = swept(&fixture, &["--min-age-hours", "0"]);
    assert!(
        !run_root.exists(),
        "a floor of nought considers what was written moments ago:\n{reclaimed}"
    );
}

#[test]
fn the_per_run_lifecycle_clones_are_a_family_this_verb_does_not_reach_into() {
    let fixture = Fixture::local(&local_direct());
    // A session's run root, which is the bounded recovery history `session open`
    // keeps so a dead run's branch stays reachable. It is under the identity's own
    // directory rather than under either family this verb reaps — and it is made to
    // look exactly like a workspace this verb would reap, so what saves it is the
    // boundary and nothing else: a session that published leaves a gate verdict
    // under its own run root, and its lease goes when the process does.
    let (token, worktree) = fixture.open(&["--branch", "feature/still-reachable"]);
    fixture.world.commit_file(
        &worktree,
        "one.txt",
        "one\n",
        "feat: work a session published",
    );
    fixture
        .world
        .onevcs()
        .args(["publish", &token])
        .assert()
        .success();
    // …and then worked on past what it published, so its branch holds work nobody has
    // published. A branch that provably held nothing beyond its base would be retired
    // by the finished-branches family, run root and all — which `tests/e2e/retire.rs`
    // holds — and what this journey is about is that a run root is never reaped *as a
    // workspace* however reclaimable it looks.
    fixture.world.commit_file(
        &worktree,
        "two.txt",
        "two\n",
        "feat: work nobody has published yet",
    );
    let lifecycle_root = worktree.parent().expect("a run root").to_path_buf();
    assert!(
        lifecycle_root.join("gate-logs").is_dir() && lifecycle_root.join("clone").is_dir(),
        "the premise: this run root carries everything a reclaimable one carries"
    );
    let runs = lifecycle_root
        .parent()
        .expect("the identity's runs/ directory")
        .to_path_buf();
    backdate(&lifecycle_root, 72);

    let report = swept(&fixture, &["--min-age-hours", "0"]);
    assert!(
        lifecycle_root.is_dir(),
        "nothing under a per-run lifecycle clone root is this verb's to reap:\n{report}"
    );
    assert!(
        report.contains(&format!(
            "  {} — the per-run lifecycle clone root, which `onevcs session open` keeps as a \
             bounded recovery history so a dead run's branch stays reachable; this verb reaps \
             nothing in it as a workspace, and removes a run root only with a branch the \
             finished-branches family retires\n    lifecycle-runs, reached by `onevcs \
             recoverable --repo project`",
            runs.display()
        )),
        "the report names the family it did not examine, why, and who reaches it:\n{report}"
    );
    // And the branch that root exists to keep reachable is still reachable.
    assert!(
        fixture
            .world
            .git(
                &lifecycle_root.join("clone"),
                &["branch", "--list", "feature/still-reachable"]
            )
            .contains("feature/still-reachable"),
        "the run clone the recovery history is for is untouched"
    );
    assert!(
        report.starts_with("onevcs sweep: reclaimed 0 workspace(s), "),
        "and it is not counted as something reclaimed either:\n{report}"
    );
}

#[test]
fn a_state_root_nothing_has_published_from_is_a_sweep_with_nothing_to_do() {
    let fixture = Fixture::local(&local_direct());
    assert!(
        !fixture.world.home().join("workspaces").exists(),
        "the premise: nothing has cut a workspace under this state root yet"
    );

    let report = swept(&fixture, &[]);
    assert!(
        report.starts_with("onevcs sweep: reclaimed 0 workspace(s), 0 bytes, "),
        "a host with nothing to reap says so rather than failing:\n{report}"
    );
    // Every question the report answers is still answered, because a section that
    // disappears when it is empty reads as a section nobody asked.
    for family in ["publications", "recoveries"] {
        assert!(
            report.contains(&format!(
                "  {family} — nothing has cut a run root at {} yet",
                fixture
                    .world
                    .home()
                    .join("workspaces")
                    .join(family)
                    .display()
            )),
            "the report names {family} even where there is none of it:\n{report}"
        );
    }
    for section in [
        "Families not examined:\n  none",
        "Reclaimed:\n  none",
        "Retained:\n  none",
    ] {
        assert!(
            report.contains(section),
            "the report answers every question it owes, with none where there is none:\n{report}"
        );
    }
}

#[test]
fn what_is_under_the_root_and_is_not_a_run_root_is_reported_rather_than_touched() {
    let fixture = Fixture::local(&local_direct());
    let workspaces = fixture.world.home().join("workspaces");
    std::fs::create_dir_all(publications(&fixture.world)).expect("the publications family");
    // Something else's, directly under the root this verb answers for.
    let stray = workspaces.join("notes.txt");
    std::fs::write(&stray, "somebody's notes\n").expect("a stray file");
    // And something that is not a directory where run roots go.
    let not_a_run_root = publications(&fixture.world).join("leftover.log");
    std::fs::write(&not_a_run_root, "output\n").expect("a stray file in the family");

    let report = swept(&fixture, &["--min-age-hours", "0"]);
    assert!(
        stray.is_file() && not_a_run_root.is_file(),
        "neither is touched"
    );
    assert_eq!(
        retained_reason(&report, &not_a_run_root),
        "its owner cannot be proven: it is not a directory, and every run root is one",
    );
    assert!(
        report.contains(&format!(
            "  {} — not a family this verb cuts run roots under",
            stray.display()
        )),
        "the report names what it did not examine, and why:\n{report}"
    );
}

#[test]
fn an_age_floor_no_window_can_hold_is_refused_at_the_boundary() {
    let fixture = Fixture::local(&local_direct());
    // Spelled with `=` so a negative reaches the parser as a value rather than as
    // an option nobody declared, which is a different refusal about a different
    // mistake.
    for value in ["-1", "nan", "inf", "later", ""] {
        fixture
            .world
            .onevcs()
            .args(["sweep", &format!("--min-age-hours={value}")])
            .assert()
            .code(USAGE_ERROR)
            .stderr(predicate::str::contains("--min-age-hours"))
            .stderr(predicate::str::contains("hours"));
    }
}

#[test]
fn a_sweep_whose_registry_this_host_cannot_read_refuses_rather_than_judging_blind() {
    let fixture = Fixture::local(&local_direct());
    finished_branch(&fixture, "feature/landed");
    publish_branch(&fixture, "feature/landed");
    let run_root = only_run_root(&publications(&fixture.world));
    backdate(&run_root, 72);

    // Every workspace this verb reclaims is reclaimed on a landing decided from what
    // this host recorded about the work, and the registry is where that record starts:
    // which repository a run clone belongs to, and where its publication checkout is.
    // A registry nothing can read is therefore not one directory this pass may report
    // and walk past — it is the whole pass having no evidence — and reclaiming on an
    // answer nothing decided is how a workspace holding the only copy of somebody's
    // work goes.
    std::fs::write(fixture.world.home().join("registry.json"), "{not json")
        .expect("a broken registry");
    fixture
        .world
        .onevcs()
        .arg("sweep")
        .assert()
        .code(USAGE_ERROR)
        .stderr(predicate::str::contains("is not JSON"));
    assert!(
        run_root.is_dir(),
        "a sweep that could not decide a landing removes nothing"
    );
}

#[test]
fn a_sweep_whose_rules_are_malformed_refuses_rather_than_judging_blind() {
    let fixture = Fixture::local(&local_direct());
    finished_branch(&fixture, "feature/landed");
    publish_branch(&fixture, "feature/landed");
    let run_root = only_run_root(&publications(&fixture.world));
    backdate(&run_root, 72);

    // The rules name the trailer a landing is recorded under, which is one of the
    // tiers a branch is decided by — so a rules file this host cannot make sense of
    // silently disarms a tier rather than leaving the answer unchanged. It is refused
    // for the same reason the registry is: the operator is told their configuration is
    // broken, rather than handed a sweep that judged without it.
    configure_rules(&fixture.world, "version: 1\nrules: not-a-list\n");
    fixture
        .world
        .onevcs()
        .arg("sweep")
        .assert()
        .code(USAGE_ERROR)
        .stderr(predicate::str::contains("is malformed"));
    assert!(
        run_root.is_dir(),
        "a sweep that could not decide a landing removes nothing"
    );
}

/// Whether a process this journey started is still running.
///
/// Signal nought is the question `kill` answers without doing anything: it reports
/// whether that one process is there. Asked through the same interface the tool
/// signals through, because a directory that has gone says nothing about a process
/// that outlived it.
pub fn still_running(pid: i32) -> bool {
    // SAFETY: `kill` with a positive pid and signal nought delivers nothing and
    // borrows nothing; it answers whether that one process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// A local fixture whose merge path starts a daemon of its own, the way a
/// repository's verification does.
///
/// What the `pre-push` hook starts inherits the hook's working directory — the tree
/// the publishing push is made from, inside the landing's run root — which is what a
/// real Nx daemon inherits and why a run root can be removed while a process goes on
/// holding everything that was in it. Its output goes nowhere, as a daemon's does:
/// one still holding the hook's pipe would keep the push from ever returning. The pid
/// lands under `$HOME`, which the journey's world owns and the hook inherits, and
/// therefore outside the workspace being reclaimed.
///
/// It sleeps far longer than any journey waits for it to go, so a run that observes
/// it gone has observed a stop rather than a process that ran out on its own.
fn a_merge_path_starting_a_daemon(body: &str) -> Fixture {
    let fixture = Fixture::local(&local_direct());
    gated(
        &fixture,
        &format!("{body} >/dev/null 2>&1 </dev/null & echo $! > $HOME/daemon.pid"),
    );
    fixture
}

fn daemon_pid(fixture: &Fixture) -> i32 {
    let pidfile = fixture.world.path("daemon.pid");
    World::until("the gate's daemon has recorded its pid", || {
        std::fs::read_to_string(&pidfile).is_ok_and(|pid| !pid.trim().is_empty())
    });
    std::fs::read_to_string(&pidfile)
        .expect("the daemon's pid")
        .trim()
        .parse()
        .expect("a pid is a number")
}

#[test]
fn reclaiming_a_workspace_stops_the_process_the_publication_left_running() {
    // Unlinking the files a running process holds open frees none of them, so what
    // this asserts is that the process has gone and not only that the directory has.
    let fixture = a_merge_path_starting_a_daemon("sleep 300");
    finished_branch(&fixture, "feature/daemonised");
    publish_branch(&fixture, "feature/daemonised");

    let run_root = only_run_root(&publications(&fixture.world));
    let pid = daemon_pid(&fixture);
    assert!(
        still_running(pid),
        "the premise: the gate left a process running after the publication finished"
    );
    backdate(&run_root, 72);

    // The rehearsal first: it reports the process it would stop and stops nothing,
    // because what a caller wants from a rehearsal is what the real run would decide.
    let rehearsal = swept(&fixture, &["--dry-run"]);
    assert!(
        rehearsal.contains(&format!(
            "and would signal 1 process(es) (pid {pid}) working inside it"
        )),
        "the rehearsal names the process the removal would reach for:\n{rehearsal}"
    );
    assert!(
        run_root.is_dir() && still_running(pid),
        "a rehearsal removes nothing and stops nothing:\n{rehearsal}"
    );

    let report = swept(&fixture, &[]);
    assert!(
        !run_root.exists(),
        "the finished workspace is reclaimed:\n{report}"
    );
    assert!(
        report.contains(&format!(
            "after signalling 1 process(es) (pid {pid}) that then let it go"
        )),
        "the report says what it signalled beside what it freed:\n{report}"
    );
    // The sweep does not return until what it signalled has stopped holding the run
    // root, so this is asked rather than waited for — bounded only because a pid the
    // kernel has not reaped yet still answers a signal of nought.
    World::until("the process the publication left running has gone", || {
        !still_running(pid)
    });
}

#[test]
fn a_process_that_will_not_take_the_first_signal_is_ended_before_the_workspace_goes() {
    // A daemon is asked to stop before it is stopped, so that one with a socket and a
    // lock file of its own can put them down. One that does not answer is not left
    // running: it is the whole of what makes the removal a reclamation.
    let fixture =
        a_merge_path_starting_a_daemon("sh -c 'trap \"\" TERM; touch $HOME/trapped; sleep 300'");
    finished_branch(&fixture, "feature/stubborn");
    publish_branch(&fixture, "feature/stubborn");

    let run_root = only_run_root(&publications(&fixture.world));
    let pid = daemon_pid(&fixture);
    // Said by the daemon itself, after the trap is installed and before it sleeps: a
    // journey that only waited for the pid to exist could signal a shell still
    // parsing, and would pass having exercised nothing but the first signal.
    let trapped = fixture.world.path("trapped");
    World::until("the daemon has installed its handler", || trapped.exists());
    backdate(&run_root, 72);

    let report = swept(&fixture, &[]);
    assert!(
        !run_root.exists(),
        "a workspace whose daemon ignored the first signal is still reclaimed:\n{report}"
    );
    assert!(
        report.contains("after signalling ") && report.contains(&format!("pid {pid}")),
        "the report names the daemon it signalled — the shell holding the trap, and the \
         sleep under it, are both working in there:\n{report}"
    );
    World::until("the daemon that ignored the first signal has gone", || {
        !still_running(pid)
    });
}

#[test]
fn an_operator_sweeping_from_inside_a_workspace_is_not_stopped_by_their_own_sweep() {
    // A process is named by its working directory being inside the run root, and a
    // shell somebody left in one answers that description exactly. It is not a daemon
    // and it is not this verb's to end, so the sweep is run *from* the workspace it
    // reclaims and the shell that ran it has to come back.
    let fixture = Fixture::local(&local_direct());
    finished_branch(&fixture, "feature/stood-in");
    publish_branch(&fixture, "feature/stood-in");
    let run_root = only_run_root(&publications(&fixture.world));
    backdate(&run_root, 72);

    let assert = fixture
        .world
        .shell(&format!(
            "cd {worktree} && onevcs sweep && echo the-shell-came-back",
            worktree = run_root.join("worktree").to_string_lossy(),
        ))
        .assert()
        .success();
    let printed = String::from_utf8(assert.get_output().stdout.clone()).expect("UTF-8");
    assert!(
        printed.contains("the-shell-came-back"),
        "the shell the sweep was run from outlives it:\n{printed}"
    );
    assert!(
        !run_root.exists(),
        "and the workspace it was standing in was still reclaimed:\n{printed}"
    );
}

#[test]
fn a_workspace_whose_branch_the_base_already_carries_takes_no_place_in_the_bound() {
    // Work that never reached the origin is not the same as a branch carrying commits
    // no origin ref names. Publication squashes, so a branch of two commits lands as
    // one it is not an ancestor of and keeps both of them for ever — and reading that
    // as unpublished work would keep every finished workspace on the disk.
    let fixture = Fixture::local(&local_direct());
    let (token, worktree) = fixture.open(&["--branch", "feature/two-commits"]);
    for (file, subject) in [
        ("a.txt", "feat: the first half"),
        ("b.txt", "feat: the second"),
    ] {
        fixture.world.commit_file(&worktree, file, "one\n", subject);
    }
    fixture
        .world
        .onevcs()
        .args(["session", "close", &token])
        .assert()
        .success();
    publish_branch(&fixture, "feature/two-commits");

    let run_root = only_run_root(&publications(&fixture.world));
    assert_eq!(
        fixture
            .world
            .git(
                &run_root.join("clone"),
                &[
                    "rev-list",
                    "--count",
                    "feature/two-commits",
                    "--not",
                    "--remotes=origin",
                ],
            )
            .trim(),
        "2",
        "the premise: what landed is a squash, so the branch keeps commits no origin \
         ref names"
    );
    backdate(&run_root, 72);

    let report = swept(&fixture, &[]);
    assert!(
        !run_root.exists(),
        "a workspace whose branch the base already carries is spent, whatever its own \
         commits are:\n{report}"
    );
    assert_eq!(
        fixture.origin_log().len(),
        2,
        "and what it landed is on the base"
    );
}

#[test]
fn the_workspaces_holding_work_no_origin_has_are_bounded_and_the_oldest_beyond_it_goes() {
    // The failure history an operator reads is the recent one, and its preserved gate
    // logs go when it does.
    let fixture = Fixture::local(&local_direct());
    gated(&fixture, "exit 1");
    let branches = [
        "feature/oldest",
        "feature/older",
        "feature/newer",
        "feature/newest",
    ];
    let mut roots: Vec<PathBuf> = Vec::new();
    for branch in branches {
        finished_branch(&fixture, branch);
        // 1 is the contract's code for a gate that rejected the change.
        left_behind(&fixture, "publish-branch", branch, 1);
        let cut: Vec<PathBuf> = run_roots(&publications(&fixture.world))
            .into_iter()
            .filter(|root| !roots.contains(root))
            .collect();
        let [root] = cut.as_slice() else {
            panic!("one publication cuts one run root, not {cut:?}");
        };
        roots.push(root.clone());
    }
    // Aged past the floor and apart from each other, because what the bound keeps is
    // the *most recently written* — a fact about the workspace's own clock rather
    // than about the order the directories happen to sort in.
    for (index, root) in roots.iter().enumerate() {
        backdate(root, 100 - index as u64 * 10);
    }
    let [oldest, older, newer, newest] = roots.as_slice() else {
        panic!("four publications cut four run roots: {roots:?}");
    };
    assert!(
        oldest.join("gate-logs").is_dir(),
        "the premise: every one of them holds the verdict that turned it down"
    );

    let report = swept(&fixture, &[]);
    for kept in [older, newer, newest] {
        assert!(
            kept.is_dir(),
            "{} is one of the three newest workspaces holding unlanded work:\n{report}",
            kept.display()
        );
        assert!(
            retained_reason(&report, kept).contains("its clone holds work no origin has on"),
            "the report says what it kept it for:\n{report}"
        );
    }
    assert!(
        !oldest.exists(),
        "the fourth-newest is beyond the bound and goes:\n{report}"
    );
    assert!(
        report.starts_with("onevcs sweep: reclaimed 1 workspace(s), "),
        "one of the four was reclaimed:\n{report}"
    );
    // The work itself is not what was kept or lost here: every one of those branches
    // is still in the checkout the publication read it out of.
    for branch in branches {
        assert!(
            fixture
                .world
                .git(&fixture.checkout, &["branch", "--list", branch])
                .contains(branch),
            "the branch {branch} outlives the workspace that failed to land it"
        );
    }
}

#[test]
fn a_landing_reclaims_the_workspaces_the_landings_before_it_left_behind() {
    // Nobody types `onevcs sweep` in this journey: the landing is what enforces the
    // rule, over its own family, as it cuts the next run root.
    let fixture = Fixture::local(&local_direct());
    finished_branch(&fixture, "feature/first");
    publish_branch(&fixture, "feature/first");
    let spent = only_run_root(&publications(&fixture.world));

    // A second landing, and the workspace of the first is still inside the age floor
    // — the evidence a publication leaves is not taken from under an operator who has
    // not read it yet.
    finished_branch(&fixture, "feature/second");
    publish_branch(&fixture, "feature/second");
    assert!(
        spent.is_dir(),
        "a workspace written minutes ago is inside the floor, whoever is asking"
    );

    // Aged past it, the next landing is what removes it — one that releases its own
    // build output as it ends, so what it leaves is its evidence.
    backdate(&spent, 72);
    finished_branch(&fixture, "feature/third");
    publish_branch_released(&fixture, "feature/third");
    assert!(
        !spent.exists(),
        "the landing enforced the retention rule over its own family"
    );
    assert_eq!(
        run_roots(&publications(&fixture.world)).len(),
        2,
        "what the landing left is the two workspaces the floor still covers"
    );
    assert_eq!(
        fixture.origin_log().len(),
        4,
        "and all three landings reached the base"
    );
}

/// Recover an interrupted branch, leaving the whole run root that recovery cut behind.
fn recover_branch(fixture: &Fixture, branch: &str) {
    left_behind(fixture, "recover", branch, 0);
}

#[test]
fn a_recovery_enforces_the_rule_over_its_own_family_and_not_the_publications() {
    // Both branch-keyed verbs cut run roots and both enforce the rule, each over the
    // family it cuts under — a recovery reaching into `publications` would be reaping
    // a family it knows nothing about having just made.
    let fixture = Fixture::local(&local_direct());
    // A recovery attests that what stopped was verified after all, so the identity
    // needs something on its merge path that could have verified it.
    gated(&fixture, "exit 0");
    finished_branch(&fixture, "feature/published");
    publish_branch(&fixture, "feature/published");
    let publication = only_run_root(&publications(&fixture.world));

    interrupted_branch(&fixture, "feature/stopped");
    recover_branch(&fixture, "feature/stopped");
    let recovered = only_run_root(&recoveries(&fixture.world));

    // Both dead by the clock, and the recovery that follows answers for one of them.
    backdate(&publication, 72);
    backdate(&recovered, 72);
    interrupted_branch(&fixture, "feature/stopped-again");
    recover_branch(&fixture, "feature/stopped-again");
    assert!(
        !recovered.exists(),
        "the recovery reclaimed the workspace the recovery before it left behind"
    );
    assert!(
        publication.is_dir(),
        "and left the publications family to the verb that cuts under it"
    );

    // Which that verb then does, on its own next landing.
    finished_branch(&fixture, "feature/published-again");
    publish_branch(&fixture, "feature/published-again");
    assert!(
        !publication.exists(),
        "the publication family is reclaimed by the verb that fills it"
    );
}

#[test]
fn a_landing_stops_the_daemon_the_landing_before_it_left_running() {
    // The incident itself: a host publishing all day, each gate leaving a daemon
    // behind, and nobody running a sweep. What reclaims the disk is the next landing,
    // and reclaiming means the process too.
    let fixture = a_merge_path_starting_a_daemon("sleep 300");
    finished_branch(&fixture, "feature/one");
    publish_branch(&fixture, "feature/one");
    let earlier = only_run_root(&publications(&fixture.world));
    let daemon = daemon_pid(&fixture);
    assert!(
        still_running(daemon),
        "the premise: the gate left it running"
    );
    backdate(&earlier, 72);

    finished_branch(&fixture, "feature/two");
    publish_branch(&fixture, "feature/two");
    assert!(
        !earlier.exists(),
        "the landing reclaimed the workspace before it"
    );
    World::until(
        "the daemon the earlier landing left running has gone",
        || !still_running(daemon),
    );
    // And the landing that did the reclaiming left its own daemon alone: what is
    // stopped is what a *reclaimed* workspace was holding, never what is live.
    assert!(
        still_running(daemon_pid(&fixture)),
        "this landing's own daemon is working in a workspace nothing has reclaimed"
    );
}

#[test]
fn a_landing_applies_the_same_bound_to_the_workspaces_holding_work_no_origin_has() {
    // The bound is the rule's, not the verb's: a host that never runs `onevcs sweep`
    // keeps the same failure history and no more of it.
    let fixture = Fixture::local(&local_direct());
    gated(&fixture, "exit 1");
    let mut roots: Vec<PathBuf> = Vec::new();
    for branch in ["feature/a", "feature/b", "feature/c", "feature/d"] {
        finished_branch(&fixture, branch);
        // 1 is the contract's code for a gate that rejected the change.
        left_behind(&fixture, "publish-branch", branch, 1);
        let cut: Vec<PathBuf> = run_roots(&publications(&fixture.world))
            .into_iter()
            .filter(|root| !roots.contains(root))
            .collect();
        let [root] = cut.as_slice() else {
            panic!("one publication cuts one run root, not {cut:?}");
        };
        roots.push(root.clone());
    }
    for (index, root) in roots.iter().enumerate() {
        backdate(root, 100 - index as u64 * 10);
    }

    // A fifth landing, which enforces the rule as it cuts its own workspace — before
    // the gate this identity's rules turn every one of them down with, because the
    // rule is about the workspaces already there and not about how this one ends.
    finished_branch(&fixture, "feature/e");
    fixture
        .world
        .onevcs()
        .args([
            "publish-branch",
            "feature/e",
            "--repo",
            &fixture.checkout.to_string_lossy(),
        ])
        .assert()
        .code(1);
    let [oldest, older, newer, newest] = roots.as_slice() else {
        panic!("four refused publications cut four run roots: {roots:?}");
    };
    assert!(
        !oldest.exists(),
        "the landing bounded the failure history it found"
    );
    for kept in [older, newer, newest] {
        assert!(
            kept.is_dir(),
            "{} is one of the three newest workspaces holding unlanded work",
            kept.display()
        );
    }
}

#[test]
fn a_landing_never_reclaims_a_workspace_somebody_holds_the_lease_on() {
    let fixture = Fixture::local(&local_direct());
    // A first landing, so that every lock a landing takes other than its own run
    // root's already exists — which is what makes the next one identifiable.
    finished_branch(&fixture, "feature/warm");
    publish_branch(&fixture, "feature/warm");
    let warm = only_run_root(&publications(&fixture.world));

    // llmlint: ignore-block[tests_mirror_real_usage] no verb holds an occupancy lease
    // across time — a landing takes it, publishes, and releases it as the process
    // exits — so there is no command to run that leaves a run root occupied for the
    // length of a journey. The lease is found the only way anything can find it, by
    // what appeared when the landing took it, it is held in the *shared* mode a
    // landing holds it in, and the real binary then meets it. The other half of this
    // question — a landing genuinely in flight — is
    // `a_publication_somebody_is_still_making_is_retained_and_nothing_about_it_is_terminated`.
    finished_branch(&fixture, "feature/occupied");
    let before = fixture.world.locks();
    publish_branch(&fixture, "feature/occupied");
    let taken: Vec<_> = fixture.world.locks().difference(&before).cloned().collect();
    assert!(
        !taken.is_empty(),
        "a landing takes a lease on the run root it cuts"
    );
    let occupied = run_roots(&publications(&fixture.world))
        .into_iter()
        .find(|root| root != &warm)
        .expect("the second landing's run root");
    // Every lease that landing took, rather than one picked out of them: a lock is
    // named after a digest of what it guards, so which of them is the run root's is
    // not something a journey may recompute without becoming a second source for that
    // name. The other is that landing's merge-queue ticket — finished, and keyed by an
    // id nothing ever claims twice — so holding it changes nothing below.
    let occupants: Vec<std::fs::File> = taken
        .iter()
        .map(|lock| World::occupy_shared(lock))
        .collect();
    // llmlint: ignore-end[tests_mirror_real_usage]

    // Both are dead by the clock and spent by their content, so the lease is the only
    // thing standing between the occupied one and the rule.
    backdate(&warm, 72);
    backdate(&occupied, 72);
    finished_branch(&fixture, "feature/next");
    publish_branch(&fixture, "feature/next");
    assert!(
        !warm.exists(),
        "the workspace nobody is inside is reclaimed by the landing"
    );
    assert!(
        occupied.is_dir(),
        "a workspace whose occupancy lease is held is never reclaimed out from under it"
    );

    // And with the lease released, the same run root under the same clock goes: what
    // decided was the lease and nothing about its age or its name.
    drop(occupants);
    finished_branch(&fixture, "feature/last");
    publish_branch(&fixture, "feature/last");
    assert!(
        !occupied.exists(),
        "released, the workspace the lease was protecting is reclaimed like any other"
    );
}

#[test]
fn a_landing_says_so_when_the_family_it_would_reclaim_cannot_be_listed() {
    // The other way the pass does not happen: a family this user may write into and
    // may not list. The landing has a directory to cut and nothing it can judge, and
    // saying nothing would leave the disk filling with no word anywhere.
    let fixture = Fixture::local(&local_direct());
    finished_branch(&fixture, "feature/before");
    publish_branch(&fixture, "feature/before");
    let family = publications(&fixture.world);
    let readable = std::fs::metadata(&family)
        .expect("the family")
        .permissions();
    std::fs::set_permissions(&family, std::fs::Permissions::from_mode(0o300))
        .expect("a family this user may write into and may not list");

    finished_branch(&fixture, "feature/after");
    let assert = fixture
        .world
        .onevcs()
        .args([
            "publish-branch",
            "feature/after",
            "--repo",
            &fixture.checkout.to_string_lossy(),
        ])
        .assert()
        .success();
    let diagnosis = String::from_utf8(assert.get_output().stderr.clone()).expect("UTF-8");
    std::fs::set_permissions(&family, readable).expect("the family is listable again");
    assert!(
        diagnosis.contains("could not be reclaimed before this landing")
            && diagnosis.contains("cannot read this family of run roots"),
        "the landing says which family it could not judge:\n{diagnosis}"
    );
    assert_eq!(
        run_roots(&family).len(),
        2,
        "and both landings have their workspace"
    );
    assert_eq!(fixture.origin_log().len(), 3, "and both reached the base");
}

#[test]
fn a_landing_says_so_when_the_retention_rule_could_not_run_and_lands_anyway() {
    // A landing refused because somebody else's leftovers could not be judged is the
    // failure this rule exists to prevent, so it says what it could not do and
    // publishes.
    let fixture = Fixture::local(&local_direct());
    // A first landing, so that the merge queue's own locks are already there and the
    // ones the next landing adds are its own: its run root's lease, and the queue
    // ticket it will have finished with.
    finished_branch(&fixture, "feature/warm");
    publish_branch(&fixture, "feature/warm");
    let warm = only_run_root(&publications(&fixture.world));

    // A workspace that is spent and dead, named so that it is judged *before* the one
    // nothing can ask about: what a pass reclaims before it fails is reclaimed, and a
    // rule that gave that back on the way out would leave the disk to whichever
    // leftover happened to sort last.
    finished_branch(&fixture, "feature/aaa-spent");
    publish_branch(&fixture, "feature/aaa-spent");
    let spent = run_roots(&publications(&fixture.world))
        .into_iter()
        .find(|root| root != &warm)
        .expect("the spent landing's run root");

    finished_branch(&fixture, "feature/zzz-unaskable");
    let before = fixture.world.locks();
    publish_branch(&fixture, "feature/zzz-unaskable");
    let earlier = run_roots(&publications(&fixture.world))
        .into_iter()
        .find(|root| root != &warm && root != &spent)
        .expect("the unaskable landing's run root");
    assert!(
        spent < earlier,
        "the premise: the workspace that can be judged is judged first"
    );
    backdate(&spent, 72);
    backdate(&earlier, 72);

    // The leases that landing took, made unopenable — a state root this user may no
    // longer ask about the occupancy of. Both, for the reason the journey above holds
    // both: which of them guards the run root is a digest, not something to recompute.
    let taken: Vec<PathBuf> = fixture.world.locks().difference(&before).cloned().collect();
    let restore: Vec<(PathBuf, std::fs::Permissions)> = taken
        .iter()
        .map(|lock| {
            let permissions = std::fs::metadata(lock).expect("a lease").permissions();
            std::fs::set_permissions(lock, std::fs::Permissions::from_mode(0o000))
                .expect("a lease this user may not open");
            (lock.clone(), permissions)
        })
        .collect();

    finished_branch(&fixture, "feature/later");
    let assert = fixture
        .world
        .onevcs()
        .args([
            "publish-branch",
            "feature/later",
            "--repo",
            &fixture.checkout.to_string_lossy(),
        ])
        .assert()
        .success();
    let diagnosis = String::from_utf8(assert.get_output().stderr.clone()).expect("UTF-8");
    for (lock, permissions) in restore {
        std::fs::set_permissions(&lock, permissions).expect("the leases are restored");
    }
    assert!(
        diagnosis.contains(
            "onevcs: warning: the publications workspaces could not be reclaimed before this \
             landing:"
        ) && diagnosis.contains("`onevcs sweep` reports what it kept and why"),
        "the landing says what it could not reclaim, and where the rest is reported:\n{diagnosis}"
    );
    assert!(
        earlier.is_dir(),
        "the workspace nothing could ask about is kept"
    );
    assert!(
        !spent.exists(),
        "and what the pass reclaimed before it met that one stays reclaimed"
    );
    assert_eq!(
        fixture.origin_log().len(),
        5,
        "and every landing reached the base"
    );

    // Askable again, the same workspace under the same clock goes — so what the
    // warning was about was the housekeeping and never the publication.
    finished_branch(&fixture, "feature/last");
    publish_branch(&fixture, "feature/last");
    assert!(
        !earlier.exists(),
        "the workspace the refused lease protected is reclaimed once it can be judged"
    );
}

#[test]
fn a_session_record_with_nothing_left_behind_it_is_reaped_under_the_same_age_floor() {
    // The other litter this verb reaps. A record of a session nobody owns any more,
    // with nothing working in its run root and nothing on its branch the origin does
    // not already have, is a file nothing will ever read again — and nothing had ever
    // removed one. It is reaped here rather than by `onevcs session holders`, which is
    // an interlock a consumer runs on every launch: a read that deleted made that
    // caller the one performing the deletion.
    let fixture = Fixture::local(&local_direct());
    let (token, _) = fixture.open(&["--branch", "feature/nothing-behind"]);
    fixture
        .world
        .onevcs()
        .args(["session", "close", &token])
        .assert()
        .success();
    let record = fixture
        .world
        .home()
        .join("sessions")
        .join(format!("{token}.json"));
    assert!(record.is_file(), "the premise: the record is on disk");
    let named = format!(
        "{} — the session {token} on {:?}, ",
        record.display(),
        "feature/nothing-behind"
    );

    // Inside the floor every directory here is kept inside, it is kept too, and for
    // the same reason: a record written a minute ago belongs to a session a dispatch
    // is about to be handed.
    let kept = swept(&fixture, &[]);
    assert!(
        kept.contains(&format!("{named}kept: it was written ")),
        "a fresh record is kept with the floor as its reason:\n{kept}"
    );
    assert!(record.is_file());

    // A rehearsal past the floor says what it would do and does none of it.
    let rehearsed = swept(&fixture, &["--dry-run", "--min-age-hours", "0"]);
    assert!(
        rehearsed.contains(&format!("{named}would be forgotten")),
        "the rehearsal says what the real run would take:\n{rehearsed}"
    );
    assert!(record.is_file(), "and a rehearsal removes nothing");

    // …and the run that is not a rehearsal takes it.
    let done = swept(&fixture, &["--min-age-hours", "0"]);
    assert!(
        done.contains(&format!("{named}forgotten")),
        "the sweep names the record it forgot:\n{done}"
    );
    assert!(!record.exists(), "and the record is gone");

    // Asked again, the section is answered rather than absent: a section that
    // disappears when it is empty reads as a section nobody asked.
    let after = swept(&fixture, &["--min-age-hours", "0"]);
    assert!(
        after.contains("Session records with nothing left behind them:\n  none"),
        "the empty answer is still an answer:\n{after}"
    );
}

#[test]
fn a_record_whose_run_root_is_entered_while_the_sweep_is_under_way_is_kept() {
    // What a sweep deletes on is asked as it reaches each record. An answer taken as its
    // pass began would forget the session a dispatch has started working in since.
    let fixture = Fixture::local(&local_direct());
    let mut opened = [
        fixture.open(&["--branch", "feature/one"]),
        fixture.open(&["--branch", "feature/two"]),
    ];
    // A pass takes the records in token order.
    opened.sort();
    let [(first, first_tree), (second, second_tree)] = opened;
    let record = |token: &str| fixture.world.home().join(format!("sessions/{token}.json"));

    // The real git, held at the first question asked in the first session's worktree: the
    // pass is under way by then and has not reached the second.
    let (reached, go) = (fixture.world.path("reached"), fixture.world.path("go"));
    let bin = fixture.world.path("holding");
    std::fs::create_dir(&bin).expect("a directory");
    let path = std::env::var("PATH").expect("a PATH");
    let script = format!(
        "#!/bin/sh\nPATH='{path}'\ncase \"$PWD $*\" in\n*'{tree}'*)\n  : > '{reached}'\n  \
         while [ ! -e '{go}' ]; do sleep 0.02; done ;;\nesac\nexec git \"$@\"\n",
        tree = first_tree.display(),
        reached = reached.display(),
        go = go.display(),
    );
    std::fs::write(bin.join("git"), script).expect("the held git");
    std::fs::set_permissions(bin.join("git"), std::fs::Permissions::from_mode(0o755))
        .expect("a program");
    let mut sweeping = fixture
        .world
        .onevcs_std()
        .args(["sweep", "--min-age-hours", "0"])
        .env("PATH", format!("{}:{path}", bin.display()))
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("the sweep runs");
    World::until("the sweep has reached the first record", || {
        let ended = sweeping.try_wait().expect("the sweep is askable");
        assert!(ended.is_none(), "the sweep ended first: {ended:?}");
        reached.exists()
    });
    let dispatch = crate::lifecycle::working_in(&second_tree);
    std::fs::write(&go, "").expect("the sweep goes on");
    let report = sweeping.wait_with_output().expect("the sweep ends");
    let kept = record(&second).is_file();
    crate::lifecycle::stop(dispatch);

    assert!(report.status.success());
    let report = String::from_utf8(report.stdout).expect("the report is UTF-8");
    assert!(
        kept && !report.contains(&second),
        "a session entered since the pass began is not litter:\n{report}"
    );
    assert!(
        report.contains(&first) && !record(&first).exists(),
        "the premise: the pass was forgetting records nobody is behind:\n{report}"
    );
}

#[test]
fn a_session_record_whose_work_is_still_only_in_its_own_worktree_is_never_reaped() {
    // The record this verb must never take. `onevcs session open` prints a token and
    // exits, so a session opened from the command line has no owner process from that
    // instant — and the agent handed its worktree may not have committed anything
    // yet, which is exactly the state with the least protection. `session close` is
    // what preserves such a tree onto a branch, and a session whose record is gone can
    // no longer be closed.
    let fixture = Fixture::local(&local_direct());
    let (token, worktree) = fixture.open(&["--branch", "feature/half-written"]);
    std::fs::write(worktree.join("in-progress.txt"), "half-written\n")
        .expect("the agent is working in the worktree it was handed");
    let record = fixture
        .world
        .home()
        .join("sessions")
        .join(format!("{token}.json"));

    let report = swept(&fixture, &["--min-age-hours", "0"]);
    assert!(
        !report.contains(&token),
        "a session with an uncommitted tree behind it is not a record with nothing \
         behind it:\n{report}"
    );
    assert!(record.is_file());
    assert_eq!(
        std::fs::read_to_string(worktree.join("in-progress.txt")).ok(),
        Some("half-written\n".to_owned()),
        "and the work in its worktree is where it was left"
    );

    // Surviving as a file is not the claim; surviving as a session is. The work
    // reaches its branch, which is what a record the sweep had taken could not do.
    fixture.world.commit_file(
        &worktree,
        "in-progress.txt",
        "finished\n",
        "feat: work made while a sweep ran beside it",
    );
    fixture
        .world
        .onevcs()
        .args(["session", "close", &token])
        .assert()
        .success();
    assert!(
        fixture
            .world
            .git(
                &fixture.checkout,
                &["branch", "--list", "feature/half-written"]
            )
            .contains("feature/half-written"),
        "the work it made is handed back on its branch"
    );
}

/// A complete branch of the local fixture carrying one named change, handed back by
/// a session that closed without publishing.
///
/// The subject is the journey's rather than this helper's, because what a landing of
/// a branch would be *called* is one of the things history says about whether it
/// landed: the base having already taken a change under that very subject is the last
/// thing history has to say, and it is what makes a landing undecidable rather than
/// absent.
fn branch_carrying(fixture: &Fixture, branch: &str, file: &str, subject: &str) {
    let (token, worktree) = fixture.open(&["--branch", branch]);
    fixture.world.commit_file(&worktree, file, "one\n", subject);
    fixture
        .world
        .onevcs()
        .args(["session", "close", &token])
        .assert()
        .success();
}

/// Publish a branch the repository's own verifier turns down, leaving the run root
/// and the verdict recorded under it behind.
fn rejected_publish_branch(fixture: &Fixture, branch: &str) {
    // 1 is the contract's code for a gate that rejected the change.
    left_behind(fixture, "publish-branch", branch, 1);
}

/// Every run root under either family, and the branch its publication was about.
///
/// Read off the worktree that publication cut, which git has that branch checked out
/// in — asked of git rather than taken off the run root's own name, because the name
/// carries a *slug* and two branches can share one.
fn run_roots_by_branch(fixture: &Fixture) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    for family in [publications(&fixture.world), recoveries(&fixture.world)] {
        for run_root in run_roots(&family) {
            let worktree = run_root.join("worktree");
            if !worktree.is_dir() {
                continue;
            }
            let branch = fixture
                .world
                .git(&worktree, &["rev-parse", "--abbrev-ref", "HEAD"])
                .trim()
                .to_owned();
            found.push((run_root, branch));
        }
    }
    found
}

/// Every branch `onevcs recoverable` offers for recovery right now, and the commit
/// the copy it answered about stands at.
///
/// The commit as well as the name, because a name in two repositories is two copies
/// and this crate treats them as two: a copy whose work the base carries and a copy
/// still holding commits nobody published wear one name and are not one piece of work.
fn offered_for_recovery(fixture: &Fixture) -> Vec<(String, String)> {
    let assert = fixture
        .world
        .onevcs()
        .args(["recoverable", "--json"])
        .assert()
        .success();
    let rows: serde_json::Value = serde_json::from_slice(&assert.get_output().stdout)
        .expect("`recoverable --json` prints one JSON document");
    rows.as_array()
        .expect("an array of rows")
        .iter()
        .map(|row| {
            let branch = row["branch"]["branch"]
                .as_str()
                .expect("every row names its branch");
            let checkout = Path::new(
                row["checkout"]
                    .as_str()
                    .expect("every row names the copy it answered about"),
            );
            (branch.to_owned(), tip_of(fixture, checkout, branch))
        })
        .collect()
}

/// The commit one repository holds a branch at.
fn tip_of(fixture: &Fixture, repo: &Path, branch: &str) -> String {
    fixture
        .world
        .git(repo, &["rev-parse", &format!("refs/heads/{branch}")])
        .trim()
        .to_owned()
}

/// What one row says became of a branch's work, or `None` where no row names it.
fn landing_reported_for(fixture: &Fixture, branch: &str) -> Option<String> {
    let assert = fixture
        .world
        .onevcs()
        .args(["recoverable", "--all", "--json"])
        .assert()
        .success();
    let rows: serde_json::Value = serde_json::from_slice(&assert.get_output().stdout)
        .expect("`recoverable --all --json` prints one JSON document");
    rows.as_array()
        .expect("an array of rows")
        .iter()
        .find(|row| row["branch"]["branch"] == branch)
        .map(|row| {
            row["landed"]["state"]
                .as_str()
                .expect("every row says what became of the work")
                .to_owned()
        })
}

/// What a sweep decided about one run root, where it reached the landing question at
/// all.
///
/// A workspace kept for being fresh, occupied, or ungated was never asked whether its
/// branch landed — the cheaper questions retained it first — so those answer `None`
/// and are no evidence either way about a branch.
#[derive(Debug, PartialEq, Eq)]
enum Decided {
    /// Its clone holds nothing left to publish.
    NothingLeft,
    /// Its clone holds work no origin has, named.
    HoldsWork,
}

fn decided_about(report: &str, run_root: &Path) -> Option<Decided> {
    let opens = format!("  {} — ", run_root.display());
    let mut section = "";
    for line in report.lines() {
        if !line.starts_with("  ") {
            section = line;
            continue;
        }
        if !line.starts_with(&opens) {
            continue;
        }
        return match (section, &line[opens.len()..]) {
            ("Reclaimed:", _) => Some(Decided::NothingLeft),
            ("Retained:", why) if why.starts_with("its clone holds work no origin has on") => {
                Some(Decided::HoldsWork)
            }
            _ => None,
        };
    }
    None
}

/// How many workspaces holding work the rule keeps, as the report itself states it.
///
/// Read out of the report rather than restated here: it is the crate's own number, and
/// a second copy of it in a test is exactly the drift that having one source prevents.
/// A report stating none kept nothing for holding work at all, so the bound cannot
/// have reclaimed anything either.
fn bound_stated(report: &str) -> Option<usize> {
    report.lines().find_map(|line| {
        let (_, tail) = line.split_once("and it is one of the ")?;
        let (number, _) = tail.split_once(' ')?;
        number.parse().ok()
    })
}

/// The one rule `sweep` and `recoverable` may never break: they answer the same
/// question about one piece of work, so work the report offers for recovery and the
/// retention rule calls finished — or the reverse — is a tree this refuses.
///
/// `sweep::unpublished_work`'s own doc comment forbids that divergence outright, and
/// nothing detected it: the evidence tiers were added to `vcs::collect` and not to the
/// retention rule, which left a branch a recorded landing settles being retained on a
/// comparison of content that cannot see the record. So the check is asked of the two
/// real reports, through the real binary, over whatever run roots the tree holds.
///
/// **Two directions, and they are not the same assertion.** A workspace retained for
/// holding unpublished work is checked by *name*: if this host is keeping a directory
/// because work on that branch is unpublished, a listing that drops the branch as
/// landed is false whichever copy it read. A workspace *reclaimed* is checked by name
/// and commit together, because a name in two repositories is two copies and this
/// crate treats them as two — a spent copy of a name whose work the base carries is
/// reclaimable while another copy still holding commits nobody published is offered,
/// and both answers are true.
///
/// The sweep is a rehearsal, so asking removes nothing and the answer is the one the
/// real run would take. And the premise the reclaim direction needs is asserted rather
/// than assumed: past the bound the rule keeps, the oldest workspace holding work is
/// reclaimed *because of the bound* rather than because anything decided its branch
/// landed, and a reclaim would then be no evidence about a landing at all.
fn the_two_reports_answer_one_piece_of_work_one_way(fixture: &Fixture) {
    let report = swept(fixture, &["--dry-run"]);
    let offered = offered_for_recovery(fixture);
    let roots = run_roots_by_branch(fixture);
    let holding = roots
        .iter()
        .filter(|(run_root, _)| decided_about(&report, run_root) == Some(Decided::HoldsWork))
        .count();
    if let Some(bound) = bound_stated(&report) {
        assert!(
            holding < bound,
            "the premise: fewer workspaces hold work than the bound keeps, so a reclaim here \
             is the landing decision and never the bound:\n{report}"
        );
    }
    for (run_root, branch) in roots {
        let Some(decided) = decided_about(&report, &run_root) else {
            continue;
        };
        let tip = tip_of(fixture, &run_root.join("clone"), &branch);
        let says = match decided {
            // By name: something on this branch is unpublished, so a listing that
            // drops the branch entirely has dropped it.
            Decided::HoldsWork => offered.iter().any(|(named, _)| *named == branch),
            // By name and commit: this exact copy is what was called finished.
            Decided::NothingLeft => offered
                .iter()
                .any(|(named, at)| *named == branch && *at == tip),
        };
        assert_eq!(
            decided == Decided::HoldsWork,
            says,
            "the retention rule and the recovery listing disagree about {branch} at {tip}: the \
             sweep decided {decided:?} about {run_root}, and `onevcs recoverable` {said} it. One \
             of those two answers is false.\n{report}\noffered: {offered:?}",
            run_root = run_root.display(),
            said = match says {
                true => "offers",
                false => "does not offer",
            },
        );
    }
}

#[test]
fn the_retention_rule_and_the_recovery_listing_answer_one_branch_one_way() {
    // Three branches, one of each answer history can give, and both reports asked
    // about all three. The landed one is the row that used to be wrong in both
    // places at once: publication squashes, so its clone keeps commits no origin ref
    // names for ever, and a rule reading that as unpublished work keeps the workspace
    // while the report beside it offers the same finished work for recovery.
    let fixture = Fixture::local(&local_direct());
    // The subject two of these branches share. The base taking a change under it is
    // the last thing history has to say about a landing nothing recorded, and it is
    // what makes one of the three undecidable rather than absent.
    let shared = "feat: the change made twice";

    // Until the verifier is replaced below, every publication is turned down: what it
    // leaves is a run root with a verdict recorded under it and nothing on the base.
    gated(&fixture, "exit 1");
    branch_carrying(&fixture, "feature/undecided", "undecided.txt", shared);
    rejected_publish_branch(&fixture, "feature/undecided");
    branch_carrying(
        &fixture,
        "feature/unlanded",
        "unlanded.txt",
        "feat: the change nobody landed",
    );
    rejected_publish_branch(&fixture, "feature/unlanded");

    // …and now one that lands, under the subject the first of them shares.
    gated(&fixture, "exit 0");
    branch_carrying(&fixture, "feature/landed", "landed.txt", shared);
    publish_branch(&fixture, "feature/landed");
    assert!(
        fixture.origin_log().contains(&shared.to_owned()),
        "the premise: the base has taken a change under the subject a landing of \
         feature/undecided would carry too: {:?}",
        fixture.origin_log()
    );

    let roots = run_roots_by_branch(&fixture);
    assert_eq!(
        roots.len(),
        3,
        "three publications cut three run roots: {roots:?}"
    );
    for (run_root, _) in &roots {
        backdate(run_root, 72);
    }

    // What history says about each of the three, read off the report that says it.
    assert_eq!(
        landing_reported_for(&fixture, "feature/landed").as_deref(),
        Some("yes"),
        "a landing trailer on the base says this one finished"
    );
    assert_eq!(
        landing_reported_for(&fixture, "feature/unlanded").as_deref(),
        Some("no"),
        "nothing records this one, and the base does not carry what it changed"
    );
    assert_eq!(
        landing_reported_for(&fixture, "feature/undecided").as_deref(),
        Some("unknown"),
        "the base already took a change under the subject a landing of this one would \
         have carried, so whether it landed cannot be decided"
    );

    the_two_reports_answer_one_piece_of_work_one_way(&fixture);

    // …and what each of the three answers is, stated rather than left to the rule
    // above, which would pass just as happily on three branches that all agreed the
    // wrong way.
    let offered = offered_for_recovery(&fixture);
    let named: Vec<&str> = offered.iter().map(|(branch, _)| branch.as_str()).collect();
    assert!(
        !named.contains(&"feature/landed"),
        "work the base carries is not offered for recovery: {named:?}"
    );
    for held in ["feature/unlanded", "feature/undecided"] {
        assert!(
            named.contains(&held),
            "{held} is work nobody published, or work nothing can decide about — both are \
             offered: {named:?}"
        );
    }

    let report = swept(&fixture, &[]);
    for (run_root, branch) in &roots {
        match branch.as_str() {
            "feature/landed" => assert!(
                !run_root.exists(),
                "the workspace of a branch the base carries is reclaimable:\n{report}"
            ),
            _ => assert!(
                run_root.is_dir(),
                "the workspace of {branch} holds work an operator could still want:\n{report}"
            ),
        }
    }
    assert!(
        report.starts_with("onevcs sweep: reclaimed 1 workspace(s), "),
        "exactly the one finished workspace went:\n{report}"
    );
}

#[test]
fn a_workspace_whose_branch_landed_in_part_keeps_the_commits_the_landing_never_carried() {
    // The branch a retry continued: it landed, and it went on afterwards. A rule that
    // read the landing alone would reclaim a workspace holding commits nobody
    // published — the one direction this must never fail in — and the tiers answer
    // `in-part` for exactly that, which is not a landing for this question.
    let fixture = Fixture::local(&local_direct());
    branch_carrying(
        &fixture,
        "feature/continued",
        "first.txt",
        "feat: the half that landed",
    );
    publish_branch(&fixture, "feature/continued");
    let landed = only_run_root(&publications(&fixture.world));

    // The same name, continued: a second session commits onto the branch its landing
    // never saw.
    let (token, worktree) = fixture.open(&["--branch", "feature/continued"]);
    fixture.world.commit_file(
        &worktree,
        "second.txt",
        "two\n",
        "feat: the half that did not",
    );
    fixture
        .world
        .onevcs()
        .args(["session", "close", &token])
        .assert()
        .success();
    gated(&fixture, "exit 1");
    rejected_publish_branch(&fixture, "feature/continued");
    let continued = run_roots(&publications(&fixture.world))
        .into_iter()
        .find(|root| root != &landed)
        .expect("the second publication cut a run root of its own");

    for run_root in [&landed, &continued] {
        backdate(run_root, 72);
    }
    assert_eq!(
        landing_reported_for(&fixture, "feature/continued").as_deref(),
        Some("in-part"),
        "the landing is on the base and the branch has gone on since"
    );

    the_two_reports_answer_one_piece_of_work_one_way(&fixture);

    let report = swept(&fixture, &[]);
    assert!(
        continued.is_dir(),
        "a landing that carried half the branch leaves the other half unpublished, and \
         the workspace holding it stays:\n{report}"
    );
    assert!(
        retained_reason(&report, &continued).contains("its clone holds work no origin has on"),
        "…and the report says so:\n{report}"
    );
}

#[test]
fn a_workspace_left_by_a_failed_publication_goes_once_the_branch_lands_by_another_route() {
    // The shape the operator met, and the one a comparison of content cannot answer.
    // A publication is turned down and leaves its workspace; the branch lands
    // afterwards, so that workspace's clone never fetched the base it landed on and
    // its own `origin/main` still predates the landing. Judged against *that*, its
    // branch is work nobody published for ever — and the listing beside it, which asks
    // the base as this host knows it, drops the branch as landed. One report keeps
    // dozens of workspaces the other says are finished.
    let fixture = Fixture::local(&local_direct());
    gated(&fixture, "exit 1");
    branch_carrying(
        &fixture,
        "feature/late",
        "late.txt",
        "feat: the change that landed on the second attempt",
    );
    rejected_publish_branch(&fixture, "feature/late");
    let refused = only_run_root(&publications(&fixture.world));

    gated(&fixture, "exit 0");
    publish_branch(&fixture, "feature/late");
    let landed = run_roots(&publications(&fixture.world))
        .into_iter()
        .find(|root| root != &refused)
        .expect("the second publication cut a run root of its own");

    // The premise: the refused workspace's clone never saw the landing, so its own
    // view of the base is the one it had before the branch reached it.
    let stale = fixture
        .world
        .git(&refused.join("clone"), &["rev-parse", "origin/main"]);
    let now = fixture.world.git(&fixture.origin, &["rev-parse", "main"]);
    assert_ne!(
        stale.trim(),
        now.trim(),
        "the premise: the workspace a refused publication left never fetched the base its \
         branch went on to land on"
    );
    assert_eq!(
        landing_reported_for(&fixture, "feature/late").as_deref(),
        Some("yes"),
        "a landing trailer on the base says the branch finished, whatever any one clone \
         has fetched"
    );

    for run_root in [&refused, &landed] {
        backdate(run_root, 72);
    }
    the_two_reports_answer_one_piece_of_work_one_way(&fixture);

    let report = swept(&fixture, &[]);
    for gone in [&refused, &landed] {
        assert!(
            !gone.exists(),
            "{} holds no unpublished work: its branch reached the base, and a clone that \
             has not fetched since does not make that untrue:\n{report}",
            gone.display()
        );
    }
    assert!(
        report.starts_with("onevcs sweep: reclaimed 2 workspace(s), "),
        "both workspaces of the finished branch went:\n{report}"
    );
}

/// The key set of one JSON object, which is the shape a consumer reads it by.
fn keys(value: &serde_json::Value) -> Vec<String> {
    value
        .as_object()
        .unwrap_or_else(|| panic!("an object, found {value}"))
        .keys()
        .cloned()
        .collect()
}

/// Every entry of a section has the fields the documented example's entries do —
/// exactly, so a field that vanished and a field nobody documented both fail here.
fn holds_the_documented_shape(
    section: &str,
    real: &serde_json::Value,
    documented: &serde_json::Value,
) {
    let expected = keys(&documented[0]);
    let entries = real
        .as_array()
        .unwrap_or_else(|| panic!("{section} is a list, found {real}"));
    assert!(
        !entries.is_empty(),
        "the premise: {section} has an entry to hold"
    );
    for entry in entries {
        assert_eq!(
            keys(entry),
            expected,
            "an entry of {section} carries fields other than the documented ones: {entry}"
        );
    }
}

/// A state root holding a run root under each examined family, a warm pool slot,
/// and a preserved unpublished branch — one of everything the report has to name.
///
/// The run roots and the preserved branch are cut before the pool is configured, so
/// each is where a host without a pool leaves it: the publication and the recovery
/// under their families, the preserved branch in a run clone under the identity's
/// `runs/` and, handed back, in the registered checkout. The slot is cut after, by a
/// session that opens and closes once the workspaces file names a pool.
fn one_of_everything() -> Fixture {
    let fixture = Fixture::local(&local_direct());
    gated(&fixture, "exit 0");
    finished_branch(&fixture, "feature/landed");
    publish_branch(&fixture, "feature/landed");
    interrupted_branch(&fixture, "feature/interrupted");
    recover_branch(&fixture, "feature/interrupted");
    finished_branch(&fixture, "feature/preserved");
    // And something under a family that is not a run root, which is retained with
    // its reason — so the retained section has an entry to hold to the shape too.
    std::fs::write(
        publications(&fixture.world).join("leftover.log"),
        "output\n",
    )
    .expect("a stray file in the family");
    configure_workspaces(&fixture.world, sized(1, "unlimited"));
    let (token, worktree) = fixture.open(&[]);
    assert_eq!(
        slot_of(&worktree),
        Some(1),
        "the premise: the session was placed on a warm slot"
    );
    fixture
        .world
        .onevcs()
        .args(["session", "close", &token])
        .assert()
        .success();
    assert_eq!(
        offered_for_recovery(&fixture)
            .into_iter()
            .map(|(branch, _)| branch)
            .collect::<Vec<_>>(),
        vec!["feature/preserved".to_owned()],
        "the premise: one preserved branch is offered for recovery"
    );
    fixture
}

/// The directory the identity's run roots and pool live under: the parent of
/// `runs/`, read off a session's worktree rather than composed.
fn identity_root(fixture: &Fixture) -> PathBuf {
    let (token, worktree) = fixture.open(&["--pool", "0"]);
    fixture
        .world
        .onevcs()
        .args(["session", "close", &token])
        .assert()
        .success();
    worktree
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .expect("a run root sits under the identity's runs/")
        .to_path_buf()
}

#[test]
fn the_json_report_is_the_text_report_and_every_family_it_names_is_swept_or_owned() {
    let fixture = one_of_everything();
    let identity = identity_root(&fixture);
    // A rehearsal past the floor, so the report has something in every section and
    // the two renderings below are of one unchanged state root.
    let rehearsal = ["--dry-run", "--min-age-hours", "0"];
    let assert = fixture
        .world
        .onevcs()
        .arg("sweep")
        .args(rehearsal)
        .args(["--format", "json"])
        .assert()
        .success();
    let stdout = &assert.get_output().stdout;
    let report: serde_json::Value =
        serde_json::from_slice(stdout).expect("`--format json` writes one JSON object");
    assert_eq!(
        String::from_utf8_lossy(stdout)
            .trim_end()
            .matches('\n')
            .count(),
        0,
        "one object on one line, and nothing else on stdout"
    );

    // The shape is the amendment's, field for field.
    let documented = crate::support::documented_sweep_report();
    assert_eq!(keys(&report), keys(&documented), "the top-level fields");
    for section in [
        "examined",
        "not_examined",
        "reclaimed",
        "retained",
        "session_records",
    ] {
        holds_the_documented_shape(section, &report[section], &documented[section]);
    }
    assert_eq!(keys(&report["totals"]), keys(&documented["totals"]));
    assert_eq!(report["schema_version"], documented["schema_version"]);
    assert_eq!(report["verb"], "onevcs sweep");
    assert_eq!(report["dry_run"], true);
    assert_eq!(report["min_age_hours"], 0.0);
    assert_eq!(
        report["root"],
        fixture
            .world
            .home()
            .join("workspaces")
            .to_string_lossy()
            .as_ref()
    );

    // Both families this verb examines, each with the one run root cut under it.
    let examined: Vec<(String, u64)> = report["examined"]
        .as_array()
        .expect("a list")
        .iter()
        .map(|family| {
            (
                family["family"].as_str().expect("a word").to_owned(),
                family["roots"]
                    .as_u64()
                    .expect("a count, nothing being unread"),
            )
        })
        .collect();
    assert_eq!(
        examined,
        vec![("publications".to_owned(), 2), ("recoveries".to_owned(), 1)],
        "the run root under each, and the stray file beside one of them"
    );

    // Every family it did not examine is owned: the three it owes, each at the path
    // the code knows for it, and nothing with nobody named.
    let not_examined = report["not_examined"].as_array().expect("a list");
    for entry in not_examined {
        let family = entry["family"].as_str().expect("a word");
        assert!(
            !family.is_empty() && family.chars().all(|c| c.is_ascii_lowercase() || c == '-'),
            "a family is a stable lowercase-hyphenated word: {entry}"
        );
        assert!(
            entry["owner"]
                .as_str()
                .is_some_and(|owner| !owner.trim().is_empty()),
            "a family not examined names who reaches it: {entry}"
        );
        assert!(
            entry["reason"]
                .as_str()
                .is_some_and(|why| !why.trim().is_empty()),
            "and why this verb does not: {entry}"
        );
    }
    let at = |family: &str| -> &serde_json::Value {
        not_examined
            .iter()
            .find(|entry| entry["family"] == family)
            .unwrap_or_else(|| panic!("the report names {family}:\n{report:#}"))
    };
    assert_eq!(
        at("lifecycle-runs")["path"],
        identity.join("runs").to_string_lossy().as_ref()
    );
    assert!(
        at("lifecycle-runs")["owner"]
            .as_str()
            .is_some_and(|owner| owner.contains("onevcs recoverable")),
        "the lifecycle clones are reached through the verb that lands or discards a branch"
    );
    assert_eq!(
        at("pool")["path"],
        identity.join("pool").to_string_lossy().as_ref()
    );
    assert!(
        at("pool")["owner"]
            .as_str()
            .is_some_and(|owner| owner.contains("onevcs pool prune")),
        "the pool is reached through the verb that empties it"
    );
    assert_eq!(
        at("preserved-branches")["path"],
        fixture
            .checkout
            .canonicalize()
            .expect("the checkout is there")
            .to_string_lossy()
            .as_ref()
    );
    assert!(
        at("preserved-branches")["owner"]
            .as_str()
            .is_some_and(|owner| owner.contains("onevcs recoverable")),
        "a preserved branch is reached through the verb that names it"
    );
    let documented_families: Vec<&str> = documented["not_examined"]
        .as_array()
        .expect("a list")
        .iter()
        .map(|entry| entry["family"].as_str().expect("a word"))
        .collect();
    let mut families: Vec<&str> = not_examined
        .iter()
        .map(|entry| entry["family"].as_str().expect("a word"))
        .collect();
    families.sort_unstable();
    assert_eq!(
        families, documented_families,
        "over a root holding one of everything, the families named are the ones the \
         amendment spells, and no more"
    );

    // The totals are the sections counted.
    let reclaimed = report["reclaimed"].as_array().expect("a list");
    assert_eq!(report["totals"]["reclaimed"], reclaimed.len());
    assert_eq!(
        report["totals"]["reclaimed_bytes"],
        reclaimed
            .iter()
            .map(|entry| entry["bytes"].as_u64().expect("a count"))
            .sum::<u64>()
    );
    assert_eq!(
        report["totals"]["retained"],
        report["retained"].as_array().expect("a list").len()
    );
    assert_eq!(report["totals"]["examined_roots"], 3);

    // The text form over the same root says exactly what the JSON says — every
    // entry, in the sentences the JSON carries — and it is what a caller who says
    // nothing about the format gets.
    let text = swept(&fixture, &rehearsal);
    assert_eq!(
        text,
        swept(
            &fixture,
            &["--format", "text", "--dry-run", "--min-age-hours", "0"]
        ),
        "`--format text` is the rendering a caller gets by default"
    );
    assert!(
        text.starts_with(&format!(
            "onevcs sweep: would reclaim {} workspace(s), ",
            reclaimed.len()
        )),
        "{text}"
    );
    for family in report["examined"].as_array().expect("a list") {
        let line = format!(
            "  {} — {} run root(s) in {}\n",
            family["family"].as_str().expect("a word"),
            family["roots"],
            family["path"].as_str().expect("a path")
        );
        assert!(
            text.contains(&line),
            "the text form drifted from the JSON on {line:?}:\n{text}"
        );
    }
    for entry in not_examined {
        let lines = format!(
            "  {} — {}\n    {}, reached by {}\n",
            entry["path"].as_str().expect("a path"),
            entry["reason"].as_str().expect("prose"),
            entry["family"].as_str().expect("a word"),
            entry["owner"].as_str().expect("prose"),
        );
        assert!(
            text.contains(&lines),
            "the text form drifted from the JSON on {lines:?}:\n{text}"
        );
    }
    for entry in reclaimed {
        let opens = format!("  {} — ", entry["path"].as_str().expect("a path"));
        assert!(
            text.contains(&opens),
            "the text form drifted from the JSON on {opens:?}:\n{text}"
        );
    }
    for entry in report["retained"].as_array().expect("a list") {
        let line = format!(
            "  {} — {}\n",
            entry["path"].as_str().expect("a path"),
            entry["why"].as_str().expect("prose")
        );
        assert!(
            text.contains(&line),
            "the text form drifted from the JSON on {line:?}:\n{text}"
        );
    }
    for entry in report["session_records"].as_array().expect("a list") {
        let line = format!(
            "  {} — the session {} on {:?}, {}\n",
            entry["path"].as_str().expect("a path"),
            entry["session"].as_str().expect("a token"),
            entry["branch"].as_str().expect("a branch"),
            entry["why"].as_str().expect("prose"),
        );
        assert!(
            text.contains(&line),
            "the text form drifted from the JSON on {line:?}:\n{text}"
        );
    }
    // And nothing else in the text form moved: the sections are the ones there
    // were, in the order there was, and the owners are said under the one section
    // that gained them.
    let sections: Vec<&str> = text.lines().filter(|line| !line.starts_with(' ')).collect();
    assert_eq!(
        sections[1..],
        [
            "Nothing was removed: this was a rehearsal.",
            "Families examined:",
            "Families not examined:",
            "Reclaimed:",
            "Retained:",
            "Session records with nothing left behind them:",
            "Finished branches:",
            sections[sections.len() - 1],
        ],
        "{text}"
    );
    assert!(
        sections[sections.len() - 1].starts_with(
            "This answers for the publication and recovery workspaces onevcs owns under "
        ),
        "{text}"
    );
    let owned: Vec<&str> = text
        .lines()
        .filter(|line| line.contains(", reached by "))
        .collect();
    assert_eq!(
        owned.len(),
        not_examined.len(),
        "one owner line per family not examined:\n{text}"
    );
    assert!(
        owned.iter().all(|line| line.starts_with("    ")),
        "owners are said under the entry they own, and nowhere else:\n{text}"
    );

    // A rehearsal, so the root still holds one of everything.
    assert!(
        identity.join("pool").join("1").is_dir(),
        "the slot is untouched"
    );
    assert_eq!(status(&fixture)["capacity"]["slots"], 1);
}

#[test]
fn a_format_the_verb_does_not_write_is_refused_at_the_boundary() {
    let fixture = Fixture::local(&local_direct());
    fixture
        .world
        .onevcs()
        .args(["sweep", "--format", "yaml"])
        .assert()
        .code(USAGE_ERROR)
        .stderr(predicate::str::contains("--format"))
        .stderr(predicate::str::contains("json"));
}

/// One `onevcs sweep` that is expected to refuse, with its two streams.
fn sweep_refused(fixture: &Fixture, extra: &[&str]) -> (String, String) {
    let ran = fixture
        .world
        .onevcs()
        .arg("sweep")
        .args(extra)
        .output()
        .expect("sweep runs");
    assert!(
        !ran.status.success(),
        "the sweep was expected to refuse and did not:\n{}",
        String::from_utf8_lossy(&ran.stdout)
    );
    (
        String::from_utf8(ran.stdout).expect("the report is UTF-8"),
        String::from_utf8(ran.stderr).expect("the diagnosis is UTF-8"),
    )
}

/// A publication workspace past the age floor and a record with nothing behind it:
/// the two kinds of litter this verb reaps, so a journey can show it reaped neither.
fn litter(fixture: &Fixture) -> (PathBuf, PathBuf) {
    finished_branch(fixture, "feature/landed");
    publish_branch(fixture, "feature/landed");
    let run_root = only_run_root(&publications(&fixture.world));
    backdate(&run_root, 72);
    let (token, _) = fixture.open(&["--branch", "feature/nothing-behind"]);
    fixture
        .world
        .onevcs()
        .args(["session", "close", &token])
        .assert()
        .success();
    let record = fixture.world.sessions_dir().join(format!("{token}.json"));
    assert!(record.is_file(), "the premise: the record is on disk");
    (run_root, record)
}

#[test]
fn a_session_directory_this_host_cannot_list_refuses_the_whole_sweep_and_removes_nothing() {
    // The failure this is about is not a sweep that says less than it could: it is a
    // sweep that reads *no records* as *no sessions* and reaps a workspace somebody
    // is still working in. So the listing is refused, and refused before a single
    // directory is removed — what a pass that went on to reclaim would be reclaiming
    // on is a question it never got an answer to.
    let fixture = Fixture::local(&local_direct());
    let (run_root, record) = litter(&fixture);

    let (report, said) = fixture
        .world
        .with_unreadable_records(|| sweep_refused(&fixture, &["--min-age-hours", "0"]));

    assert!(
        said.contains(&format!(
            "cannot list the session records in {}",
            fixture.world.sessions_dir().display()
        )),
        "the refusal names the directory it could not read:\n{said}"
    );
    assert!(
        run_root.is_dir() && run_root.join("clone").is_dir(),
        "and it refused before removing anything: the workspace is where it was:\n{report}"
    );
    assert!(record.is_file(), "and so is the record:\n{report}");

    // The same command, once the directory lists again, takes both — so what was
    // refused was the reading and never the litter.
    let done = swept(&fixture, &["--min-age-hours", "0"]);
    assert!(!run_root.exists(), "the workspace is reclaimed:\n{done}");
    assert!(!record.exists(), "and the record is forgotten:\n{done}");
}

#[test]
fn a_session_record_this_host_cannot_read_refuses_the_sweep_and_names_the_record() {
    let fixture = Fixture::local(&local_direct());
    let (run_root, record) = litter(&fixture);
    let torn = fixture.world.unreadable_record();

    let (report, said) = sweep_refused(&fixture, &["--min-age-hours", "0"]);

    assert!(
        said.contains(&torn.display().to_string()),
        "the refusal names the record it could not read:\n{said}"
    );
    assert!(
        run_root.is_dir(),
        "and nothing was removed on the strength of a listing nobody got:\n{report}"
    );
    assert!(
        record.is_file(),
        "the readable record is where it was:\n{report}"
    );
    assert!(
        torn.is_file(),
        "and so is the one that would not read:\n{report}"
    );

    std::fs::remove_file(&torn).expect("the journey takes its own staging back");
    let done = swept(&fixture, &["--min-age-hours", "0"]);
    assert!(!run_root.exists(), "the workspace is reclaimed:\n{done}");
    assert!(!record.exists(), "and the record is forgotten:\n{done}");
}
