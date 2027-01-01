//! What the recovery cache keeps: the answers still in use, and nothing a moved base, a
//! finished branch or an older build left behind.
//!
//! Each journey builds a small real repository, reads it through the real binary (or the
//! typed call, for the two reads no command is), moves one thing, and looks at what
//! `cache/recoverable/v1/` then holds. Every read's rows are held to an uncached read's:
//! a `GIT_*` override, under which nothing is reused or stored.

// llmlint: ignore-file[tests_mirror_real_usage] the cache's files are the subject, and no
// command lists them. Ages are set on files the real binary wrote, since no journey can
// wait two weeks, and planted files are what another build, a killed process or a fault
// leaves there.
// llmlint: ignore-file[expensive_tests_stay_behind_their_own_edge] every journey here
// builds one small repository and takes a few seconds at most; the cache the budgets
// measure is in the recovery workload's own project.

use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use onevcs::{Lifecycle, Providers, SessionToken};
use serde_json::{json, Value};

use super::decisions_support::{
    base_commit, gain_unrelated, landed_on_main, landed_state, list, onevcs_digest, run, Host,
};
use crate::support::workspace_root;
use crate::world::{token_of, World};

const HOUR: Duration = Duration::from_secs(60 * 60);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// The files one pass may open or delete, as `docs/contract.md` states it.
const LIMIT: usize = 20_000;
/// How long one pass may work, as `docs/contract.md` states it.
const WORK: Duration = Duration::from_secs(1);

/// Enough directories that a listing of what a branch changed is git's to make and the
/// cache's to keep, rather than one answered in process.
const DIRECTORIES: usize = 600;

/// The recovery cache of one host.
struct Cache<'h> {
    host: &'h Host,
    root: PathBuf,
}

impl<'h> Cache<'h> {
    fn of(host: &'h Host) -> Self {
        Cache {
            host,
            root: host.home.join("cache/recoverable/v1"),
        }
    }

    fn names(&self, directory: &str) -> BTreeSet<String> {
        std::fs::read_dir(self.root.join(directory))
            .into_iter()
            .flatten()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    fn entries(&self) -> BTreeSet<String> {
        self.names("git")
    }

    fn records(&self) -> Vec<Value> {
        self.names("uses")
            .iter()
            .map(|name| {
                let path = self.root.join("uses").join(name);
                serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
            })
            .collect()
    }

    fn records_about(&self, tip: &str) -> Vec<Value> {
        let mut records = self.records();
        records.retain(|record| record["about"] == tip);
        records
    }

    /// Hold the cache to its one rule between reads: what is stored is named, and what is
    /// named is stored.
    fn assert_every_entry_is_named(&self, context: &str) {
        let named: BTreeSet<String> = self.records().iter().flat_map(named_by).collect();
        assert_eq!(self.entries(), named, "{context}: entries against records");
    }

    fn forget(&self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }

    fn age(&self, directory: &str, name: &str, age: Duration) {
        set_age(&self.root.join(directory).join(name), age);
    }

    fn age_everything(&self, age: Duration) {
        for directory in ["git", "stores", "uses"] {
            for name in self.names(directory) {
                self.age(directory, &name, age);
            }
        }
    }

    /// Leave a file as another process would, `age` ago.
    fn plant(&self, directory: &str, name: &str, contents: &str, age: Duration) {
        let path = self.root.join(directory).join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, contents).unwrap();
        set_age(&path, age);
    }

    fn holds(&self, directory: &str, name: &str) -> bool {
        self.root.join(directory).join(name).exists()
    }

    fn cleanup(&self) -> Option<Value> {
        let bytes = std::fs::read(self.root.join("cleanup.json")).ok()?;
        Some(serde_json::from_slice(&bytes).unwrap())
    }

    /// Make the next close's pass due, as an hour going by does.
    fn make_due(&self) {
        let _ = std::fs::remove_file(self.root.join("cleanup.json"));
    }

    fn passes(&self) -> Vec<Value> {
        std::fs::read_to_string(self.diagnostics())
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn diagnostics(&self) -> PathBuf {
        self.host.root.join("cleanup.ndjson")
    }

    fn open(&self, branch: &str) -> String {
        let opened = self
            .host
            .binary()
            .args(["session", "open", "only", "--branch", branch])
            .assert()
            .success();
        token_of(&opened.get_output().stdout)
    }

    /// Close a session through the real binary, which is where a pass runs.
    fn close(&self, token: &str) {
        self.host
            .binary()
            .env("ONEVCS_CLEANUP_DIAGNOSTICS", self.diagnostics())
            .args(["session", "close", token])
            .assert()
            .success();
    }

    fn close_one(&self, branch: &str) {
        let token = self.open(branch);
        self.close(&token);
    }

    /// Close sessions until a pass leaves nothing: how many it takes is the disk's to say,
    /// since a pass may end on its time before it reaches its limit of files.
    fn drain(&self) {
        while self.cleanup().is_none_or(|cleanup| cleanup["more"] == true) {
            self.close_one("work/drain");
        }
    }
}

fn set_age(path: &Path, age: Duration) {
    let file = std::fs::File::open(path).unwrap();
    file.set_modified(SystemTime::now() - age).unwrap();
}

fn age_of(path: &Path) -> Duration {
    let modified = path.metadata().unwrap().modified().unwrap();
    SystemTime::now()
        .duration_since(modified)
        .unwrap_or_default()
}

fn named_by(record: &Value) -> Vec<String> {
    record["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|name| name.as_str().unwrap().to_owned())
        .collect()
}

/// `recoverable --all --json` at one detail, through the real binary.
fn rows_at(host: &Host, detail: &str) -> Vec<Value> {
    rows_of(&mut host.binary(), detail)
}

/// A Full read that works every branch out, as one does wherever no decision is recorded —
/// for a journey about the answers the working out reuses, which a recorded decision never
/// asks for.
fn derived(host: &Host) -> Vec<Value> {
    rows_of(host.binary().env("ONEVCS_DECISION_RECORD", "off"), "full")
}

/// The same read, reusing and storing nothing — and so leaving the cache as it is.
fn uncached_at(host: &Host, detail: &str) -> Vec<Value> {
    let kept = || {
        let cache = Cache::of(host).root;
        cache.is_dir().then(|| {
            ["git", "uses"].map(|directory| {
                let directory = cache.join(directory);
                directory.is_dir().then(|| list(&directory))
            })
        })
    };
    let before = kept();
    let rows = rows_of(host.binary().env("GIT_NAMESPACE", ""), detail);
    assert!(kept() == before, "an uncached read leaves the cache alone");
    rows
}

fn rows_of(command: &mut assert_cmd::Command, detail: &str) -> Vec<Value> {
    let read = command
        .args(["recoverable", "--all", "--json", "--detail", detail])
        .assert()
        .success();
    serde_json::from_slice(&read.get_output().stdout).unwrap()
}

/// Two reads' rows, held to each other field by field, so a difference is readable.
fn assert_same_rows(rows: &[Value], expected: &[Value]) {
    let fields = |rows: &[Value]| -> Vec<(String, Value)> {
        rows.iter()
            .flat_map(|row| {
                let branch = row["branch"]["branch"].as_str().unwrap().to_owned();
                let row = row.as_object().unwrap().clone();
                row.into_iter()
                    .map(move |(field, value)| (format!("{branch}: {field}"), value))
            })
            .collect()
    };
    let (rows, expected) = (fields(rows), fields(expected));
    for (row, expected) in rows.iter().zip(&expected) {
        assert_eq!(row, expected);
    }
    assert_eq!(rows.len(), expected.len());
}

fn row<'r>(rows: &'r [Value], branch: &str) -> &'r Value {
    rows.iter()
        .find(|row| row["branch"]["branch"] == branch)
        .unwrap_or_else(|| panic!("{branch} has a row: {rows:?}"))
}

