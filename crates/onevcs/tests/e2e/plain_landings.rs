//! A landing that plainly holds everything its branch has is told so without starting a
//! merge, and nothing else is.
//!
//! The answer decides whether a branch is finished, and other verbs remove branches on it,
//! so it is held to git here: for every shape below, where no merge was started git's own
//! `merge-tree --write-tree` of the two commits is clean and writes the landing's very tree,
//! and the landing read answers what the same read answers with nothing reused.

// llmlint: ignore-file[e2e_not_mocked] the only substitution is `git` by a shim that logs
// each invocation and then execs the real git, which is how a merge that was not started is
// told from one that was.
// llmlint: ignore-file[tests_mirror_real_usage] the typed landing read is the public surface
// a consumer links. Commits are written with plumbing because several shapes — a submodule
// nobody cloned, a tree that is missing — are ones no porcelain makes on request.

use std::collections::BTreeMap;
use std::path::Path;

use onevcs::{testing, Lifecycle};
use serde_json::{json, Value};

use super::decisions_support::{run, with_shim, Host};

/// What a commit holds: each path with its mode and its content, or the object it names.
type Files = BTreeMap<&'static str, (&'static str, &'static str)>;

const FILE: &str = "100644";
const PROGRAM: &str = "100755";
const LINK: &str = "120000";
const SUBMODULE: &str = "160000";

/// What every shape's branch and landing fork from.
const FORK: &[(&str, &str, &str)] = &[
    ("kept.txt", FILE, "one\ntwo\nthree\nfour\nfive\n"),
    ("edited.txt", FILE, "a\nb\nc\nd\ne\nf\ng\nh\n"),
    ("other.txt", FILE, "other one\nother two\nother three\n"),
    (
        "moved/first.txt",
        FILE,
        "the first of a directory\nof two\n",
    ),
    (
        "moved/second.txt",
        FILE,
        "the second of a directory\nof two\n",
    ),
    ("image.bin", FILE, "\u{1}\u{2}image\u{0}one"),
    ("driven.lock", FILE, "locked one\n"),
    ("link", LINK, "kept.txt"),
    (
        "module",
        SUBMODULE,
        "1111111111111111111111111111111111111111",
    ),
];