/// A closed session's unfinished branch, changing one file in each of many directories.
fn wide_branch(host: &Host, name: &str) -> String {
    run(&host.repo, &["checkout", "-q", "-b", name, "main"]);
    write_wide(&host.repo, name, "branch");
    run(&host.repo, &["add", "."]);
    run(
        &host.repo,
        &["commit", "-q", "-m", &format!("feat: {name}")],
    );
    let tip = run(&host.repo, &["rev-parse", "HEAD"]);
    run(&host.repo, &["checkout", "-q", "main"]);
    host.session(name, Lifecycle::Closed);
    tip
}

fn write_wide(repo: &Path, name: &str, contents: &str) {
    for at in 0..DIRECTORIES {
        let directory = repo.join(name).join(format!("part-{at:03}"));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("file.txt"), contents).unwrap();
    }
}

/// Move the base, changing one path each of `branches` also changes.
fn move_base(host: &Host, branches: &[&str], step: usize) -> String {
    for branch in branches {
        let path = format!("{branch}/part-000/file.txt");
        std::fs::create_dir_all(host.repo.join(&path).parent().unwrap()).unwrap();
        std::fs::write(host.repo.join(&path), format!("base {step}\n")).unwrap();
    }
    base_commit(host, &format!("chore: move {step}"), "moved.txt");
    run(&host.repo, &["rev-parse", "main"])
}

/// What one public read answers, as a value two reads can be held to each other by.
type Read = fn(&Host) -> Value;

/// Every public read that stores answers, each under the name its records carry.
const READS: [(&str, Read); 7] = [
    ("recovery", |host| json!(derived(host))),
    ("recovery", |host| json!(rows_at(host, "decision"))),
    ("landing", |host| {
        let landed = onevcs::landing_status("wide/a", Some(host.repo.to_str().unwrap())).unwrap();
        json!(landed)
    }),
    ("landing", |host| {
        let landed =
            onevcs::landing_statuses(&["wide/a", "wide/b"], host.repo.to_str().unwrap()).unwrap();
        landed
            .into_iter()
            .map(|landed| json!(landed.unwrap()))
            .collect()
    }),
    ("session", |_| {
        let token = SessionToken(Host::token("wide/a"));
        json!(
            onevcs::session(&Providers::real(), &token)
                .unwrap()
                .provenance
        )
    }),
    ("holders", |host| {
        let read = host
            .binary()
            .args(["session", "holders", "only", "--json"])
            .assert()
            .success();
        serde_json::from_slice(&read.get_output().stdout).unwrap()
    }),
    ("sweep", |host| {
        let read = host
            .binary()
            .args(["sweep", "--dry-run", "--format", "json"])
            .assert()
            .success();
        let report: Value = serde_json::from_slice(&read.get_output().stdout).unwrap();
        report["session_records"].clone()
    }),
];

/// The session read's history is the branch's alone, so only a long one is git's to walk.
fn lengthen(host: &Host, branch: &str) {
    let mut stream = String::new();
    for at in 0..DIRECTORIES {
        let message = format!("chore: step {at}");
        stream.push_str(&format!(
            "commit refs/heads/{branch}\ncommitter Fixture <fixture@example.invalid> {} +0000\ndata {}\n{message}\n{}",
            1_700_000_000 + at,
            message.len(),
            if at == 0 {
                format!("from refs/heads/{branch}^0\n")
            } else {
                String::new()
            },
        ));
    }
    let input = host.root.join("history.fast-import");
    std::fs::write(&input, stream).unwrap();
    let imported = std::process::Command::new("git")
        .args(["fast-import", "--quiet"])
        .current_dir(&host.repo)
        .stdin(std::fs::File::open(&input).unwrap())
        .status()
        .unwrap();
    assert!(imported.success());
}

#[test]
fn a_moved_base_leaves_only_the_answers_its_new_position_uses_for_every_read() {
    for (at, (reader, read)) in READS.into_iter().enumerate() {
        let host = Host::new();
        wide_branch(&host, "wide/a");
        wide_branch(&host, "wide/b");
        lengthen(&host, "wide/a");
        let cache = Cache::of(&host);
        let context = format!("read {at}, {reader}");

        let first = read(&host);
        let before = cache.entries();
        assert!(!before.is_empty(), "{context}: the premise: it stores");
        cache.assert_every_entry_is_named(&context);

        // Nothing moved: the same answers, and not one file written again.
        let written: BTreeMap<PathBuf, Vec<u8>> = list(&cache.root);
        assert_eq!(read(&host), first, "{context}: warm");
        assert_eq!(list(&cache.root), written, "{context}: warm, untouched");

        for step in 1..4 {
            let base = move_base(&host, &["wide/a", "wide/b"], step);
            let moved = read(&host);
            let after = cache.entries();
            std::env::set_var("GIT_NAMESPACE", "");
            assert_eq!(moved, read(&host), "{context}: against an uncached read");
            std::env::remove_var("GIT_NAMESPACE");
            cache.assert_every_entry_is_named(&context);
            for record in cache.records() {
                assert_eq!(record["version"], 1, "{context}");
                assert_eq!(record["reader"], *reader, "{context}");
                assert_eq!(record["checkout"], host.repo.to_str().unwrap(), "{context}");
                assert_eq!(record["against"], *base, "{context}: {record}");
            }
            assert!(
                before.difference(&after).next().is_some(),
                "{context}: the old position's answers went"
            );
        }

        // What is left is what a read that never knew the old positions stores.
        // (The reads made in this process answer from its memory too, so are never cold.)
        if at == 0 || reader == "holders" {
            let left = cache.entries();
            cache.forget();
            read(&host);
            assert_eq!(left, cache.entries(), "{context}: against a cold cache");
        }
    }
}

#[test]
fn a_decision_read_drops_the_old_answers_of_a_branch_it_serves_from_its_record() {
    let host = Host::new();
    let tip = wide_branch(&host, "wide/a");
    let cache = Cache::of(&host);
    rows_at(&host, "full");
    rows_at(&host, "decision");
    assert!(!cache.records_about(&tip).is_empty(), "the premise");

    // Nothing the base gained names the branch, so no read works it out again.
    gain_unrelated(&host, 1);
    uncached_at(&host, "full");
    let rows = rows_at(&host, "decision");
    assert_eq!(rows, uncached_at(&host, "decision"));
    assert_eq!(host.read().1, BTreeSet::new(), "the branch is served");
    assert_eq!(cache.records_about(&tip), Vec::<Value>::new());
    cache.assert_every_entry_is_named("served");
}

/// Finished two ways and still present: landed by a record, and carrying nothing the base
/// does not.
fn finished_branches(host: &Host) -> [String; 2] {
    let landed = wide_branch(host, "wide/landed");
    let carried = wide_branch(host, "wide/carried");
    landed_on_main(host, "wide/landed", "squash");
    // The same content, put on the base by somebody who said nothing of the branch.
    write_wide(&host.repo, "wide/carried", "branch");
    base_commit(host, "chore: the same files", "carried.txt");
    [landed, carried]
}

#[test]
fn a_finished_branch_that_is_still_present_keeps_nothing() {
    let host = Host::new();
    let finished = finished_branches(&host);
    let cache = Cache::of(&host);
    for detail in ["full", "decision", "full", "decision", "full"] {
        let rows = rows_at(&host, detail);
        assert_eq!(rows, uncached_at(&host, detail), "{detail}");
        assert_eq!(landed_state(row(&rows, "wide/landed")), "yes");
        let carried = row(&rows, "wide/carried");
        assert_eq!(carried["retirement"]["class"], "retirable", "{carried}");
        for tip in &finished {
            assert_eq!(cache.records_about(tip), Vec::<Value>::new(), "{detail}");
        }
        assert_eq!(cache.entries(), BTreeSet::new(), "{detail}");
    }
}

#[test]
fn a_finished_branch_drops_what_it_stored_while_it_was_not() {
    let host = Host::new();
    let tip = wide_branch(&host, "wide/a");
    let cache = Cache::of(&host);
    for detail in ["full", "decision"] {
        rows_at(&host, detail);
    }
    assert!(!cache.records_about(&tip).is_empty(), "the premise");
    landed_on_main(&host, "wide/a", "squash");
    let rows = rows_at(&host, "decision");
    assert_eq!(landed_state(row(&rows, "wide/a")), "yes");
    assert_eq!(cache.records_about(&tip), Vec::<Value>::new());
    cache.assert_every_entry_is_named("landed");
    assert_eq!(run(&host.repo, &["rev-parse", "wide/a"]), tip, "present");
}

#[test]
fn a_branch_landed_in_part_and_an_undecided_one_keep_their_answers_beside_a_finished_one() {
    let host = Host::new();
    // All four fork from one commit, and the base's history since is git's to read: an
    // answer every one of them uses, which the finished one must not take with it.
    let landed = wide_branch(&host, "wide/landed");
    wide_branch(&host, "wide/part");
    let undecided = wide_branch(&host, "wide/undecided");
    let open = wide_branch(&host, "wide/open");
    gain_unrelated(&host, DIRECTORIES);
    landed_on_main(&host, "wide/landed", "squash");
    landed_on_main(&host, "wide/part", "squash");
    run(&host.repo, &["checkout", "-q", "wide/part"]);
    std::fs::write(host.repo.join("later.txt"), "later\n").unwrap();
    run(&host.repo, &["add", "."]);
    run(&host.repo, &["commit", "-q", "-m", "feat: later"]);
    let part = run(&host.repo, &["rev-parse", "HEAD"]);
    run(&host.repo, &["checkout", "-q", "main"]);
    // A change under the branch's own subject, over other content: nothing says whether
    // that was this branch landing.
    base_commit(&host, "feat: wide/undecided", "undecided.txt");

    let cache = Cache::of(&host);
    for detail in ["full", "decision", "full", "decision"] {
        let rows = rows_at(&host, detail);
        assert_eq!(rows, uncached_at(&host, detail), "{detail}");
        assert_eq!(landed_state(row(&rows, "wide/landed")), "yes");
        assert_eq!(landed_state(row(&rows, "wide/part")), "in-part");
        assert_eq!(landed_state(row(&rows, "wide/undecided")), "unknown");
        assert_eq!(landed_state(row(&rows, "wide/open")), "no");
        assert_eq!(cache.records_about(&landed), Vec::<Value>::new());
        for tip in [&part, &undecided, &open] {
            assert!(!cache.records_about(tip).is_empty(), "{detail}: {tip}");
        }
        cache.assert_every_entry_is_named(detail);
    }
}

#[test]
fn an_answer_a_finished_branch_shares_with_an_unfinished_one_is_spared() {
    let host = Host::new();
    let tip = wide_branch(&host, "wide/landed");
    // A second branch at that very commit, of which nothing is recorded.
    run(&host.repo, &["branch", "-q", "wide/open", "wide/landed"]);
    host.session("wide/open", Lifecycle::Closed);
    // The content lands, and the base then changes one of its paths: the record that
    // names the first branch is all that says either landed.
    write_wide(&host.repo, "wide/landed", "branch");
    base_commit(&host, "chore: take it", "taken.txt");
    let landing = run(&host.repo, &["rev-parse", "main"]);
    move_base(&host, &["wide/landed"], 1);
    onevcs::testing::write_events(
        &host.home,
        &Host::token("wide/landed"),
        &host.key,
        &[(
            onevcs::EventKind::MergeCompleted,
            json!({"branch": "wide/landed", "sha": landing})
                .as_object()
                .unwrap()
                .clone(),
        )],
    )
    .unwrap();

    let cache = Cache::of(&host);
    let mut kept = None;
    for detail in ["full", "full", "decision"] {
        let rows = rows_at(&host, detail);
        assert_eq!(rows, uncached_at(&host, detail), "{detail}");
        assert_eq!(landed_state(row(&rows, "wide/landed")), "yes");
        assert_eq!(landed_state(row(&rows, "wide/open")), "no");
        let records = cache.records_about(&tip);
        assert_eq!(records.len(), 1, "{detail}: the unfinished branch's own");
        cache.assert_every_entry_is_named(detail);
        // What the first read left is what the ones after it reuse.
        let entries = named_by(&records[0]);
        assert!(!entries.is_empty(), "{detail}");
        assert_eq!(*kept.get_or_insert(entries.clone()), entries, "{detail}");
    }
}

#[test]
fn an_entry_a_finished_branch_once_shared_stays_for_the_branch_still_using_it() {
    let host = Host::new();
    let open = wide_branch(&host, "wide/open");
    let landed = wide_branch(&host, "wide/landed");
    landed_on_main(&host, "wide/landed", "squash");
    let cache = Cache::of(&host);
    rows_at(&host, "full");
    let used = cache.records_about(&open)[0].clone();
    // Left from before it landed: a record of the other branch's, naming the same entries.
    let mut earlier = used.clone();
    earlier["about"] = json!(landed);
    let position = format!("recovery\0{}\0{landed}", host.repo.display());
    let name = format!("{}.json", onevcs_digest(&position));
    cache.plant("uses", &name, &earlier.to_string(), Duration::ZERO);

    rows_at(&host, "full");
    assert!(
        !cache.holds("uses", &name),
        "the finished branch's record went"
    );
    assert_eq!(cache.records(), [used], "and the other's stands");
    cache.assert_every_entry_is_named("shared");
}

#[test]
fn a_landing_read_again_and_again_in_one_process_leaves_nothing_of_a_landed_branch() {
    let host = Host::new();
    let [landed, _] = finished_branches(&host);
    let cache = Cache::of(&host);
    let repo = host.repo.to_str().unwrap();
    for _ in 0..3 {
        let answer = onevcs::landing_status("wide/landed", Some(repo)).unwrap();
        assert!(answer.is_landed(), "{answer:?}");
        assert_eq!(cache.records_about(&landed), Vec::<Value>::new());
        assert_eq!(cache.entries(), BTreeSet::new());
    }
}