/// One change to a commit's files.
enum Edit {
    Put(&'static str, &'static str, &'static str),
    Drop(&'static str),
}
use Edit::{Drop, Put};

fn with(files: &Files, edits: &[Edit]) -> Files {
    let mut files = files.clone();
    for edit in edits {
        match edit {
            Put(path, mode, content) => {
                files.insert(path, (mode, content));
            }
            Drop(path) => {
                assert!(files.remove(path).is_some(), "{path} is there to drop");
            }
        }
    }
    files
}

/// Commit `files` on `parents` without touching the checkout.
fn commit(host: &Host, files: &Files, parents: &[&str], message: &str) -> String {
    let index = host.root.join("shape.index");
    let _ = std::fs::remove_file(&index);
    let git = |args: &[&str], input: &str| -> String {
        use std::io::Write as _;
        let mut child = std::process::Command::new("git")
            .args(args)
            .current_dir(&host.repo)
            .env("GIT_INDEX_FILE", &index)
            .env("GIT_AUTHOR_NAME", "Fixture")
            .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
            .env("GIT_COMMITTER_NAME", "Fixture")
            .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "git {args:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    let mut listed = String::new();
    for (path, (mode, content)) in files {
        let object = match *mode {
            SUBMODULE => (*content).to_owned(),
            _ => git(&["hash-object", "-w", "--stdin"], content),
        };
        listed.push_str(&format!("{mode} {object}\t{path}\n"));
    }
    git(&["update-index", "--add", "--index-info"], &listed);
    let tree = git(&["write-tree"], "");
    let mut args = vec!["commit-tree", &tree, "-m", message];
    for parent in parents {
        args.extend(["-p", parent]);
    }
    git(&args, "")
}

/// A branch and the base commit whose trailer says it landed the branch.
struct Landing {
    branch: String,
    tip: String,
    landing: String,
}

/// Cut `name` from the base, and land it as `landed` says.
fn landing(host: &Host, name: &str, branched: &[Edit], landed: &[Edit]) -> Landing {
    let fork: Files = FORK
        .iter()
        .map(|(path, mode, content)| (*path, (*mode, *content)))
        .collect();
    let base = run(&host.repo, &["rev-parse", "main"]);
    let fork_commit = commit(host, &fork, &[&base], &format!("chore: before {name}"));
    let tip = commit(
        host,
        &with(&fork, branched),
        &[&fork_commit],
        &format!("feat: {name}"),
    );
    let landing = commit(
        host,
        &with(&fork, landed),
        &[&fork_commit],
        &landed_message(name, &tip),
    );
    record(host, name, &tip, &landing)
}

fn landed_message(name: &str, tip: &str) -> String {
    format!(
        "feat: {name}, landed\n\n{} {tip}",
        testing::landing_trailer()
    )
}

/// Put the branch and the base where the commits are, as a session and a fetch leave them.
fn record(host: &Host, name: &str, tip: &str, landing: &str) -> Landing {
    let branch = format!("shape/{}", name.replace([' ', ','], "-"));
    let put = |name: &str, commit: &str| run(&host.repo, &["update-ref", name, commit]);
    put(&format!("refs/heads/{branch}"), tip);
    put("refs/heads/main", landing);
    put("refs/remotes/origin/main", landing);
    host.session(&branch, Lifecycle::Closed);
    Landing {
        branch,
        tip: tip.to_owned(),
        landing: landing.to_owned(),
    }
}

/// What git's own merge of the two says: whether the landing holds all the branch has.
fn git_says(repo: &Path, shape: &Landing) -> Option<bool> {
    let merged = std::process::Command::new("git")
        .args(["merge-tree", "--write-tree", &shape.landing, &shape.tip])
        .current_dir(repo)
        .output()
        .unwrap();
    match merged.status.code() {
        Some(0) => {
            let tree = String::from_utf8(merged.stdout).unwrap();
            let landed = format!("{}^{{tree}}", shape.landing);
            Some(tree.lines().next() == Some(run(repo, &["rev-parse", &landed]).as_str()))
        }
        Some(1) => Some(false),
        _ => None,
    }
}

/// The landing read's answer, or its refusal.
fn read(host: &Host, branch: &str) -> Value {
    match onevcs::landing_status(branch, Some(host.repo.to_str().unwrap())) {
        Ok(landed) => json!(landed),
        Err(_) => json!("refused"),
    }
}

/// Whether this shape's landing was decided with no merge started — and whatever decided
/// it, that the answer is git's.
fn decided_in_process(host: &Host, name: &str, shape: &Landing) -> bool {
    let mut answer = Value::Null;
    let started = with_shim(host, || answer = read(host, &shape.branch));
    let merged = started
        .iter()
        .any(|call| call.starts_with("merge-tree") && call.contains(&shape.tip));
    std::env::set_var("GIT_NAMESPACE", "");
    let uncached = read(host, &shape.branch);
    std::env::remove_var("GIT_NAMESPACE");
    assert_eq!(
        answer, uncached,
        "{name}: against a read that reuses nothing"
    );
    let says = git_says(&host.repo, shape);
    if !merged {
        assert_eq!(answer["state"], "yes", "{name}: {answer}");
        assert_eq!(says, Some(true), "{name}: git's own merge");
    }
    if let Some(all) = says {
        let state = if all { "yes" } else { "in-part" };
        assert_eq!(answer["state"], state, "{name}: {answer}");
    }
    !merged
}

const EDITED: &str = "a\nb, edited\nc\nd\ne\nf\ng\nh\n";
const EDITED_AND_MORE: &str = "a\nb, edited\nc\nd\ne\nf\ng\nh, and more\n";

#[test]
fn a_landing_is_told_in_process_only_where_gits_merge_changes_nothing() {
    let host = Host::new();
    // A driver for one path, named by the attributes the checkout has.
    std::fs::write(
        host.repo.join(".git/info/attributes"),
        "driven.lock merge=ours\n",
    )
    .unwrap();
    let edit = || Put("edited.txt", FILE, EDITED);
    // Each: its name, the branch's changes, the landing's, and whether it is plain.
    let shapes: Vec<(&str, Vec<Edit>, Vec<Edit>, bool)> = vec![
        ("a squash", vec![edit()], vec![edit()], true),
        (
            "a squash of added files",
            vec![Put("new/one.txt", FILE, "1\n"), Put("two.txt", FILE, "2\n")],
            vec![Put("new/one.txt", FILE, "1\n"), Put("two.txt", FILE, "2\n")],
            true,
        ),
        (
            "other paths edited and added beside it",
            vec![edit()],
            vec![
                edit(),
                Put("other.txt", FILE, "changed\n"),
                Put("beside/new.txt", FILE, "new\n"),
            ],
            true,
        ),
        (
            "the same path edited further",
            vec![edit()],
            vec![Put("edited.txt", FILE, EDITED_AND_MORE)],
            false,
        ),
        (
            "one of its paths lacking",
            vec![edit(), Put("other.txt", FILE, "changed\n")],
            vec![edit()],
            false,
        ),
        (
            "an added path lacking",
            vec![edit(), Put("new/one.txt", FILE, "1\n")],
            vec![edit()],
            false,
        ),
        (
            "an edited file renamed by the landing",
            vec![edit()],
            vec![Drop("edited.txt"), Put("renamed.txt", FILE, EDITED)],
            false,
        ),
        (
            "a directory moved by the landing",
            vec![Put("moved/third.txt", FILE, "third\n")],
            vec![
                Drop("moved/first.txt"),
                Drop("moved/second.txt"),
                Put("to/first.txt", FILE, FORK[3].2),
                Put("to/second.txt", FILE, FORK[4].2),
                Put("to/third.txt", FILE, "third\n"),
            ],
            false,
        ),
        (
            "a directory moved but for the added file",
            vec![Put("moved/third.txt", FILE, "third\n")],
            vec![
                Drop("moved/first.txt"),
                Drop("moved/second.txt"),
                Put("to/first.txt", FILE, FORK[3].2),
                Put("to/second.txt", FILE, FORK[4].2),
                Put("moved/third.txt", FILE, "third\n"),
            ],
            false,
        ),
        (
            "another file renamed onto an added path",
            vec![Put("added.txt", FILE, FORK[2].2)],
            vec![Drop("other.txt"), Put("added.txt", FILE, FORK[2].2)],
            false,
        ),
        (
            "a path the branch deletes",
            vec![edit(), Drop("other.txt")],
            vec![edit(), Drop("other.txt")],
            false,
        ),
        (
            "a path the branch renames",
            vec![Drop("other.txt"), Put("renamed.txt", FILE, FORK[2].2)],
            vec![Drop("other.txt"), Put("renamed.txt", FILE, FORK[2].2)],
            false,
        ),
        (
            "a mode alone",
            vec![Put("kept.txt", PROGRAM, FORK[0].2)],
            vec![Put("kept.txt", PROGRAM, FORK[0].2)],
            true,
        ),
        (
            "a mode alone lacking",
            vec![edit(), Put("kept.txt", PROGRAM, FORK[0].2)],
            vec![edit()],
            false,
        ),
        (
            "a symlink",
            vec![Put("link", LINK, "other.txt")],
            vec![Put("link", LINK, "other.txt")],
            true,
        ),
        (
            "a symlink to somewhere else",
            vec![Put("link", LINK, "other.txt")],
            vec![Put("link", LINK, "edited.txt")],
            false,
        ),
        (
            "a file made a symlink",
            vec![Put("kept.txt", LINK, "other.txt")],
            vec![Put("kept.txt", LINK, "other.txt")],
            true,
        ),
        (
            "a submodule",
            vec![Put(
                "module",
                SUBMODULE,
                "2222222222222222222222222222222222222222",
            )],
            vec![Put(
                "module",
                SUBMODULE,
                "2222222222222222222222222222222222222222",
            )],
            true,
        ),
        (
            "a submodule left behind",
            vec![
                edit(),
                Put(
                    "module",
                    SUBMODULE,
                    "2222222222222222222222222222222222222222",
                ),
            ],
            vec![edit()],
            false,
        ),
        (
            "a file made a directory",
            vec![Drop("other.txt"), Put("other.txt/inside", FILE, "in\n")],
            vec![Drop("other.txt"), Put("other.txt/inside", FILE, "in\n")],
            false,
        ),
        (
            "a directory made a file",
            vec![
                Drop("moved/first.txt"),
                Drop("moved/second.txt"),
                Put("moved", FILE, "a file\n"),
            ],
            vec![
                Drop("moved/first.txt"),
                Drop("moved/second.txt"),
                Put("moved", FILE, "a file\n"),
            ],
            false,
        ),
        (
            "a binary file",
            vec![Put("image.bin", FILE, "\u{1}\u{2}image\u{0}two")],
            vec![Put("image.bin", FILE, "\u{1}\u{2}image\u{0}two")],
            true,
        ),
        (
            "another binary file",
            vec![Put("image.bin", FILE, "\u{1}\u{2}image\u{0}two")],
            vec![Put("image.bin", FILE, "\u{1}\u{2}image\u{0}six")],
            false,
        ),
        (
            "a path with a merge driver",
            vec![Put("driven.lock", FILE, "locked two\n")],
            vec![Put("driven.lock", FILE, "locked two\n")],
            true,
        ),
        (
            "a path with a merge driver edited on both sides",
            vec![Put("driven.lock", FILE, "locked two\n")],
            vec![Put("driven.lock", FILE, "locked three\n")],
            false,
        ),
    ];
    for (name, branched, landed, plain) in &shapes {
        let shape = landing(&host, name, branched, landed);
        assert_eq!(decided_in_process(&host, name, &shape), *plain, "{name}");
    }
}

/// How much of a branch is above its landing is the same question put of each commit.
#[test]
fn the_commits_above_a_landing_are_counted_as_git_counts_them() {
    let host = Host::new();
    let fork: Files = FORK
        .iter()
        .map(|(path, mode, content)| (*path, (*mode, *content)))
        .collect();
    let base = run(&host.repo, &["rev-parse", "main"]);
    let root = commit(&host, &fork, &[&base], "chore: root");
    let mut files = fork.clone();
    let mut tips = vec![root.clone()];
    for (at, path) in ["one.txt", "two.txt", "three.txt", "four.txt"]
        .into_iter()
        .enumerate()
    {
        files = with(&files, &[Put(path, FILE, "added\n")]);
        let below = tips.last().unwrap().clone();
        tips.push(commit(&host, &files, &[&below], &format!("feat: {at}")));
    }
    // Landed when the branch held its first two commits, which the trailer names.
    let landed = with(
        &fork,
        &[
            Put("one.txt", FILE, "added\n"),
            Put("two.txt", FILE, "added\n"),
        ],
    );
    let message = landed_message("continued", &tips[2]);
    let landed = commit(&host, &landed, &[&root], &message);
    let shape = record(&host, "continued", &tips[4], &landed);
    let mut answer = Value::Null;
    let started = with_shim(&host, || answer = read(&host, &shape.branch));
    assert_eq!(answer["state"], "in-part", "{answer}");
    assert_eq!(answer["unlanded"], 2, "{answer}");
    let merged = |tip: &str| {
        let merge = |call: &&String| call.starts_with("merge-tree") && call.contains(tip);
        started.iter().filter(merge).count()
    };
    // The two above are git's to decide, and the first one held is told here.
    assert_eq!([2, 3, 4].map(|at| merged(&tips[at])), [0, 1, 1]);
    std::env::set_var("GIT_NAMESPACE", "");
    assert_eq!(answer, read(&host, &shape.branch));
    std::env::remove_var("GIT_NAMESPACE");
}

/// A driver the configuration defines is a context this crate leaves to git whole.
#[test]
fn a_configured_merge_driver_leaves_every_landing_to_gits_merge() {
    let host = Host::new();
    run(&host.repo, &["config", "merge.ours.driver", "true"]);
    let edited = || [Put("edited.txt", FILE, EDITED)];
    let shape = landing(&host, "a squash", &edited(), &edited());
    assert!(!decided_in_process(&host, "a squash", &shape));
}

#[test]
fn a_landing_with_two_merge_bases_or_none_is_left_to_gits_merge() {
    let host = Host::new();
    let fork: Files = FORK
        .iter()
        .map(|(path, mode, content)| (*path, (*mode, *content)))
        .collect();
    let base = run(&host.repo, &["rev-parse", "main"]);
    let root = commit(&host, &fork, &[&base], "chore: root");
    // Each side merges the other's first commit, so both of those are best ancestors.
    let left_files = with(&fork, &[Put("edited.txt", FILE, EDITED)]);
    let right_files = with(&fork, &[Put("other.txt", FILE, "changed\n")]);
    let both = with(&left_files, &[Put("other.txt", FILE, "changed\n")]);
    let left = commit(&host, &left_files, &[&root], "feat: left");
    let right = commit(&host, &right_files, &[&root], "feat: right");
    let tip = commit(&host, &both, &[&left, &right], "feat: crossed");
    let landed = commit(
        &host,
        &both,
        &[&right, &left],
        &landed_message("crossed", &tip),
    );
    let crossed = record(&host, "crossed", &tip, &landed);
    let bases = run(&host.repo, &["merge-base", "--all", &landed, &tip]);
    assert_eq!(bases.lines().count(), 2, "the premise: {bases}");
    assert!(!decided_in_process(&host, "two merge bases", &crossed));

    let alone = commit(&host, &left_files, &[], "feat: from nowhere");
    let message = landed_message("unrelated", &alone);
    let landed = commit(&host, &left_files, &[&landed], &message);
    let unrelated = record(&host, "unrelated", &alone, &landed);
    let answer = read(&host, &unrelated.branch);
    std::env::set_var("GIT_NAMESPACE", "");
    assert_eq!(answer, read(&host, &unrelated.branch));
    std::env::remove_var("GIT_NAMESPACE");
    assert_ne!(answer["state"], "yes", "{answer}");
}

/// A tree git's merge would stop at, whichever side it is on, is not one nothing changed in.
#[test]
fn a_landing_with_a_missing_tree_is_left_to_gits_merge() {
    for (at, missing) in ["beside", "new"].into_iter().enumerate() {
        let host = Host::new();
        let branched = [Put("new/one.txt", FILE, "1\n")];
        let landed = [
            Put("new/one.txt", FILE, "1\n"),
            Put("beside/new.txt", FILE, "new\n"),
        ];
        let shape = landing(&host, "a squash", &branched, &landed);
        let tree = format!("{}:{missing}", shape.landing);
        let tree = run(&host.repo, &["rev-parse", &tree]);
        let (fan, rest) = tree.split_at(2);
        std::fs::remove_file(host.repo.join(".git/objects").join(fan).join(rest)).unwrap();
        let mut answer = Value::Null;
        let started = with_shim(&host, || answer = read(&host, &shape.branch));
        assert!(
            started.iter().any(|call| call.starts_with("merge-tree")),
            "{at}: {missing}/ is missing, so git is asked: {started:?}"
        );
        std::env::set_var("GIT_NAMESPACE", "");
        assert_eq!(answer, read(&host, &shape.branch), "{missing}");
        std::env::remove_var("GIT_NAMESPACE");
    }
}