/// The cache keeps git's one-line summary of a branch's lines rather than a line a path,
/// and the count a row carries is still what `--numstat` adds up to.
#[test]
fn a_branchs_line_counts_are_what_git_counts_path_by_path() {
    let host = Host::new();
    let lines = |count: usize| "line\n".repeat(count);
    std::fs::write(host.repo.join("kept.txt"), lines(9)).unwrap();
    std::fs::write(host.repo.join("gone.txt"), lines(4)).unwrap();
    std::fs::write(host.repo.join("image.bin"), [0, 1, 2, 10, 0]).unwrap();
    base_commit(&host, "chore: files to change", "more.txt");
    run(&host.repo, &["push", "-q", "origin", "main"]);
    /// A branch, the change it makes, and the lines its row counts where they are negative.
    type Counted = (&'static str, fn(&Path), Option<(u64, u64)>);
    let branches: [Counted; 6] = [
        (
            "lines/added",
            |repo| std::fs::write(repo.join("new.txt"), "a\nb\n").unwrap(),
            None,
        ),
        (
            "lines/removed",
            |repo| std::fs::remove_file(repo.join("gone.txt")).unwrap(),
            Some((0, 4)),
        ),
        (
            "lines/one-removed",
            |repo| std::fs::write(repo.join("kept.txt"), "line\n".repeat(8)).unwrap(),
            Some((0, 1)),
        ),
        (
            "lines/both",
            |repo| {
                std::fs::remove_file(repo.join("gone.txt")).unwrap();
                std::fs::write(repo.join("new, 3 deletions(-).txt"), "a\n").unwrap();
            },
            Some((1, 4)),
        ),
        (
            "lines/binary",
            |repo| {
                std::fs::write(repo.join("image.bin"), [0, 9, 10, 10]).unwrap();
                std::fs::remove_file(repo.join("gone.txt")).unwrap();
            },
            Some((0, 4)),
        ),
        ("lines/none", |_| {}, None),
    ];
    for (branch, change, _) in &branches {
        run(&host.repo, &["checkout", "-q", "-b", branch, "main"]);
        change(&host.repo);
        run(&host.repo, &["add", "-A"]);
        let message = format!("feat: {branch}");
        run(
            &host.repo,
            &["commit", "-q", "--allow-empty", "-m", &message],
        );
        run(&host.repo, &["checkout", "-q", "main"]);
        host.session(branch, Lifecycle::Closed);
    }
    let cold = rows_at(&host, "full");
    assert_eq!(cold, rows_at(&host, "full"), "from the cache");
    assert_eq!(cold, uncached_at(&host, "full"));
    for (branch, _, negative) in branches {
        let by_path = run(
            &host.repo,
            &["diff", "--numstat", "--no-renames", "main", branch],
        );
        let (mut added, mut removed) = (0, 0);
        for line in by_path.lines() {
            let mut counts = line
                .split('\t')
                .map(|count| count.parse::<u64>().unwrap_or(0));
            added += counts.next().unwrap();
            removed += counts.next().unwrap();
        }
        let expected = (removed > added).then_some((added, removed));
        assert_eq!(expected, negative, "the premise: {branch}: {by_path}");
        let counted = row(&cold, branch).get("net_negative").map(|lines| {
            (
                lines["added"].as_u64().unwrap(),
                lines["removed"].as_u64().unwrap(),
            )
        });
        assert_eq!(counted, expected, "{branch}");
    }
}

#[test]
fn a_due_cleanup_removes_the_answers_of_positions_no_checkout_has() {
    let host = Host::new();
    let stays = wide_branch(&host, "wide/stays");
    let moves = wide_branch(&host, "wide/moves");
    let deleted = wide_branch(&host, "wide/deleted");
    let tagged = wide_branch(&host, "wide/tagged");
    // A second checkout whose copies stand somewhere of their own, so each is read there.
    let copy = host.second_checkout();
    Host::diverge(&copy, "wide/stays");
    let elsewhere = run(&copy, &["rev-parse", "wide/stays"]);
    let cache = Cache::of(&host);
    // Every copy a holder read asks about is its own checkout's, so ask each checkout.
    for repo in [&host.repo, &copy] {
        onevcs::landing_status("wide/stays", Some(repo.to_str().unwrap())).unwrap();
    }
    rows_at(&host, "full");
    for tip in [&stays, &moves, &deleted, &tagged, &elsewhere] {
        assert!(!cache.records_about(tip).is_empty(), "the premise: {tip}");
    }
    let entries_about =
        |tip: &str| -> Vec<String> { cache.records_about(tip).iter().flat_map(named_by).collect() };
    let kept = entries_about(&stays);
    let (gone_moves, gone_deleted) = (entries_about(&moves), entries_about(&deleted));
    let kept_tagged = entries_about(&tagged);
    let there = entries_about(&elsewhere);

    run(&host.repo, &["checkout", "-q", "wide/moves"]);
    run(
        &host.repo,
        &["commit", "-q", "--allow-empty", "-m", "chore: on"],
    );
    run(&host.repo, &["checkout", "-q", "main"]);
    run(&host.repo, &["branch", "-q", "-D", "wide/deleted"]);
    // Deleted too, and its tip is still the commit an annotated tag names.
    run(
        &host.repo,
        &["tag", "-a", "-m", "kept", "kept", "wide/tagged"],
    );
    run(&host.repo, &["branch", "-q", "-D", "wide/tagged"]);
    // Still there, and not a repository this can read.
    let hidden = host.root.join("hidden.git");
    std::fs::rename(copy.join(".git"), &hidden).unwrap();

    cache.close_one("work/first");
    for (tip, entries) in [(&moves, &gone_moves), (&deleted, &gone_deleted)] {
        assert_eq!(cache.records_about(tip), Vec::<Value>::new());
        let shared: BTreeSet<&String> = kept.iter().chain(&there).chain(&kept_tagged).collect();
        for name in entries.iter().filter(|name| !shared.contains(name)) {
            assert!(!cache.holds("git", name), "{name} went with its record");
        }
    }
    assert!(!cache.records_about(&stays).is_empty(), "still at its tip");
    assert!(
        !cache.records_about(&tagged).is_empty(),
        "still the commit of a ref"
    );
    assert!(
        !cache.records_about(&elsewhere).is_empty(),
        "a checkout that cannot be read keeps its records"
    );
    for name in there.iter().filter(|name| !gone_moves.contains(name)) {
        assert!(cache.holds("git", name), "{name} is kept with its record");
    }

    // And one that is gone does not.
    std::fs::remove_dir_all(&copy).unwrap();
    cache.make_due();
    cache.close_one("work/second");
    assert_eq!(cache.records_about(&elsewhere), Vec::<Value>::new());
    for name in there
        .iter()
        .filter(|name| !kept.contains(name) && !kept_tagged.contains(name))
    {
        assert!(!cache.holds("git", name), "{name} went with its checkout");
    }
    assert!(!cache.records_about(&stays).is_empty(), "still at its tip");
}

/// A loose object's file in a checkout's own store.
fn loose_object(repo: &Path, id: &str) -> PathBuf {
    repo.join(".git/objects").join(&id[..2]).join(&id[2..])
}

/// Replace a loose object's file, which git leaves read-only.
fn damage(object: &Path, contents: &[u8]) {
    std::fs::remove_file(object).unwrap();
    std::fs::write(object, contents).unwrap();
}

#[test]
fn a_tag_that_cannot_be_read_keeps_a_checkouts_records_and_a_ref_at_no_commit_keeps_none() {
    let host = Host::new();
    for branch in ["wide/deleted", "wide/missing"] {
        wide_branch(&host, branch);
    }
    // A checkout no session is cut from, whose copies stand where no other ref does.
    let copy = host.second_checkout();
    let cache = Cache::of(&host);
    let [deleted, missing] = ["wide/deleted", "wide/missing"].map(|branch| {
        Host::diverge(&copy, branch);
        onevcs::landing_status(branch, Some(copy.to_str().unwrap())).unwrap();
        run(&copy, &["rev-parse", branch])
    });
    for tip in [&deleted, &missing] {
        assert!(!cache.records_about(tip).is_empty(), "the premise: {tip}");
    }
    let tag = |name: &str, at: &str| {
        run(&copy, &["tag", "-a", "-m", name, name, at]);
        run(&copy, &["rev-parse", &format!("refs/tags/{name}")])
    };
    // Two tags deep, so that the one which says what is named is not the ref's own object.
    let inner = loose_object(&copy, &tag("inner", "wide/deleted"));
    tag("outer", "inner");
    run(&copy, &["tag", "-d", "inner"]);
    run(&copy, &["branch", "-q", "-D", "wide/deleted"]);

    // A tag that is cut short, is not an object, or is gone may be the one thing naming a
    // commit, so nothing recorded in its checkout is judged.
    let whole = std::fs::read(&inner).unwrap();
    for (at, contents) in [&whole[..whole.len() / 2], b"", b"not an object"]
        .into_iter()
        .enumerate()
    {
        damage(&inner, contents);
        cache.make_due();
        cache.close_one(&format!("work/damaged-{at}"));
        assert_finished(&cache.cleanup().unwrap(), false);
        assert!(!cache.records_about(&deleted).is_empty(), "damage {at}");
    }
    std::fs::remove_file(&inner).unwrap();
    cache.make_due();
    cache.close_one("work/tag-gone");
    assert!(
        !cache.records_about(&deleted).is_empty(),
        "a tag that is gone"
    );

    // Whole again and at a tree, as a ref may be directly: read, and naming no commit.
    run(&copy, &["update-ref", "-d", "refs/tags/outer"]);
    tag("of-a-tree", "main^{tree}");
    run(&copy, &["update-ref", "refs/tags/tree", "main^{tree}"]);
    // A commit the store has lost is still the one a ref is at.
    let lost = loose_object(&copy, &missing);
    let kept = host.root.join("lost-object");
    std::fs::rename(&lost, &kept).unwrap();
    cache.make_due();
    cache.close_one("work/readable");
    assert_eq!(cache.records_about(&deleted), Vec::<Value>::new());
    assert!(
        !cache.records_about(&missing).is_empty(),
        "still at its tip"
    );

    std::fs::rename(&kept, &lost).unwrap();
    assert_eq!(rows_at(&host, "full"), uncached_at(&host, "full"));
}

#[test]
fn a_tag_in_a_store_a_checkout_borrows_through_another_is_read_where_it_is() {
    let host = Host::new();
    for branch in ["wide/tagged", "wide/deleted"] {
        wide_branch(&host, branch);
    }
    let copy = host.second_checkout();
    let cache = Cache::of(&host);
    let [tagged, deleted] = ["wide/tagged", "wide/deleted"].map(|branch| {
        Host::diverge(&copy, branch);
        onevcs::landing_status(branch, Some(copy.to_str().unwrap())).unwrap();
        run(&copy, &["rev-parse", branch])
    });
    run(&copy, &["tag", "-a", "-m", "kept", "kept", "wide/tagged"]);
    let tag = run(&copy, &["rev-parse", "refs/tags/kept"]);
    run(
        &copy,
        &["branch", "-q", "-D", "wide/tagged", "wide/deleted"],
    );

    // The tag is in a store lent to the one this checkout borrows.
    let [near, far] = ["near", "far"].map(|name| host.root.join(name));
    let lend = |to: &Path, line: String| {
        std::fs::create_dir_all(to.join("info")).unwrap();
        std::fs::write(to.join("info/alternates"), line).unwrap();
    };
    let held = far.join(&tag[..2]).join(&tag[2..]);
    std::fs::create_dir_all(held.parent().unwrap()).unwrap();
    std::fs::rename(loose_object(&copy, &tag), &held).unwrap();
    lend(&copy.join(".git/objects"), format!("{}\n", near.display()));
    let lent = format!("# lent by far\n\n{}\n", far.display());
    lend(&near, lent.clone());
    assert_eq!(run(&copy, &["rev-parse", "kept^{commit}"]), tagged);

    let close = |context: &str, is_read: bool| {
        cache.make_due();
        cache.close_one("work/close");
        assert_finished(&cache.cleanup().unwrap(), false);
        let is_kept = |tip: &str| !cache.records_about(tip).is_empty();
        assert!(is_kept(&tagged), "{context}: the commit of a ref");
        assert_eq!(is_kept(&deleted), !is_read, "{context}");
    };
    let whole = std::fs::read(&held).unwrap();
    damage(&held, &whole[..whole.len() / 2]);
    close("a tag cut short in the far store", false);
    damage(&held, &whole);
    // A quoted path is one this does not read, and bytes that are no text are no path.
    lend(&near, format!("\"{}\"\n", far.display()));
    close("alternates this does not read", false);
    std::fs::write(near.join("info/alternates"), [0xff, b'\n']).unwrap();
    close("alternates that cannot be read", false);
    lend(&near, lent);
    close("whole", true);
}

/// `cleanup.json` by the fields the contract gives it.
fn assert_finished(cleanup: &Value, more: bool) {
    assert_eq!(cleanup["version"], 1, "{cleanup}");
    assert_eq!(cleanup["more"], more, "{cleanup}");
    assert_eq!(cleanup.get("after").is_some(), more, "{cleanup}");
    let finished = cleanup["finished_at"].as_str().unwrap();
    time::OffsetDateTime::parse(finished, &time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|why| panic!("{finished}: {why}"));
}

#[test]
fn a_due_cleanup_removes_other_formats_and_staged_files_past_a_day_and_unused_ones_past_fourteen() {
    let host = Host::new();
    wide_branch(&host, "wide/a");
    let cache = Cache::of(&host);
    derived(&host);
    let used = cache.entries();
    assert!(!used.is_empty() && !cache.names("stores").is_empty());

    // A file of this build's format, of another's, and one never finished, in each place.
    let formats = [
        ("git", r#"{"version":6,"#, r#"{"version":5,"#),
        ("stores", r#"{"version":6,"#, r#"{"version":7,"#),
        ("uses", r#"{"version":1,"#, r#"{"version":2,"#),
    ];
    let live = cache.records()[0].clone();
    for (directory, current, other) in formats {
        let current = if directory == "uses" {
            live.to_string()
        } else {
            format!("{current}\"rest\":0}}")
        };
        for (name, contents, age) in [
            (
                "other-young.json",
                format!("{other}\"rest\":0}}"),
                23 * HOUR,
            ),
            ("other-old.json", format!("{other}\"rest\":0}}"), 25 * HOUR),
            (".staged-young.tmp", "{".to_owned(), 23 * HOUR),
            (".staged-old.tmp", "{".to_owned(), 25 * HOUR),
            ("torn-old.json", "{".to_owned(), 25 * HOUR),
            ("current-used.json", current.clone(), 13 * DAY),
            ("current-unused.json", current, 15 * DAY),
        ] {
            cache.plant(directory, name, &contents, age);
        }
    }
    // Two of the documents beside a store's listing follow a line digesting them.
    let digest = onevcs_digest("");
    for (name, version) in [("digested.json", 6), ("digested-other.json", 5)] {
        let contents = format!("{digest}\n{{\"version\":{version},\"rest\":0}}");
        cache.plant("stores", name, &contents, 2 * DAY);
    }
    // Written long ago, and used since: the read that reuses a file says so on it.
    for directory in ["git", "stores", "uses"] {
        for name in cache.names(directory) {
            if name.len() == "0123456789abcdef".len() * 4 + ".json".len() {
                cache.age(directory, &name, 20 * DAY);
            }
        }
    }
    let rows = derived(&host);
    assert_eq!(rows, uncached_at(&host, "full"));

    cache.close_one("work/closed");
    for (directory, _, _) in formats {
        for (name, kept) in [
            ("other-young.json", true),
            ("other-old.json", false),
            (".staged-young.tmp", true),
            (".staged-old.tmp", false),
            ("torn-old.json", false),
            ("current-used.json", true),
            ("current-unused.json", false),
        ] {
            assert_eq!(cache.holds(directory, name), kept, "{directory}/{name}");
        }
    }
    assert!(cache.holds("stores", "digested.json"));
    assert!(!cache.holds("stores", "digested-other.json"));
    for name in &used {
        assert!(cache.holds("git", name), "{name} was used since");
    }
    assert_finished(&cache.cleanup().unwrap(), false);
    assert_eq!(derived(&host).len(), rows.len());
}

#[test]
fn a_reuse_says_so_on_a_file_at_most_once_a_day() {
    let host = Host::new();
    wide_branch(&host, "wide/a");
    let cache = Cache::of(&host);
    derived(&host);
    cache.age_everything(23 * HOUR);
    derived(&host);
    for name in cache.entries() {
        let path = cache.root.join("git").join(&name);
        assert!(age_of(&path) > 22 * HOUR, "{name} was used within the day");
    }
    cache.age_everything(25 * HOUR);
    derived(&host);
    for directory in ["git", "stores", "uses"] {
        for name in cache.names(directory) {
            let path = cache.root.join(directory).join(&name);
            assert!(age_of(&path) < HOUR, "{directory}/{name} is used now");
        }
    }
}

#[test]
fn a_store_document_a_read_turns_down_is_not_marked_as_used() {
    let host = Host::new();
    wide_branch(&host, "wide/a");
    let cache = Cache::of(&host);
    derived(&host);
    let digested = |name: &String| name.ends_with(".whole.json") || name.ends_with(".sound.json");
    let documents: Vec<String> = cache.names("stores").into_iter().filter(digested).collect();
    assert!(
        documents.len() >= 2,
        "the premise: both kinds: {documents:?}"
    );
    for (field, value) in [("version", json!(5)), ("store", json!("/elsewhere"))] {
        cache.forget();
        derived(&host);
        for name in &documents {
            let path = cache.root.join("stores").join(name);
            let contents = std::fs::read_to_string(&path).unwrap();
            let mut document: Value =
                serde_json::from_str(contents.split_once('\n').unwrap().1).unwrap();
            document[field] = value.clone();
            let body = document.to_string();
            cache.plant(
                "stores",
                name,
                &format!("{}\n{body}", onevcs_digest(&body)),
                2 * DAY,
            );
        }
        // Nothing may be replaced, so what a read does to a file it turns down stays to see.
        let stores = cache.root.join("stores");
        let allow = |mode| {
            std::fs::set_permissions(&stores, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        allow(0o555);
        let rows = derived(&host);
        allow(0o755);
        assert_eq!(rows, uncached_at(&host, "full"), "{field}");
        for name in &documents {
            let age = age_of(&stores.join(name));
            assert!(age > DAY, "{name}, another {field}: used {age:?} ago");
        }
    }
}

/// `count` files of one content and age, named in order from `prefix`.
fn plant_many(cache: &Cache<'_>, prefix: &str, count: usize, contents: &str) {
    let first = format!("{prefix}-00000.json");
    cache.plant("git", &first, contents, 2 * DAY);
    let directory = cache.root.join("git");
    // Links of one file: a pass opens and removes each name by itself.
    for at in 1..count {
        std::fs::hard_link(
            directory.join(&first),
            directory.join(format!("{prefix}-{at:05}.json")),
        )
        .unwrap();
    }
}

#[test]
fn a_cache_past_one_pass_is_cleaned_over_the_next_closes_and_then_left_for_an_hour() {
    let host = Host::new();
    let cache = Cache::of(&host);
    // More files to keep than one pass may open, all before the ones to remove.
    plant_many(&cache, "a-kept", LIMIT + 500, r#"{"version":6,"rest":0}"#);
    plant_many(&cache, "b-other", LIMIT, r#"{"version":5,"rest":0}"#);

    cache.close_one("work/first");
    let first = cache.cleanup().unwrap();
    assert_finished(&first, true);
    assert!(cache.holds("git", "b-other-00000.json"), "not reached yet");
    // The file a pass stopped at may go before the next: its place is what is resumed.
    let after = first["after"].as_str().unwrap();
    std::fs::remove_file(cache.root.join(after)).unwrap();

    cache.close_one("work/second");
    assert_finished(&cache.cleanup().unwrap(), true);
    cache.drain();
    let last = cache.cleanup().unwrap();
    assert_finished(&last, false);
    let left = cache.entries();
    assert!(!left.iter().any(|name| name.starts_with("b-other")));
    let kept = left.iter().filter(|name| name.starts_with("a-kept"));
    assert_eq!(kept.count(), LIMIT + 499, "what is current is kept");

    let passes = cache.passes();
    for pass in &passes {
        let examined = pass["examined"].as_u64().unwrap();
        assert!(examined <= LIMIT as u64, "{pass}");
    }
    let removed: u64 = passes.iter().map(|p| p["removed"].as_u64().unwrap()).sum();
    assert_eq!(removed, LIMIT as u64, "{passes:?}");

    // Nothing was left, so the next close within the hour makes no pass.
    cache.close_one("work/within-the-hour");
    assert_eq!(cache.cleanup().unwrap(), last);
    assert_eq!(cache.passes().len(), passes.len());

    // One an hour later does, and so does one that cannot tell where the last stopped.
    for (cleanup, context) in [
        (
            json!({"version": 1, "finished_at": "2020-01-01T00:00:00Z", "more": false}),
            "an hour later",
        ),
        (
            json!({"version": 1, "finished_at": "2020-01-01T00:00:00Z", "more": true, "after": "no such place"}),
            "from the beginning",
        ),
        (
            json!({"version": 1, "finished_at": "2020-01-01T00:00:00Z", "more": true, "after": "stores/a/b"}),
            "from the beginning too",
        ),
    ] {
        cache.plant("git", "0-first.json", r#"{"version":5}"#, 2 * DAY);
        std::fs::write(cache.root.join("cleanup.json"), cleanup.to_string()).unwrap();
        cache.close_one("work/later");
        assert_finished(&cache.cleanup().unwrap(), true);
        assert!(!cache.holds("git", "0-first.json"), "{context}");
    }
}

#[test]
fn a_record_naming_more_files_than_one_pass_may_remove_goes_with_the_last_of_them() {
    let host = Host::new();
    let tip = wide_branch(&host, "wide/a");
    let cache = Cache::of(&host);
    rows_at(&host, "full");
    let mut record = cache.records_about(&tip)[0].clone();
    let kept = cache.entries();
    // A position no checkout has, whose work used more than one pass may delete.
    let entries: Vec<String> = (0..LIMIT + 10)
        .map(|at| format!("{at:064x}.json"))
        .collect();
    let contents = r#"{"version":6,"rest":0}"#;
    cache.plant("git", &entries[0], contents, Duration::ZERO);
    let directory = cache.root.join("git");
    for name in &entries[1..] {
        std::fs::hard_link(directory.join(&entries[0]), directory.join(name)).unwrap();
    }
    record["about"] = json!("refs/heads/gone");
    record["entries"] = json!(entries);
    let name = &entries[0];
    cache.plant("uses", name, &record.to_string(), Duration::ZERO);

    cache.close_one("work/first");
    let first = cache.cleanup().unwrap();
    assert_eq!(first["more"], true, "{first}");
    assert!(cache.holds("uses", name), "it still names what is left");
    cache.drain();
    assert_finished(&cache.cleanup().unwrap(), false);
    assert!(!cache.holds("uses", name));
    assert_eq!(cache.entries(), kept, "and what is in use stays");
    for pass in cache.passes() {
        let examined = pass["examined"].as_u64().unwrap();
        assert!(examined <= LIMIT as u64, "{pass}");
    }
}

/// Files for a pass to remove, after two records whose checkouts `checkout` answers for, and
/// the names of those records.
fn plant_backlog(cache: &Cache<'_>, checkout: impl Fn(&str) -> PathBuf) -> [String; 2] {
    let entries = [1, 2].map(|at| format!("{at:064x}.json"));
    for entry in &entries {
        cache.plant("git", entry, r#"{"version":6,"rest":0}"#, Duration::ZERO);
    }
    let records = ["a", "b"].map(|name| {
        let record = json!({
            "version": 1,
            "reader": "recovery",
            "checkout": checkout(name),
            "about": "refs/heads/gone",
            "against": "0".repeat(40),
            "entries": if name == "a" { &entries[..] } else { &[] },
        });
        let file = format!("{name}.json");
        cache.plant("uses", &file, &record.to_string(), Duration::ZERO);
        file
    });
    for directory in ["git", "stores"] {
        cache.plant(directory, "kept.json", r#"{"version":6,"rest":0}"#, 2 * DAY);
        cache.plant(directory, "other.json", r#"{"version":5}"#, 2 * DAY);
    }
    records
}

/// A checkout whose refs take as long to read as whoever writes `packed-refs` takes.
fn slow_checkout(host: &Host, name: &str) -> PathBuf {
    let slow = host.root.join(name);
    let (from, to) = (host.repo.to_str().unwrap(), slow.to_str().unwrap());
    run(&host.root, &["clone", "-q", from, to]);
    // So that every ref it has is a file of its own, and nothing else asks for the packed ones.
    run(&slow, &["remote", "remove", "origin"]);
    let packed = slow.join(".git/packed-refs");
    let _ = std::fs::remove_file(&packed);
    let made = std::process::Command::new("mkfifo").arg(&packed).status();
    assert!(made.unwrap().success());
    slow
}

/// Close a session whose pass reads `checkout`, one of the `slow`, which takes it all the
/// time it has.
fn close_out_of_time(cache: &Cache<'_>, checkout: &Path, slow: &[PathBuf; 2]) {
    let token = cache.open("work/out-of-time");
    std::thread::scope(|scope| {
        let close = scope.spawn(|| cache.close(&token));
        // Opens only while the pass is reading, which waits until this is closed again.
        let write = |checkout: &Path| {
            std::fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(checkout.join(".git/packed-refs"))
        };
        let mut has_waited = false;
        while !close.is_finished() {
            // Its time goes in the first read; any other is answered at once.
            for at in slow {
                if let (Ok(_writing), false, true) = (write(at), has_waited, at == checkout) {
                    std::thread::sleep(WORK);
                    has_waited = true;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(has_waited, "the pass read {}", checkout.display());
    });
}

#[test]
fn a_pass_whose_time_runs_out_says_where_it_stopped_and_later_closes_finish_the_job() {
    let host = Host::new();
    let cache = Cache::of(&host);
    let slow = ["a", "b"].map(|name| slow_checkout(&host, name));
    let [first, second] = plant_backlog(&cache, |name| host.root.join(name));
    let left = || ["uses", "git", "stores"].map(|directory| cache.names(directory));

    // Out of time before it has dealt with anything, it still removes one file, and the
    // record stays to name the other.
    close_out_of_time(&cache, &slow[0], &slow);
    let stopped = cache.cleanup().unwrap();
    assert_eq!(stopped["more"], true, "{stopped}");
    assert_eq!(left().map(|names| names.len()), [2, 3, 2], "{:?}", left());

    // So each that follows gets further, and says where.
    for (at, record, files) in [(0, &first, [1, 2, 2]), (1, &second, [0, 2, 2])] {
        close_out_of_time(&cache, &slow[at], &slow);
        let stopped = cache.cleanup().unwrap();
        assert_finished(&stopped, true);
        assert_eq!(stopped["after"], format!("uses/{record}"));
        assert_eq!(left().map(|names| names.len()), files, "{:?}", left());
    }
    cache.close_one("work/in-time");
    assert_finished(&cache.cleanup().unwrap(), false);

    // What is gone is what one pass with time enough removes.
    let quick = Host::new();
    let at_once = Cache::of(&quick);
    plant_backlog(&at_once, |_| quick.repo.clone());
    at_once.close_one("work/at-once");
    assert_finished(&at_once.cleanup().unwrap(), false);
    let expected = ["uses", "git", "stores"].map(|directory| at_once.names(directory));
    assert_eq!(left(), expected);
    assert!(cache.holds("git", "kept.json") && !cache.holds("git", "other.json"));
}

#[test]
fn a_close_that_meets_a_running_pass_leaves_it_to_that_one() {
    let host = Host::new();
    let cache = Cache::of(&host);
    cache.plant("git", "other.json", r#"{"version":5}"#, 2 * DAY);
    let token = cache.open("work/a");
    let lock = host
        .home
        .join("locks")
        .join(format!("{}.lock", onevcs_digest("recovery-cache-cleanup")));
    std::fs::write(&lock, "").unwrap();
    let running = World::occupy(&lock);
    cache.close(&token);
    assert_eq!(cache.cleanup(), None, "no pass was made");
    assert!(cache.holds("git", "other.json"));
    drop(running);
    cache.close_one("work/b");
    assert!(!cache.holds("git", "other.json"));
}

#[test]
fn reads_racing_a_cleanup_answer_what_an_uncached_read_does() {
    let host = Host::new();
    for branch in ["wide/a", "wide/b"] {
        wide_branch(&host, branch);
    }
    finished_branches(&host);
    // A session's open fetches, so the origin has to hold what the checkout says it does.
    run(&host.repo, &["push", "-q", "origin", "main"]);
    let cache = Cache::of(&host);
    let expected = uncached_at(&host, "full");
    // Every entry is one the pass removes, so a read finds it there or gone at any step.
    rows_at(&host, "full");
    let sessions: Vec<String> = (0..6).map(|at| cache.open(&format!("work/{at}"))).collect();
    std::thread::scope(|scope| {
        let readers: Vec<_> = (0..3)
            .map(|_| {
                scope.spawn(|| {
                    for _ in 0..6 {
                        let mut rows = rows_at(&host, "full");
                        rows.retain(|row| {
                            let branch = row["branch"]["branch"].as_str().unwrap();
                            branch.starts_with("wide/")
                        });
                        assert_same_rows(&rows, &expected);
                    }
                })
            })
            .collect();
        for token in &sessions {
            for name in cache.entries() {
                let path = cache.root.join("git").join(name);
                if let Ok(file) = std::fs::File::open(path) {
                    let _ = file.set_modified(SystemTime::now() - 15 * DAY);
                }
            }
            cache.make_due();
            cache.close(token);
        }
        for reader in readers {
            reader.join().unwrap();
        }
    });
    let passes = cache.passes();
    assert_eq!(passes.len(), sessions.len());
    assert!(
        passes.iter().any(|pass| pass["removed"] != 0),
        "the premise: a pass removed what the readers use: {passes:?}"
    );
}

#[test]
fn damaged_records_and_a_cache_that_cannot_be_written_change_no_answer_and_fail_no_close() {
    let host = Host::new();
    wide_branch(&host, "wide/a");
    let cache = Cache::of(&host);
    let expected = uncached_at(&host, "full");
    let holds = |context: &str, branch: &str| {
        assert_eq!(rows_at(&host, "full"), expected, "{context}");
        cache.make_due();
        cache.close_one(branch);
        assert_eq!(rows_at(&host, "full"), expected, "{context}, after a close");
        // The close's own branch is at the base, so it adds no row.
    };
    rows_at(&host, "full");

    // A record that names a file outside the cache is a damaged one, and takes nothing.
    let outside = host.home.join("registry.json");
    let whole = cache.records()[0].clone();
    let mut record = whole.clone();
    record["entries"] = json!(["../../../../registry.json"]);
    record["about"] = json!("refs/heads/gone");
    for name in cache.names("uses") {
        let path = cache.root.join("uses").join(&name);
        let of = |field: &str, value: &str| {
            let mut record = whole.clone();
            record[field] = json!(value);
            record.to_string()
        };
        for contents in [
            "",
            "{",
            "[]",
            &record.to_string(),
            &of("reader", "another"),
            &of("about", "refs/heads/a..b"),
            &of("against", "main"),
        ] {
            std::fs::write(&path, contents).unwrap();
            holds("a damaged uses record", "work/record");
        }
    }
    assert!(outside.exists());
    rows_at(&host, "full");
    let stored = cache.entries();
    for record in cache.records() {
        assert!(named_by(&record).iter().all(|name| stored.contains(name)));
    }

    let now = cache.cleanup().unwrap()["finished_at"].clone();
    for contents in [
        String::new(),
        "{".to_owned(),
        "[]".to_owned(),
        json!({"version": 9, "finished_at": now, "more": false}).to_string(),
        json!({"version": 1, "finished_at": "yesterday", "more": false}).to_string(),
        // A clock that was wrong once must not stop every pass until it comes round.
        json!({"version": 1, "finished_at": "2099-01-01T00:00:00Z", "more": false}).to_string(),
    ] {
        std::fs::write(cache.root.join("cleanup.json"), &contents).unwrap();
        let passes = cache.passes().len();
        cache.close_one("work/cleanup");
        assert_eq!(cache.passes().len(), passes + 1, "{contents}");
        assert_finished(&cache.cleanup().unwrap(), false);
        assert_eq!(rows_at(&host, "full"), expected, "a damaged cleanup.json");
    }

    // Read-only, warm and then holding nothing.
    for warm in [true, false] {
        if !warm {
            for name in cache.entries() {
                std::fs::remove_file(cache.root.join("git").join(name)).unwrap();
            }
        }
        let allow = |mode| {
            for directory in ["git", "stores", "uses", ""] {
                let path = cache.root.join(directory);
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
            }
        };
        cache.age_everything(20 * DAY);
        cache.plant("git", "unused.json", r#"{"version":6}"#, 20 * DAY);
        // Due, so the close makes a pass that can neither delete nor say how it ended.
        cache.make_due();
        let passes = cache.passes().len();
        allow(0o555);
        assert_eq!(rows_at(&host, "full"), expected, "read-only, warm: {warm}");
        cache.close_one("work/read-only");
        assert_eq!(rows_at(&host, "full"), expected, "read-only, warm: {warm}");
        allow(0o755);
        let made = cache.passes().split_off(passes);
        assert_eq!(made.len(), 1, "the premise: a pass was due: {made:?}");
        assert_eq!(made[0]["removed"], 0, "{made:?}");
        assert!(cache.holds("git", "unused.json"), "it could not be deleted");
        assert_eq!(cache.cleanup(), None, "nor its end be saved");

        // So the next close is still due one, and its pass can.
        cache.close_one("work/writable");
        assert!(!cache.holds("git", "unused.json"));
        assert_finished(&cache.cleanup().unwrap(), false);
        assert_eq!(rows_at(&host, "full"), expected, "writable, warm: {warm}");
    }

    // A file where the cache's directory belongs, which no permission gets round.
    cache.forget();
    std::fs::write(&cache.root, "").unwrap();
    assert_eq!(rows_at(&host, "full"), expected, "no directory at all");
    cache.close_one("work/no-directory");
    assert_eq!(rows_at(&host, "full"), expected, "no directory at all");

    // Nor does an account of the pass that cannot be written.
    std::fs::remove_file(&cache.root).unwrap();
    rows_at(&host, "full");
    std::fs::create_dir(cache.diagnostics().with_extension("d")).unwrap();
    let token = cache.open("work/diagnostics");
    host.binary()
        .env(
            "ONEVCS_CLEANUP_DIAGNOSTICS",
            cache.diagnostics().with_extension("d"),
        )
        .args(["session", "close", &token])
        .assert()
        .success();
    assert_finished(&cache.cleanup().unwrap(), false);
}

/// Everything a pass says of itself: the keys `docs/contract.md` names, in numbers, a time
/// and a flag, so nothing in it can be what a file, repository or branch is called.
#[test]
fn a_pass_says_exactly_what_the_contract_states_and_names_nothing() {
    let contract = workspace_root().join("docs/contract.md");
    let contract = std::fs::read_to_string(contract).unwrap();
    let (_, stated) = contract
        .split_once("Where `ONEVCS_CLEANUP_DIAGNOSTICS` names a file")
        .expect("the contract states the diagnostics");
    let (stated, _) = stated.split_once(". It names no file").unwrap();
    let stated: BTreeSet<&str> = stated.split('`').skip(1).step_by(2).collect();

    let host = Host::new();
    wide_branch(&host, "wide/a");
    let cache = Cache::of(&host);
    rows_at(&host, "full");
    cache.plant("git", "other.json", r#"{"version":5}"#, 2 * DAY);
    cache.close_one("work/a");
    let passes = cache.passes();
    let [pass] = &passes[..] else {
        panic!("one pass, one line: {passes:?}");
    };
    let pass = pass.as_object().unwrap();
    assert_eq!(
        pass.keys().map(String::as_str).collect::<BTreeSet<_>>(),
        stated
    );
    assert_eq!(
        pass["finished_at"],
        cache.cleanup().unwrap()["finished_at"],
        "the one text in it is the time"
    );
    for count in ["pid", "took_ms", "listed", "examined", "removed"] {
        assert!(pass[count].is_u64(), "{count}: {pass:?}");
    }
    assert!(pass["more"].is_boolean(), "{pass:?}");
    let left: usize = ["git", "stores", "uses"]
        .map(|directory| cache.names(directory).len())
        .iter()
        .sum();
    assert_eq!(pass["listed"], left + 1, "the one it removed, and the rest");
    assert_eq!(pass["removed"], 1);
}

#[test]
fn a_cleanup_touches_nothing_but_the_cache() {
    let host = Host::new();
    let tip = wide_branch(&host, "wide/a");
    wide_branch(&host, "wide/b");
    let copy = host.second_checkout();
    let cache = Cache::of(&host);
    rows_at(&host, "full");
    let token = cache.open("work/a");
    cache.close(&token);
    run(&host.repo, &["branch", "-q", "-D", "wide/b"]);
    cache.plant("git", "other.json", r#"{"version":5}"#, 2 * DAY);
    cache.plant("git", "unused.json", r#"{"version":6}"#, 15 * DAY);

    let everything_else = || -> BTreeMap<PathBuf, Vec<u8>> {
        let mut files = list(&host.home);
        files.retain(|path, _| {
            let inside = path.strip_prefix(&cache.root).ok();
            !inside.is_some_and(|inside| {
                ["git", "stores", "uses", "cleanup.json"]
                    .iter()
                    .any(|owned| inside.starts_with(owned))
            })
        });
        files
    };
    let changed = |before: &BTreeMap<PathBuf, Vec<u8>>, after: &BTreeMap<PathBuf, Vec<u8>>| {
        before
            .iter()
            .filter(|(path, bytes)| after.get(*path) != Some(*bytes))
            .chain(after.iter().filter(|(path, _)| !before.contains_key(*path)))
            .map(|(path, _)| path.clone())
            .collect::<BTreeSet<PathBuf>>()
    };
    let refs = || {
        [&host.repo, &copy, &host.root.join("origin.git")].map(|repo| run(repo, &["for-each-ref"]))
    };
    // The same close asked again with no pass due, which is what a close by itself writes.
    let before = everything_else();
    cache.close(&token);
    assert!(
        cache.holds("git", "other.json"),
        "the premise: none was due"
    );
    let (files, at) = (everything_else(), refs());
    let by_itself = changed(&before, &files);

    cache.make_due();
    let passes = cache.passes().len();
    cache.close(&token);
    assert_eq!(cache.passes().len(), passes + 1);
    assert!(cache.passes().last().unwrap()["removed"].as_u64() > Some(2));
    assert!(!cache.holds("git", "other.json") && !cache.holds("git", "unused.json"));
    assert!(!cache.records_about(&tip).is_empty());

    let with_a_pass = changed(&files, &everything_else());
    let turn = host
        .home
        .join("locks")
        .join(format!("{}.lock", onevcs_digest("recovery-cache-cleanup")));
    let added: Vec<&PathBuf> = with_a_pass
        .difference(&by_itself)
        .filter(|path| **path != turn)
        .collect();
    assert_eq!(added, Vec::<&PathBuf>::new());
    assert_eq!(refs(), at);
}
