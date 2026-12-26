//! `onevcs::history`, driven over real git repositories nobody registered.
//!
//! This module drives the library in process, like `declaration`, because the
//! surface under test *is* a library one: there is no command for it, and the
//! promise is that a linking consumer reads any repository's history — and opens a
//! throwaway checkout of it — with no onevcs setup at all. So every journey builds
//! its repositories with the real `git`, points `ONEVCS_HOME` at an empty directory,
//! and finishes by asserting that directory is still empty.
//!
//! It runs on every platform, Windows included: a symlink is committed through the
//! index (`update-index --cacheinfo 120000`), which needs no privilege, and a
//! working-tree symlink is expected only where this process could make one.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use onevcs::history::{self, Change, HeadRef, Snapshot};
use onevcs::Sha;

/// One scratch directory per journey, with the state root a host with no onevcs
/// setup has: an empty one.
struct Scratch {
    dir: tempfile::TempDir,
    clock: std::cell::Cell<u64>,
}

impl Scratch {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("a scratch directory");
        let home = dir.path().join("onevcs-home");
        std::fs::create_dir(&home).expect("an empty state root");
        // Each test runs in its own process under nextest, so this is the test's alone.
        std::env::set_var("ONEVCS_HOME", &home);
        Scratch {
            dir,
            clock: std::cell::Cell::new(1_700_000_000),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// Run git in `cwd`, with an identity, a stable clock (so history orders by the
    /// sequence it was made in), and none of this host's line-ending conversion.
    fn git(&self, cwd: &Path, args: &[&str]) -> String {
        let output = self.git_output(cwd, args);
        assert!(
            output.status.success(),
            "git {args:?} in {} failed: {}",
            cwd.display(),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    fn git_output(&self, cwd: &Path, args: &[&str]) -> std::process::Output {
        let tick = self.clock.get() + 60;
        self.clock.set(tick);
        let date = format!("{tick} +0000");
        Command::new("git")
            .args([
                "-c",
                "user.name=History Journey",
                "-c",
                "user.email=journey@example.invalid",
                "-c",
                "commit.gpgSign=false",
                "-c",
                "core.autocrlf=false",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .current_dir(cwd)
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .output()
            .expect("git runs")
    }

    fn init(&self, name: &str) -> PathBuf {
        let repo = self.path(name);
        std::fs::create_dir_all(&repo).expect("a repository directory");
        self.git(&repo, &["init", "--quiet"]);
        repo
    }

    fn commit(&self, repo: &Path, message: &str) -> Sha {
        self.git(repo, &["add", "--all"]);
        self.git(repo, &["commit", "--quiet", "--allow-empty", "-m", message]);
        Sha(self.git(repo, &["rev-parse", "HEAD"]))
    }

    /// Replace `path` in the index with a symlink to `target`, as git stores one: a
    /// blob holding the target, at mode 120000. Works where symlinks cannot be made.
    fn stage_symlink(&self, repo: &Path, path: &str, target: &str) {
        let blob_source = self.path("link-target");
        std::fs::write(&blob_source, target).expect("the link's target text");
        let blob = self.git(
            repo,
            &[
                "hash-object",
                "-w",
                blob_source.to_str().expect("a UTF-8 scratch path"),
            ],
        );
        let _ = self.git_output(
            repo,
            &["rm", "--cached", "--quiet", "--ignore-unmatch", path],
        );
        self.git(
            repo,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("120000,{blob},{path}"),
            ],
        );
    }

    /// The state root is exactly as a host with no onevcs setup has it: empty.
    fn assert_home_untouched(&self) {
        let home = self.path("onevcs-home");
        let entries: Vec<_> = std::fs::read_dir(&home)
            .expect("the state root still exists")
            .map(|entry| entry.expect("an entry").file_name())
            .collect();
        assert!(
            entries.is_empty(),
            "history wrote to ONEVCS_HOME: {entries:?}"
        );
    }
}

fn write(repo: &Path, path: &str, content: &str) {
    let path = repo.join(path);
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("its directory");
    std::fs::write(path, content).expect("a file");
}

fn lines(count: usize, tag: &str) -> String {
    (0..count).map(|n| format!("{tag} line {n}\n")).collect()
}

/// A commit's id, or a failure naming the revision.
fn id_of(repo: &Path, rev: &str) -> Sha {
    history::commit(repo, rev)
        .expect("the read answers")
        .unwrap_or_else(|| panic!("{rev} names a commit"))
        .id
}

fn ids(commits: &[history::Commit]) -> Vec<Sha> {
    commits.iter().map(|commit| commit.id.clone()).collect()
}

fn sorted(mut changes: Vec<Change>) -> Vec<Change> {
    changes.sort_by_key(|change| format!("{change:?}"));
    changes
}

fn path(value: &str) -> PathBuf {
    PathBuf::from(value)
}

/// The base `past` and the commit `change` after it: one each of an added, a
/// deleted, a modified, a renamed-and-edited and a file-to-symlink path.
struct Changed {
    repo: PathBuf,
    past: Sha,
    change: Sha,
}

fn changed_history(scratch: &Scratch) -> Changed {
    let repo = scratch.init("source");
    write(&repo, "keep.txt", "kept\n");
    write(&repo, "gone.txt", "going\n");
    write(&repo, "edit.txt", "before\n");
    write(&repo, "dir/old.txt", &lines(20, "moved"));
    write(&repo, "typed.txt", "a plain file\n");
    let past = scratch.commit(&repo, "the past");

    write(
        &repo,
        "dir/added.txt",
        "first added line\nsecond added line\n",
    );
    std::fs::remove_file(repo.join("gone.txt")).expect("a deletion");
    write(&repo, "edit.txt", "after\n");
    std::fs::remove_file(repo.join("dir/old.txt")).expect("the rename's source");
    write(
        &repo,
        "dir/new.txt",
        &lines(20, "moved").replace("moved line 3\n", "edited line 3\n"),
    );
    scratch.git(&repo, &["add", "--all"]);
    scratch.stage_symlink(&repo, "typed.txt", "keep.txt");
    scratch.git(&repo, &["commit", "--quiet", "-m", "the change"]);
    // The working tree still holds `typed.txt` as a file; put it back in step.
    scratch.git(&repo, &["reset", "--quiet", "--hard"]);
    let change = Sha(scratch.git(&repo, &["rev-parse", "HEAD"]));
    Changed { repo, past, change }
}

#[test]
fn a_commit_reports_its_parents_and_a_revision_naming_none_is_none() {
    let scratch = Scratch::new();
    let repo = scratch.init("merges");
    write(&repo, "a.txt", "root\n");
    let root = scratch.commit(&repo, "root commit\n\nwith a body");
    scratch.git(&repo, &["checkout", "--quiet", "-b", "side"]);
    write(&repo, "side.txt", "side\n");
    let side = scratch.commit(&repo, "on the side");
    scratch.git(&repo, &["checkout", "--quiet", "main"]);
    write(&repo, "a.txt", "main\n");
    let ordinary = scratch.commit(&repo, "ordinary");
    scratch.git(
        &repo,
        &["merge", "--quiet", "--no-ff", "-m", "the merge", "side"],
    );
    let merge = Sha(scratch.git(&repo, &["rev-parse", "HEAD"]));

    let read = history::commit(&repo, "HEAD~1")
        .unwrap()
        .expect("HEAD~1 is a commit");
    assert_eq!(read.id, ordinary);
    assert_eq!(read.parents, vec![root.clone()]);
    assert_eq!(read.summary, "ordinary");

    let read = history::commit(&repo, &root.0).unwrap().expect("the root");
    assert_eq!(read.id, root);
    assert!(read.parents.is_empty(), "a root commit has no parents");
    assert_eq!(read.summary, "root commit", "the subject line alone");

    let abbreviated = &merge.0[..10];
    let read = history::commit(&repo, abbreviated)
        .unwrap()
        .expect("the merge");
    assert_eq!(read.id, merge, "an abbreviation resolves to the full id");
    assert_eq!(read.parents, vec![ordinary, side.clone()], "in order");

    assert_eq!(
        history::commit(&repo, "side").unwrap().map(|c| c.id),
        Some(side)
    );

    for absent in [
        "0123456789abcdef0123456789abcdef01234567",
        "no-such-branch",
        "-v",
    ] {
        assert_eq!(
            history::commit(&repo, absent).unwrap(),
            None,
            "{absent} names no commit present"
        );
    }

    let not_a_repository = scratch.path("plain-directory");
    std::fs::create_dir(&not_a_repository).unwrap();
    let refused = history::commit(&not_a_repository, "HEAD");
    assert!(
        refused.is_err(),
        "a directory that is no repository is a fault: {refused:?}"
    );
    scratch.assert_home_untouched();
}

#[test]
fn ancestry_survives_a_rebase_and_the_replaced_commit_is_still_readable() {
    let scratch = Scratch::new();
    let repo = scratch.init("rebased");
    write(&repo, "a.txt", "root\n");
    let root = scratch.commit(&repo, "root");
    scratch.git(&repo, &["checkout", "--quiet", "-b", "feature"]);
    write(&repo, "feature.txt", "feature\n");
    let replaced = scratch.commit(&repo, "the feature");
    scratch.git(&repo, &["checkout", "--quiet", "main"]);
    write(&repo, "a.txt", "moved on\n");
    let moved = scratch.commit(&repo, "main moved");
    scratch.git(&repo, &["rebase", "--quiet", "main", "feature"]);
    let rebased = id_of(&repo, "feature");
    assert_ne!(rebased, replaced);

    assert!(history::is_ancestor(&repo, &root, &rebased).unwrap());
    assert!(history::is_ancestor(&repo, &moved, &rebased).unwrap());
    assert!(
        history::is_ancestor(&repo, &rebased, &rebased).unwrap(),
        "its own ancestor"
    );
    assert!(!history::is_ancestor(&repo, &rebased, &root).unwrap());
    assert!(
        !history::is_ancestor(&repo, &replaced, &rebased).unwrap(),
        "the commit a rebase replaced is not in the new history"
    );
    let old = history::commit(&repo, &replaced.0)
        .unwrap()
        .expect("the replaced commit is still readable");
    assert_eq!(old.parents, vec![root]);
    assert_eq!(old.summary, "the feature");
    scratch.assert_home_untouched();
}

#[test]
fn a_depth_clone_is_shallow_and_a_full_one_is_not() {
    let scratch = Scratch::new();
    let repo = scratch.init("full");
    write(&repo, "a.txt", "one\n");
    let first = scratch.commit(&repo, "first");
    write(&repo, "a.txt", "two\n");
    let second = scratch.commit(&repo, "second");
    assert!(!history::is_shallow(&repo).unwrap());

    let url = onevcs::Url::from_directory_path(&repo).expect("a file URL");
    let clone = scratch.path("shallow");
    scratch.git(
        scratch.dir.path(),
        &[
            "clone",
            "--quiet",
            "--depth",
            "1",
            url.as_str(),
            clone.to_str().expect("a UTF-8 scratch path"),
        ],
    );
    assert!(history::is_shallow(&clone).unwrap());
    let tip = history::commit(&clone, "HEAD")
        .unwrap()
        .expect("the fetched tip");
    assert_eq!(tip.id, second);
    assert_eq!(
        tip.parents,
        vec![first.clone()],
        "the parent the commit names, though the clone never fetched it"
    );
    assert_eq!(
        history::commit(&clone, &first.0).unwrap(),
        None,
        "a commit the shallow clone never fetched is not present"
    );
    assert_eq!(
        ids(&history::log(&clone, None, &second, false).unwrap()),
        vec![second.clone()]
    );

    // A snapshot of a shallow clone carries its boundary, so its history reads there.
    let mut snapshot = Snapshot::open(&clone, Some(&second)).unwrap();
    let at = snapshot.path().to_path_buf();
    assert!(history::is_shallow(&at).unwrap());
    assert_eq!(scratch.git(&at, &["rev-list", "--count", "HEAD"]), "1");
    write(&at, "a.txt", "three\n");
    let recorded = snapshot.record("on a shallow base").unwrap();
    assert_eq!(
        ids(&history::log(&at, None, &recorded, false).unwrap()),
        vec![recorded, second]
    );
    snapshot.close().unwrap();
    scratch.assert_home_untouched();
}

#[test]
fn changes_name_each_kind_with_renames_and_forward_slashes() {
    let scratch = Scratch::new();
    let Changed { repo, past, change } = changed_history(&scratch);

    let changes = history::changes(&repo, Some(&past), &change).unwrap();
    assert_eq!(
        sorted(changes.clone()),
        sorted(vec![
            Change::Added {
                path: path("dir/added.txt")
            },
            Change::Deleted {
                path: path("gone.txt")
            },
            Change::Modified {
                path: path("edit.txt")
            },
            Change::Renamed {
                from: path("dir/old.txt"),
                to: path("dir/new.txt")
            },
            Change::TypeChanged {
                path: path("typed.txt")
            },
        ])
    );
    let spelled: Vec<String> = changes
        .iter()
        .filter_map(|change| match change {
            Change::Added { path } => Some(path.to_str().unwrap().to_owned()),
            Change::Renamed { from, to } => Some(format!(
                "{} -> {}",
                from.to_str().unwrap(),
                to.to_str().unwrap()
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        sorted_strings(spelled),
        vec!["dir/added.txt", "dir/old.txt -> dir/new.txt"],
        "separators are `/` on every platform"
    );

    assert_eq!(
        sorted(history::changes(&repo, None, &past).unwrap()),
        sorted(
            [
                "dir/old.txt",
                "edit.txt",
                "gone.txt",
                "keep.txt",
                "typed.txt"
            ]
            .into_iter()
            .map(|p| Change::Added { path: path(p) })
            .collect()
        ),
        "None is the empty tree"
    );
    assert!(history::changes(&repo, Some(&change), &change)
        .unwrap()
        .is_empty());
    scratch.assert_home_untouched();
}

fn sorted_strings(mut values: Vec<String>) -> Vec<String> {
    values.sort();
    values
}

/// What a patch names: each section's path before and after, from git's own header.
fn named_by(patch: &[u8]) -> BTreeSet<(PathBuf, PathBuf)> {
    String::from_utf8_lossy(patch)
        .lines()
        .filter_map(|line| line.strip_prefix("diff --git a/"))
        .map(|names| names.split_once(" b/").expect("both prefixes"))
        .map(|(from, to)| (path(from), path(to)))
        .collect()
}

/// The same pairs as [`history::changes`] lists them.
fn listed_by(changes: Vec<Change>) -> BTreeSet<(PathBuf, PathBuf)> {
    changes
        .into_iter()
        .map(|change| match change {
            Change::Added { path }
            | Change::Deleted { path }
            | Change::Modified { path }
            | Change::TypeChanged { path } => (path.clone(), path),
            Change::Renamed { from, to } => (from, to),
        })
        .collect()
}

/// Apply the patch between two commits to the first's tree, and hold the outcome to the
/// second's and the paths it names to those `changes` lists.
fn assert_patch_carries(scratch: &Scratch, repo: &Path, from: Option<&Sha>, to: &Sha) {
    let patch = history::patch(repo, from, to).expect("the patch");
    assert_eq!(
        named_by(&patch),
        listed_by(history::changes(repo, from, to).expect("the changes"))
    );
    let file = scratch.path("a.patch");
    std::fs::write(&file, &patch).expect("the patch, written");
    let snapshot = Snapshot::open(repo, from).expect("the first tree");
    let at = snapshot.path();
    scratch.git(at, &["apply", "--cached", file.to_str().unwrap()]);
    assert_eq!(
        scratch.git(at, &["write-tree"]),
        scratch.git(repo, &["rev-parse", &format!("{}^{{tree}}", to.0)]),
        "applied, the patch gives the second tree"
    );
    snapshot.close().unwrap();
}

#[test]
fn a_patch_applied_to_the_first_tree_gives_the_second_and_names_what_changes_lists() {
    let scratch = Scratch::new();
    let Changed { repo, past, change } = changed_history(&scratch);
    assert_patch_carries(&scratch, &repo, Some(&past), &change);
    assert_patch_carries(&scratch, &repo, Some(&change), &past);
    assert_patch_carries(&scratch, &repo, None, &past);

    scratch.git(&repo, &["update-index", "--chmod=+x", "keep.txt"]);
    scratch.git(&repo, &["commit", "--quiet", "-m", "mode alone"]);
    let mode = id_of(&repo, "HEAD");
    assert_patch_carries(&scratch, &repo, Some(&change), &mode);

    write(&repo, "a spaced name.txt", "no newline at the end");
    write(&repo, "crlf.txt", "one\r\ntwo\r\n");
    write(&repo, "empty.txt", "");
    let bytes = scratch.commit(&repo, "bytes a line reader would lose");
    assert_patch_carries(&scratch, &repo, Some(&mode), &bytes);

    let sha256 = scratch.path("sha256");
    std::fs::create_dir(&sha256).unwrap();
    scratch.git(&sha256, &["init", "--quiet", "--object-format=sha256"]);
    write(&sha256, "a.txt", "one\n");
    let first = scratch.commit(&sha256, "first");
    write(&sha256, "a.txt", "two\n");
    let second = scratch.commit(&sha256, "second");
    assert_patch_carries(&scratch, &sha256, None, &first);
    assert_patch_carries(&scratch, &sha256, Some(&first), &second);
    scratch.assert_home_untouched();
}

#[test]
fn a_patch_and_changes_name_the_same_renames_whatever_rename_limit_is_configured() {
    let scratch = Scratch::new();
    let repo = scratch.init("renames");
    let names = [("a.txt", "x.txt"), ("b.txt", "y.txt"), ("c.txt", "z.txt")];
    for (from, _) in names {
        write(&repo, from, &lines(20, from));
    }
    let past = scratch.commit(&repo, "three files");
    for (from, to) in names {
        std::fs::remove_file(repo.join(from)).unwrap();
        write(&repo, to, &format!("{}and more\n", lines(20, from)));
    }
    let moved = scratch.commit(&repo, "each moved and edited");
    scratch.git(&repo, &["config", "diff.renameLimit", "1"]);
    let raw = scratch.git(&repo, &["diff-tree", "-r", "-M", &past.0, &moved.0]);
    assert!(!raw.contains(" R"), "the limit is one git obeys: {raw}");

    let renames = names.map(|(from, to)| (path(from), path(to)));
    let changes = history::changes(&repo, Some(&past), &moved).unwrap();
    assert_eq!(listed_by(changes), BTreeSet::from(renames));
    assert_patch_carries(&scratch, &repo, Some(&past), &moved);
    scratch.assert_home_untouched();
}

/// The rename limit `docs/contract.md` states.
fn documented_rename_limit() -> usize {
    let contract = crate::support::workspace_root().join("docs/contract.md");
    let text = std::fs::read_to_string(contract).expect("the contract");
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let (_, stated) = words
        .split_once("find renames under git's default limit of ")
        .expect("the contract states the limit");
    let (limit, _) = stated.split_once(" files").expect("a count of files");
    limit.parse().expect("a number")
}

#[test]
fn an_edited_rename_is_found_at_the_documented_limit_and_not_one_file_past_it() {
    let scratch = Scratch::new();
    let repo = scratch.init("limit");
    let limit = documented_rename_limit();
    write(&repo, "old.txt", &lines(20, "moved"));
    // Too short to resemble what is added, so git compares sizes and reads no content.
    for n in 1..limit {
        write(&repo, &format!("gone/{n}"), "short\n");
    }
    let past = scratch.commit(&repo, "as many files as the limit");

    std::fs::remove_file(repo.join("old.txt")).unwrap();
    std::fs::remove_dir_all(repo.join("gone")).unwrap();
    write(
        &repo,
        "new.txt",
        &format!("{}and more\n", lines(20, "moved")),
    );
    let unrelated = lines(40, "unrelated");
    for n in 1..limit {
        write(&repo, &format!("made/{n}"), &unrelated);
    }
    let at_limit = scratch.commit(&repo, "all replaced by as many");
    write(&repo, &format!("made/{limit}"), &unrelated);
    let past_limit = scratch.commit(&repo, "and one more");

    let renamed = (path("old.txt"), path("new.txt"));
    for (to, found) in [(&at_limit, true), (&past_limit, false)] {
        let listed = listed_by(history::changes(&repo, Some(&past), to).unwrap());
        assert_eq!(listed.contains(&renamed), found, "changes, limit {limit}");
        let named = named_by(&history::patch(&repo, Some(&past), to).unwrap());
        assert_eq!(named, listed);
    }
    scratch.assert_home_untouched();
}

#[test]
fn changes_and_a_patch_name_the_same_paths_whatever_attributes_and_ignored_submodules_say() {
    let scratch = Scratch::new();
    let repo = scratch.init("line-endings");
    let text = lines(40, "kept");
    write(&repo, "crlf.txt", &text.replace('\n', "\r\n"));
    let crlf = scratch.commit(&repo, "CRLF");
    std::fs::remove_file(repo.join("crlf.txt")).unwrap();
    write(&repo, "lf.txt", &text);
    let lf = scratch.commit(&repo, "renamed and converted to LF");

    let attributes = "*.txt -diff\n";
    write(&repo, ".git/info/attributes", attributes);
    let compared = ["diff-tree", "-r", "-M", "--name-status", &crlf.0, &lf.0];
    let raw = scratch.git(&repo, &compared);
    assert_eq!(
        raw, "D\tcrlf.txt\nA\tlf.txt",
        "the attribute is one git obeys"
    );
    let renamed = vec![Change::Renamed {
        from: path("crlf.txt"),
        to: path("lf.txt"),
    }];
    assert_eq!(
        history::changes(&repo, Some(&crlf), &lf).unwrap(),
        renamed.clone()
    );
    assert_patch_carries(&scratch, &repo, Some(&crlf), &lf);

    // `changes` still answers for a clone made without file contents, and alike.
    scratch.git(&repo, &["config", "uploadpack.allowFilter", "true"]);
    let partial = partial_clone(&scratch, &repo);
    write(&partial, ".git/info/attributes", attributes);
    history::patch(&partial, Some(&crlf), &lf).expect_err("the files are not here");
    assert_eq!(
        history::changes(&partial, Some(&crlf), &lf).unwrap(),
        renamed
    );
    assert_patch_carries(&scratch, &partial, Some(&crlf), &lf);

    let mut pinned = Vec::new();
    for commit in [&crlf, &lf] {
        let entry = format!("160000,{},vendored", commit.0);
        scratch.git(&repo, &["update-index", "--add", "--cacheinfo", &entry]);
        scratch.git(&repo, &["commit", "--quiet", "-m", "a submodule's commit"]);
        pinned.push(id_of(&repo, "HEAD"));
    }
    write(
        &repo,
        ".gitmodules",
        "[submodule \"vendored\"]\n\tpath = vendored\n\turl = ./vendored\n\tignore = all\n",
    );
    let compared = ["diff-tree", "-r", &pinned[0].0, &pinned[1].0];
    assert_eq!(
        scratch.git(&repo, &compared),
        "",
        "the setting is one git obeys"
    );
    assert_eq!(
        history::changes(&repo, Some(&pinned[0]), &pinned[1]).unwrap(),
        vec![Change::Modified {
            path: path("vendored")
        }]
    );
    assert_patch_carries(&scratch, &repo, Some(&pinned[0]), &pinned[1]);
    scratch.assert_home_untouched();
}

/// Settings that each move what `git diff` or `git diff-tree` prints, or stop it: the
/// programs they name do not exist.
const HOSTILE_DIFF: &str = "[core]
	quotePath = false
	abbrev = 5
[color]
	ui = always
	diff = always
[diff]
	external = no-such-external-diff
	noprefix = true
	mnemonicPrefix = true
	renames = false
	renameLimit = 1
	context = 0
	interHunkContext = 9
	algorithm = patience
	indentHeuristic = false
	suppressBlankEmpty = true
	wsErrorHighlight = all
[diff \"hostile\"]
	textconv = no-such-textconv
	xfuncname = \"^(moved line 1)$\"
	binary = true
";

#[test]
fn a_patch_is_the_same_bytes_whatever_git_configuration_attributes_or_environment() {
    let scratch = Scratch::new();
    std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
    let plain = scratch.path("plain.gitconfig");
    std::fs::write(&plain, "").unwrap();
    std::env::set_var("GIT_CONFIG_GLOBAL", &plain);
    let Changed { repo, .. } = changed_history(&scratch);
    write(&repo, "été.txt", "one\n\ntwo\n");
    let base = scratch.commit(&repo, "a name git quotes");
    write(&repo, "edit.txt", "later\n");
    write(&repo, "été.txt", "one\n\nthree\n");
    for (from, to) in [("dir/new.txt", "one.txt"), ("dir/added.txt", "two.txt")] {
        let text = std::fs::read_to_string(repo.join(from)).unwrap();
        std::fs::remove_file(repo.join(from)).unwrap();
        write(&repo, to, &format!("{text}and more\n"));
    }
    let tip = scratch.commit(&repo, "two renames and two edits");

    let expected = history::patch(&repo, Some(&base), &tip).unwrap();
    let text = String::from_utf8(expected.clone()).unwrap();
    for spelled in [
        "diff --git a/edit.txt b/edit.txt\n\
         index 294186e497a23bf3fbfde12aacc7f720f668fe9a..",
        "--- a/edit.txt\n+++ b/edit.txt\n@@ -1 +1 @@\n-after\n+later\n",
        "rename from dir/new.txt\nrename to one.txt\n",
        "rename from dir/added.txt\nrename to two.txt\n",
        "@@ -1,3 +1,3 @@\n one\n \n-two\n+three\n",
    ] {
        assert!(text.contains(spelled), "{spelled:?} is not in:\n{text}");
    }

    let attributes = scratch.path("attributes");
    std::fs::write(&attributes, "* diff=hostile\n").unwrap();
    let hostile = scratch.path("hostile.gitconfig");
    std::fs::write(
        &hostile,
        format!(
            "{HOSTILE_DIFF}[core]\n\tattributesFile = {}\n",
            attributes.display().to_string().replace('\\', "/")
        ),
    )
    .unwrap();
    std::env::set_var("GIT_CONFIG_GLOBAL", &hostile);
    let refused = scratch.git_output(&repo, &["diff", &base.0, &tip.0]);
    assert!(
        !refused.status.success(),
        "the configuration is one git itself obeys"
    );
    assert_eq!(
        history::patch(&repo, Some(&base), &tip).unwrap(),
        expected,
        "the person's configuration"
    );

    // Git reads this one whatever its configuration is, as it does the system's, whose
    // path is compiled into git and so out of a test's reach.
    std::env::set_var("GIT_CONFIG_GLOBAL", &plain);
    let person = scratch.path("xdg");
    write(&person, "git/attributes", "* -diff\n");
    std::env::set_var("XDG_CONFIG_HOME", &person);
    let raw = scratch.git(&repo, &["diff-tree", "-p", &base.0, &tip.0]);
    assert!(raw.contains("Binary files"), "git obeys it: {raw}");
    assert_eq!(
        history::patch(&repo, Some(&base), &tip).unwrap(),
        expected,
        "the person's attributes"
    );

    std::env::remove_var("GIT_CONFIG_NOSYSTEM");
    std::env::set_var("GIT_CONFIG_SYSTEM", &hostile);
    let refused = scratch.git_output(&repo, &["diff", &base.0, &tip.0]);
    assert!(!refused.status.success(), "git obeys the system's");
    assert_eq!(
        history::patch(&repo, Some(&base), &tip).unwrap(),
        expected,
        "the system's configuration"
    );
    std::env::set_var("GIT_CONFIG_SYSTEM", &plain);

    write(&repo, ".gitattributes", "*.txt -diff\n");
    let attributed = scratch.commit(&repo, "attributes, committed");
    let config = repo.join(".git/config");
    let own = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, format!("{own}{HOSTILE_DIFF}")).unwrap();
    write(&repo, ".git/info/attributes", "*.txt diff=hostile\n");
    assert_eq!(
        history::patch(&repo, Some(&base), &tip).unwrap(),
        expected,
        "the repository's configuration and attributes"
    );

    std::env::set_var("GIT_EXTERNAL_DIFF", "no-such-external-diff");
    std::env::set_var("GIT_DIFF_OPTS", "--unified=0");
    std::env::set_var("GIT_CONFIG_COUNT", "1");
    std::env::set_var("GIT_CONFIG_KEY_0", "diff.suppressBlankEmpty");
    std::env::set_var("GIT_CONFIG_VALUE_0", "true");
    std::env::set_var("GIT_CONFIG_PARAMETERS", "'diff.suppressblankempty'='true'");
    // The commit holds hostile attributes; the borrowing repository has no `HEAD` commit.
    for source in [attributed.0.as_str(), "HEAD"] {
        std::env::set_var("GIT_ATTR_SOURCE", source);
        assert_eq!(
            history::patch(&repo, Some(&base), &tip).unwrap(),
            expected,
            "the environment, reading attributes from {source}"
        );
    }
    scratch.assert_home_untouched();
}

#[test]
fn a_patch_names_a_binary_file_refuses_what_is_missing_and_leaves_the_repository_alone() {
    let scratch = Scratch::new();
    let Changed { repo, past, change } = changed_history(&scratch);
    std::fs::write(repo.join("image.bin"), b"\0secret pixels\n").unwrap();
    let binary = scratch.commit(&repo, "a binary file");
    write(&repo, "edit.txt", "uncommitted\n");
    let before = fingerprint(&repo);

    let patch = String::from_utf8(history::patch(&repo, Some(&change), &binary).unwrap()).unwrap();
    assert!(
        patch.ends_with("Binary files /dev/null and b/image.bin differ\n"),
        "{patch}"
    );
    assert!(!patch.contains("pixels"), "{patch}");

    assert_eq!(
        history::patch(&repo, Some(&change), &change).unwrap(),
        b"",
        "equal trees"
    );

    let absent = Sha("0123456789abcdef0123456789abcdef01234567".to_owned());
    let expression = Sha("HEAD".to_owned());
    let nowhere = scratch.path("plain-directory");
    std::fs::create_dir(&nowhere).unwrap();
    for (at, from, to) in [
        (&repo, &absent, &change),
        (&repo, &past, &absent),
        (&repo, &expression, &change),
        (&nowhere, &past, &change),
    ] {
        assert_eq!(
            history::patch(at, Some(from), to).unwrap_err().to_string(),
            history::changes(at, Some(from), to)
                .unwrap_err()
                .to_string(),
            "refused as `changes` refuses it"
        );
    }
    assert_unchanged("the repository", &before, &fingerprint(&repo));
    scratch.assert_home_untouched();
}

/// A clone of `repo`, which must allow filters, holding commits and trees and no file.
fn partial_clone(scratch: &Scratch, repo: &Path) -> PathBuf {
    let url = format!(
        "file:///{}",
        repo.to_str()
            .unwrap()
            .replace('\\', "/")
            .trim_start_matches('/')
    );
    let partial = scratch.path("partial");
    let to = partial.to_str().unwrap();
    let clone = ["clone", "--quiet", "--no-checkout", "--filter=blob:none"];
    scratch.git(scratch.dir.path(), &[&clone[..], &[&url, to]].concat());
    partial
}

/// A clone made without file contents would have git fetch each one a diff reads.
#[test]
fn a_patch_never_fetches_what_a_partial_clone_lacks() {
    let scratch = Scratch::new();
    let Changed { repo, past, change } = changed_history(&scratch);
    scratch.git(&repo, &["config", "uploadpack.allowFilter", "true"]);
    let partial = partial_clone(&scratch, &repo);
    let to = partial.to_str().unwrap();
    // A commit the host has and the clone does not is what git would fetch by its id.
    write(&repo, "edit.txt", "since the clone\n");
    let since = scratch.commit(&repo, "since the clone");
    scratch.git(&repo, &["config", "uploadpack.allowAnySHA1InWant", "true"]);
    let before = fingerprint(&partial);

    let refused = history::patch(&partial, Some(&past), &change).unwrap_err();
    assert!(
        refused.to_string().contains(to),
        "the refusal names the repository asked: {refused}"
    );
    let refused = history::patch(&partial, Some(&past), &since).unwrap_err();
    assert!(
        refused.to_string().contains("names no commit present"),
        "{refused}"
    );
    assert_unchanged("the partial clone", &before, &fingerprint(&partial));

    scratch.git(&partial, &["checkout", "--quiet", &past.0]);
    scratch.git(&partial, &["checkout", "--quiet", &change.0]);
    assert_eq!(
        history::patch(&partial, Some(&past), &change).unwrap(),
        history::patch(&repo, Some(&past), &change).unwrap(),
        "answered once the files are here"
    );
    scratch.assert_home_untouched();
}

#[test]
fn log_lists_a_range_newest_first_with_and_without_first_parents() {
    let scratch = Scratch::new();
    let repo = scratch.init("logged");
    write(&repo, "a.txt", "root\n");
    let root = scratch.commit(&repo, "root");
    scratch.git(&repo, &["checkout", "--quiet", "-b", "side"]);
    write(&repo, "side.txt", "one\n");
    let side_one = scratch.commit(&repo, "side one");
    scratch.git(&repo, &["checkout", "--quiet", "main"]);
    write(&repo, "a.txt", "main\n");
    let main_one = scratch.commit(&repo, "main one");
    scratch.git(&repo, &["checkout", "--quiet", "side"]);
    write(&repo, "side.txt", "two\n");
    let side_two = scratch.commit(&repo, "side two");
    scratch.git(&repo, &["checkout", "--quiet", "main"]);
    scratch.git(
        &repo,
        &["merge", "--quiet", "--no-ff", "-m", "merge side", "side"],
    );
    let merge = id_of(&repo, "HEAD");
    write(&repo, "a.txt", "after\n");
    let after = scratch.commit(&repo, "after the merge");

    let all = history::log(&repo, None, &after, false).unwrap();
    assert_eq!(
        ids(&all),
        vec![
            after.clone(),
            merge.clone(),
            side_two.clone(),
            main_one.clone(),
            side_one.clone(),
            root.clone()
        ]
    );
    let merged = &all[1];
    assert_eq!(merged.summary, "merge side");
    assert_eq!(merged.parents, vec![main_one.clone(), side_two.clone()]);

    assert_eq!(
        ids(&history::log(&repo, None, &after, true).unwrap()),
        vec![after.clone(), merge.clone(), main_one.clone(), root.clone()]
    );
    assert_eq!(
        ids(&history::log(&repo, Some(&main_one), &after, false).unwrap()),
        vec![after.clone(), merge.clone(), side_two, side_one],
        "from..to leaves out what `from` reaches"
    );
    assert_eq!(
        ids(&history::log(&repo, Some(&main_one), &after, true).unwrap()),
        vec![after.clone(), merge]
    );
    assert!(history::log(&repo, Some(&after), &root, false)
        .unwrap()
        .is_empty());
    scratch.assert_home_untouched();
}

/// Everything in a directory, byte for byte: each file's content and each
/// symlink's target, keyed by its path below the directory.
fn fingerprint(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(root: &Path, at: &Path, into: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in std::fs::read_dir(at).expect("a readable directory") {
            let entry = entry.expect("an entry");
            let path = entry.path();
            let relative = path.strip_prefix(root).unwrap().to_path_buf();
            let kind = entry.file_type().expect("its type");
            if kind.is_symlink() {
                let target = std::fs::read_link(&path).expect("a link target");
                into.insert(relative, format!("-> {}", target.display()).into_bytes());
            } else if kind.is_dir() {
                into.insert(relative, b"<directory>".to_vec());
                walk(root, &path, into);
            } else {
                into.insert(relative, std::fs::read(&path).expect("a readable file"));
            }
        }
    }
    let mut into = BTreeMap::new();
    walk(root, root, &mut into);
    into
}

/// Every path whose bytes differ between two fingerprints, named rather than dumped.
fn assert_unchanged(
    what: &str,
    before: &BTreeMap<PathBuf, Vec<u8>>,
    after: &BTreeMap<PathBuf, Vec<u8>>,
) {
    let moved: Vec<String> = before
        .keys()
        .chain(after.keys())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .filter(|path| before.get(*path) != after.get(*path))
        .map(
            |path| match (before.contains_key(path), after.contains_key(path)) {
                (true, false) => format!("removed {}", path.display()),
                (false, true) => format!("added {}", path.display()),
                _ => format!("changed {}", path.display()),
            },
        )
        .collect();
    assert!(
        moved.is_empty(),
        "{what} is not byte-for-byte unchanged: {moved:?}"
    );
}

/// A source repository in the state a caller's checkout is likely to be in: a
/// stash, a linked worktree, and an uncommitted edit standing in its tree.
fn busy_source(scratch: &Scratch) -> (Changed, PathBuf) {
    let changed = changed_history(scratch);
    let repo = &changed.repo;
    write(repo, "keep.txt", "stashed edit\n");
    scratch.git(repo, &["stash", "push", "--quiet", "-m", "a stash"]);
    let linked = scratch.path("linked");
    scratch.git(
        repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "--detach",
            linked.to_str().expect("a UTF-8 scratch path"),
            &changed.past.0,
        ],
    );
    write(repo, "edit.txt", "an uncommitted edit\n");
    write(repo, "untracked.txt", "nobody added this\n");
    (changed, linked)
}

/// Whether this process can make a symlink, which decides whether a snapshot's
/// working tree can hold one.
fn can_make_symlinks(scratch: &Scratch) -> bool {
    let probe = scratch.path("probe-link");
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink("target", &probe).is_ok();
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file("target", &probe).is_ok();
    let _ = std::fs::remove_file(&probe);
    made
}

fn index_entry(scratch: &Scratch, snapshot: &Path, path: &str) -> String {
    scratch.git(snapshot, &["ls-files", "--stage", "--", path])
}

#[test]
fn a_snapshot_checks_out_records_restores_and_closes_leaving_its_source_untouched() {
    let scratch = Scratch::new();
    let (Changed { repo, past, change }, linked) = busy_source(&scratch);
    let source_before = fingerprint(&repo);
    let linked_before = fingerprint(&linked);
    let worktrees_before = scratch.git(&repo, &["worktree", "list", "--porcelain"]);

    // A past commit: HEAD is that commit, detached, and the tree matches it.
    let mut snapshot = Snapshot::open(&repo, Some(&past)).unwrap();
    let at = snapshot.path().to_path_buf();
    assert!(
        !at.starts_with(&repo),
        "the snapshot is outside its repository"
    );
    assert_eq!(scratch.git(&at, &["rev-parse", "HEAD"]), past.0);
    assert!(
        !scratch
            .git_output(&at, &["symbolic-ref", "--quiet", "HEAD"])
            .status
            .success(),
        "HEAD is detached"
    );
    assert_eq!(
        scratch.git(&at, &["status", "--porcelain"]),
        "",
        "index and tree match HEAD"
    );
    assert_eq!(
        std::fs::read_to_string(at.join("edit.txt")).unwrap(),
        "before\n"
    );
    assert_eq!(
        std::fs::read_to_string(at.join("gone.txt")).unwrap(),
        "going\n"
    );

    // Restoring the change's paths stages it, uncommitted, as `git diff HEAD` reads it.
    snapshot
        .restore_paths(
            &change,
            &[
                path("dir/added.txt"),
                path("gone.txt"),
                path("dir/old.txt"),
                path("dir/new.txt"),
                path("typed.txt"),
            ],
        )
        .unwrap();
    assert_eq!(
        scratch.git(&at, &["rev-parse", "HEAD"]),
        past.0,
        "restored, not recorded"
    );
    assert_eq!(
        std::fs::read_to_string(at.join("dir/added.txt")).unwrap(),
        "first added line\nsecond added line\n"
    );
    assert!(index_entry(&scratch, &at, "dir/added.txt").starts_with("100644 "));
    assert!(
        !at.join("gone.txt").exists(),
        "deleted from the working tree"
    );
    assert_eq!(
        index_entry(&scratch, &at, "gone.txt"),
        "",
        "and from the index"
    );
    assert!(!at.join("dir/old.txt").exists());
    assert!(
        index_entry(&scratch, &at, "typed.txt").starts_with("120000 "),
        "a symlink in the index"
    );
    let link = std::fs::symlink_metadata(at.join("typed.txt")).unwrap();
    if can_make_symlinks(&scratch) {
        assert!(
            link.file_type().is_symlink(),
            "kept as a symlink in the working tree"
        );
        assert_eq!(
            std::fs::read_link(at.join("typed.txt")).unwrap(),
            path("keep.txt")
        );
    } else {
        assert_eq!(
            std::fs::read_to_string(at.join("typed.txt")).unwrap(),
            "keep.txt"
        );
    }
    assert_eq!(
        std::fs::read_to_string(at.join("edit.txt")).unwrap(),
        "before\n",
        "a path not asked for is left as it was"
    );

    let diff = scratch.git(&at, &["diff", "HEAD"]);
    assert!(diff.contains("new file mode 100644"), "{diff}");
    assert!(
        diff.contains("+first added line\n+second added line"),
        "the added file's whole patch: {diff}"
    );
    assert!(diff.contains("deleted file mode 100644"), "{diff}");
    assert!(diff.contains("-going"), "{diff}");
    assert!(
        diff.contains("rename from dir/old.txt") && diff.contains("rename to dir/new.txt"),
        "a rename is detectable: {diff}"
    );

    // A record makes a commit that exists only inside the snapshot.
    let recorded = snapshot.record("recorded inside").unwrap();
    assert_eq!(scratch.git(&at, &["rev-parse", "HEAD"]), recorded.0);
    assert_eq!(
        scratch.git(&at, &["status", "--porcelain"]),
        "",
        "the whole tree recorded"
    );
    let inside = history::commit(&at, &recorded.0)
        .unwrap()
        .expect("visible inside");
    assert_eq!(inside.parents, vec![past.clone()]);
    assert_eq!(inside.summary, "recorded inside");
    assert_eq!(
        history::commit(&repo, &recorded.0).unwrap(),
        None,
        "and nowhere in its source"
    );
    // Additions and deletions alike: a second record of a file removed by hand.
    std::fs::remove_file(at.join("keep.txt")).unwrap();
    write(&at, "fresh.txt", "fresh\n");
    let second = snapshot.record("by hand").unwrap();
    assert_eq!(
        sorted(history::changes(&at, Some(&recorded), &second).unwrap()),
        sorted(vec![
            Change::Added {
                path: path("fresh.txt")
            },
            Change::Deleted {
                path: path("keep.txt")
            },
        ])
    );

    snapshot.close().unwrap();
    assert!(!at.exists(), "close removes the snapshot's directory");

    // Dropping one removes it as well.
    let dropped = Snapshot::open(&repo, Some(&change)).unwrap();
    let dropped_at = dropped.path().to_path_buf();
    assert!(dropped_at.join("dir/new.txt").exists());
    drop(dropped);
    assert!(
        !dropped_at.exists(),
        "dropping removes the snapshot's directory"
    );

    assert_unchanged("the source repository", &source_before, &fingerprint(&repo));
    assert_unchanged("its linked worktree", &linked_before, &fingerprint(&linked));
    assert_eq!(
        scratch.git(&repo, &["worktree", "list", "--porcelain"]),
        worktrees_before
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("edit.txt")).unwrap(),
        "an uncommitted edit\n"
    );
    assert_eq!(scratch.git(&repo, &["stash", "list"]).lines().count(), 1);
    scratch.assert_home_untouched();
}

#[test]
fn an_empty_base_starts_unborn_and_records_a_parentless_commit() {
    let scratch = Scratch::new();
    let (Changed { repo, change, .. }, _) = busy_source(&scratch);
    let source_before = fingerprint(&repo);

    // Restored without a record, an empty base reads the paths as wholly new.
    let mut snapshot = Snapshot::open(&repo, None).unwrap();
    let at = snapshot.path().to_path_buf();
    assert!(
        !scratch
            .git_output(&at, &["rev-parse", "--verify", "--quiet", "HEAD"])
            .status
            .success(),
        "HEAD is unborn"
    );
    assert_eq!(scratch.git(&at, &["ls-files"]), "", "the index is empty");
    let listed: Vec<_> = std::fs::read_dir(&at)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(
        listed,
        vec![std::ffi::OsString::from(".git")],
        "the working tree is empty"
    );

    snapshot
        .restore_paths(
            &change,
            &[path("dir/added.txt"), path("gone.txt"), path("keep.txt")],
        )
        .unwrap();
    let staged = scratch.git(&at, &["diff", "--cached"]);
    assert!(staged.contains("new file mode 100644"), "{staged}");
    assert!(
        staged.contains("+first added line\n+second added line"),
        "{staged}"
    );
    assert!(staged.contains("+kept"), "{staged}");
    assert!(
        !at.join("gone.txt").exists(),
        "the source lacks it, so it is absent"
    );
    snapshot.close().unwrap();

    // Recorded, an empty base makes a commit with no parent.
    let mut snapshot = Snapshot::open(&repo, None).unwrap();
    let at = snapshot.path().to_path_buf();
    write(&at, "only.txt", "only\n");
    let recorded = snapshot.record("a first commit").unwrap();
    let read = history::commit(&at, "HEAD")
        .unwrap()
        .expect("the recorded commit");
    assert_eq!(read.id, recorded);
    assert!(read.parents.is_empty(), "a parentless commit");
    assert_eq!(
        history::changes(&at, None, &recorded).unwrap(),
        vec![Change::Added {
            path: path("only.txt")
        }]
    );
    drop(snapshot);
    assert!(!at.exists());

    let refused = Snapshot::open(&repo, Some(&Sha("not-an-id".to_owned())));
    assert!(refused.is_err(), "an id that is not hex is refused");
    assert_unchanged("the source repository", &source_before, &fingerprint(&repo));
    scratch.assert_home_untouched();
}

#[test]
fn a_restored_directory_is_replaced_whole_and_unusable_inputs_are_refused() {
    let scratch = Scratch::new();
    let Changed { repo, past, change } = changed_history(&scratch);

    let mut snapshot = Snapshot::open(&repo, Some(&change)).unwrap();
    let at = snapshot.path().to_path_buf();
    write(&at, "dir/stray.txt", "made in the snapshot\n");
    scratch.git(&at, &["add", "dir/stray.txt"]);
    snapshot.restore_paths(&past, &[path("dir")]).unwrap();
    let listed = scratch.git(&at, &["ls-files", "--", "dir"]);
    assert_eq!(
        listed, "dir/old.txt",
        "the directory holds exactly the source's"
    );
    assert!(!at.join("dir/stray.txt").exists());
    assert!(!at.join("dir/added.txt").exists());

    for unusable_id in ["abc", &"a".repeat(65)] {
        let refused = history::is_ancestor(&repo, &Sha(unusable_id.to_owned()), &change);
        assert!(
            matches!(&refused, Err(onevcs::Error::Invalid { reason }) if reason.contains("4 to 64")),
            "{unusable_id:?}: {refused:?}"
        );
    }
    for unusable in [
        "../outside.txt",
        "",
        ".git/config",
        ".GIT/config",
        "dir/.Git/HEAD",
    ] {
        let refused = snapshot.restore_paths(&change, &[path(unusable)]);
        assert!(refused.is_err(), "{unusable:?} is refused: {refused:?}");
    }
    // A path below a committed symlink is inside nothing: restoring it removes
    // nothing the link points at.
    if cfg!(unix) {
        let outside = scratch.path("outside");
        write(&outside, "victim.txt", "not the snapshot's\n");
        scratch.stage_symlink(&repo, "escape", outside.to_str().unwrap());
        scratch.git(&repo, &["commit", "--quiet", "-m", "a link out"]);
        let linked = id_of(&repo, "HEAD");
        scratch.git(&repo, &["reset", "--quiet", "--hard"]);
        let mut escaping = Snapshot::open(&repo, Some(&linked)).unwrap();
        assert!(std::fs::symlink_metadata(escaping.path().join("escape"))
            .unwrap()
            .file_type()
            .is_symlink());
        escaping
            .restore_paths(&past, &[path("escape/victim.txt")])
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(outside.join("victim.txt")).unwrap(),
            "not the snapshot's\n",
            "the link was not followed"
        );
        escaping.close().unwrap();
    }

    let absolute = scratch.path("absolute.txt");
    assert!(snapshot.restore_paths(&change, &[absolute]).is_err());
    let absent = Sha("0123456789abcdef0123456789abcdef01234567".to_owned());
    assert!(
        snapshot
            .restore_paths(&absent, &[path("keep.txt")])
            .is_err(),
        "a source commit the repository lacks is a fault"
    );
    snapshot.close().unwrap();

    assert!(history::is_ancestor(&repo, &absent, &change).is_err());
    assert!(history::changes(&repo, Some(&absent), &change).is_err());
    assert!(history::log(&repo, None, &Sha("HEAD".to_owned()), false).is_err());
    let not_a_repository = scratch.path("plain-directory");
    std::fs::create_dir(&not_a_repository).unwrap();
    assert!(history::is_shallow(&not_a_repository).is_err());
    assert!(Snapshot::open(&not_a_repository, None).is_err());
    scratch.assert_home_untouched();
}

#[test]
fn a_commit_is_read_as_its_object_holds_it_past_replacement_refs() {
    let scratch = Scratch::new();
    let repo = scratch.init("replaced");
    write(&repo, "a.txt", "root\n");
    let root = scratch.commit(&repo, "root");
    write(&repo, "a.txt", "one\n");
    let original = scratch.commit(
        &repo,
        "a subject that\nwraps onto a second line\n\nand a body",
    );
    write(&repo, "a.txt", "two\n");
    let stand_in = scratch.commit(&repo, "the stand-in");
    scratch.git(&repo, &["replace", &original.0, &stand_in.0]);
    assert_eq!(
        scratch.git(&repo, &["log", "-1", "--format=%s", &original.0]),
        "the stand-in",
        "git itself now shows the replacement"
    );

    let read = history::commit(&repo, &original.0)
        .unwrap()
        .expect("the original");
    assert_eq!(read.id, original);
    assert_eq!(read.parents, vec![root.clone()]);
    assert_eq!(
        read.summary, "a subject that wraps onto a second line",
        "the first paragraph, joined as git's subject joins it"
    );
    assert_eq!(
        ids(&history::log(&repo, None, &original, false).unwrap()),
        vec![original, root]
    );
    scratch.assert_home_untouched();
}

#[test]
fn the_repository_asked_is_the_one_named_whatever_git_dir_the_caller_inherited() {
    let scratch = Scratch::new();
    let decoy = scratch.init("decoy");
    write(&decoy, "decoy.txt", "decoy\n");
    let decoyed = scratch.commit(&decoy, "the decoy");
    let Changed { repo, past, change } = changed_history(&scratch);

    // As a caller running inside a git hook of some other repository would have it,
    // with every variable that could point git anywhere but where it is run.
    let decoy_git = decoy.join(".git");
    std::env::set_var("GIT_DIR", &decoy_git);
    std::env::set_var("GIT_WORK_TREE", &decoy);
    std::env::set_var("GIT_INDEX_FILE", decoy_git.join("index"));
    std::env::set_var("GIT_OBJECT_DIRECTORY", decoy_git.join("objects"));
    std::env::set_var(
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        decoy_git.join("objects"),
    );
    std::env::set_var("GIT_COMMON_DIR", &decoy_git);
    std::env::set_var("GIT_NAMESPACE", "decoy");
    std::env::set_var("GIT_PREFIX", "no/such/prefix/");
    std::env::set_var("GIT_CEILING_DIRECTORIES", &repo);
    std::env::set_var("GIT_DISCOVERY_ACROSS_FILESYSTEM", "0");

    assert_eq!(id_of(&repo, "HEAD"), change);
    assert_eq!(
        id_of(&repo, "main"),
        change,
        "no namespace hides the branch"
    );
    assert_eq!(
        history::commit(&repo.join("dir"), "HEAD")
            .unwrap()
            .map(|c| c.id),
        Some(change.clone()),
        "found from a subdirectory, past an inherited ceiling"
    );
    assert_eq!(
        history::commit(&repo, &decoyed.0).unwrap(),
        None,
        "no other repository's objects are borrowed"
    );
    assert_eq!(
        history::changes(&repo, Some(&past), &change).unwrap().len(),
        5
    );
    let mut snapshot = Snapshot::open(&repo, Some(&past)).unwrap();
    assert!(snapshot.path().join("gone.txt").exists());
    let recorded = snapshot.record("inside").unwrap();
    assert_eq!(
        history::commit(snapshot.path(), "HEAD")
            .unwrap()
            .map(|c| c.id),
        Some(recorded)
    );
    snapshot.close().unwrap();
    scratch.assert_home_untouched();
}

#[test]
fn a_snapshot_is_its_commits_bytes_whatever_the_hosts_git_configuration() {
    let scratch = Scratch::new();
    let Changed { repo, past, change } = changed_history(&scratch);
    write(&repo, "crlf.txt", "one\ntwo\n");
    let with_lf = scratch.commit(&repo, "line feeds");

    // A host configured to convert line endings, sign every commit with a program
    // that is not there, run a hook that leaves a mark, and refuse to guess an
    // identity — none of which a snapshot may depend on or set off.
    let hooks = scratch.path("hooks");
    let mark = scratch.path("a-hook-ran");
    for hook in [
        "post-checkout",
        "pre-commit",
        "post-commit",
        "post-index-change",
    ] {
        write(
            &hooks,
            hook,
            &format!("#!/bin/sh\necho {hook} >> '{}'\n", mark.display()),
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(hooks.join(hook), std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }
    }
    let global = scratch.path("global.gitconfig");
    std::fs::write(
        &global,
        format!(
            "[core]\n\tautocrlf = true\n\thooksPath = {}\n[commit]\n\tgpgSign = true\n\
             [gpg]\n\tprogram = {}\n[user]\n\tuseConfigOnly = true\n",
            hooks.display().to_string().replace('\\', "/"),
            scratch
                .path("no-such-gpg")
                .display()
                .to_string()
                .replace('\\', "/"),
        ),
    )
    .unwrap();
    std::env::set_var("GIT_CONFIG_GLOBAL", &global);
    std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
    for identity in [
        "GIT_AUTHOR_NAME",
        "GIT_AUTHOR_EMAIL",
        "GIT_COMMITTER_NAME",
        "GIT_COMMITTER_EMAIL",
        "EMAIL",
    ] {
        std::env::remove_var(identity);
    }

    let mut snapshot = Snapshot::open(&repo, Some(&with_lf)).unwrap();
    let at = snapshot.path().to_path_buf();
    assert_eq!(
        std::fs::read(at.join("crlf.txt")).unwrap(),
        b"one\ntwo\n",
        "the commit's own bytes, unconverted"
    );
    snapshot
        .restore_paths(&change, &[path("dir/added.txt")])
        .unwrap();
    snapshot.restore_paths(&past, &[path("gone.txt")]).unwrap();
    let recorded = snapshot.record("under a hostile host").unwrap();
    assert_eq!(
        history::commit(&at, "HEAD").unwrap().map(|c| c.id),
        Some(recorded),
        "recorded with no identity configured and signing demanded"
    );
    snapshot.close().unwrap();
    assert!(
        !mark.exists(),
        "a hook ran: {:?}",
        std::fs::read_to_string(&mark)
    );
    scratch.assert_home_untouched();
}

#[test]
fn a_sha256_repository_is_read_and_snapshotted() {
    let scratch = Scratch::new();
    let repo = scratch.path("sha256");
    std::fs::create_dir(&repo).unwrap();
    scratch.git(&repo, &["init", "--quiet", "--object-format=sha256"]);
    write(&repo, "a.txt", "one\n");
    let first = scratch.commit(&repo, "first");
    write(&repo, "b.txt", "two\n");
    let second = scratch.commit(&repo, "second");
    assert_eq!(second.0.len(), 64, "a SHA-256 id");

    let read = history::commit(&repo, "HEAD").unwrap().expect("the tip");
    assert_eq!(read.parents, vec![first.clone()]);
    assert_eq!(
        history::changes(&repo, None, &first).unwrap(),
        vec![Change::Added {
            path: path("a.txt")
        }],
        "the empty tree in this repository's own format"
    );
    let mut snapshot = Snapshot::open(&repo, Some(&first)).unwrap();
    snapshot.restore_paths(&second, &[path("b.txt")]).unwrap();
    let recorded = snapshot.record("borrowing a SHA-256 store").unwrap();
    assert_eq!(recorded.0.len(), 64);
    assert_eq!(
        history::changes(snapshot.path(), Some(&first), &recorded).unwrap(),
        vec![Change::Added {
            path: path("b.txt")
        }]
    );
    snapshot.close().unwrap();
    scratch.assert_home_untouched();
}

#[test]
fn a_snapshot_that_fails_to_open_leaves_no_directory_behind() {
    let scratch = Scratch::new();
    let temporary = scratch.path("tmp");
    std::fs::create_dir(&temporary).unwrap();
    for name in ["TMPDIR", "TMP", "TEMP"] {
        std::env::set_var(name, &temporary);
    }
    let Changed { repo, past, .. } = changed_history(&scratch);

    let opened = Snapshot::open(&repo, Some(&past)).unwrap();
    assert!(
        opened.path().starts_with(&temporary),
        "a snapshot is made in the temporary directory"
    );
    opened.close().unwrap();

    // The commit is present and its tree is not, so the open fails part way.
    let tree = scratch.git(&repo, &["rev-parse", &format!("{}^{{tree}}", past.0)]);
    let loose = repo.join(".git/objects").join(&tree[..2]).join(&tree[2..]);
    make_writable(&loose);
    std::fs::remove_file(&loose).expect("the tree is a loose object");
    let refused = Snapshot::open(&repo, Some(&past));
    assert!(
        refused.is_err(),
        "a tree that is not there cannot be checked out"
    );
    let left: Vec<_> = std::fs::read_dir(&temporary)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert!(left.is_empty(), "a failed open left {left:?} behind");

    // A store whose path an alternates file cannot name is refused, not misnamed.
    if cfg!(unix) {
        let awkward = scratch.init("a repository\nnamed across two lines");
        write(&awkward, "a.txt", "one\n");
        let only = scratch.commit(&awkward, "only");
        assert_eq!(id_of(&awkward, "HEAD"), only, "it is readable");
        assert_eq!(
            history::changes(&awkward, None, &only).unwrap(),
            vec![Change::Added {
                path: path("a.txt")
            }]
        );
        let refused = history::patch(&awkward, None, &only).unwrap_err();
        assert!(refused.to_string().contains("alternates"), "{refused}");
        let refused = Snapshot::open(&awkward, Some(&only));
        assert!(
            matches!(&refused, Err(onevcs::Error::Invalid { reason }) if reason.contains("alternates")),
            "{refused:?}"
        );
        assert_eq!(std::fs::read_dir(&temporary).unwrap().count(), 0);
    }
    scratch.assert_home_untouched();
}

/// git writes objects read-only, which Windows will not remove.
fn make_writable(path: &Path) {
    let mut permissions = std::fs::metadata(path).expect("the file").permissions();
    #[expect(
        clippy::permissions_set_readonly_false,
        reason = "a fixture's own scratch object, removed on purpose"
    )]
    permissions.set_readonly(false);
    std::fs::set_permissions(path, permissions).expect("the file made writable");
}

// Only a filesystem that stores a name as the bytes it was handed holds one that is
// not UTF-8; Apple's refuse it, and Windows names are UTF-16.
#[cfg(all(unix, not(target_vendor = "apple")))]
#[test]
fn a_path_that_is_not_utf8_is_reported_as_its_bytes() {
    use std::os::unix::ffi::OsStrExt;
    let scratch = Scratch::new();
    let repo = scratch.init("bytes");
    write(&repo, "a.txt", "root\n");
    let root = scratch.commit(&repo, "root");
    let name = std::ffi::OsStr::from_bytes(b"caf\xe9.txt");
    std::fs::write(repo.join(name), "bytes\n").unwrap();
    let added = scratch.commit(&repo, "a latin-1 name");
    assert_eq!(
        history::changes(&repo, Some(&root), &added).unwrap(),
        vec![Change::Added {
            path: PathBuf::from(name)
        }]
    );
    let mut snapshot = Snapshot::open(&repo, Some(&root)).unwrap();
    snapshot
        .restore_paths(&added, &[PathBuf::from(name)])
        .unwrap();
    assert_eq!(
        std::fs::read(snapshot.path().join(name)).unwrap(),
        b"bytes\n"
    );
    snapshot.close().unwrap();
    scratch.assert_home_untouched();
}

#[test]
fn a_git_refusal_inside_a_snapshot_is_an_error_that_moves_nothing() {
    let scratch = Scratch::new();
    let Changed { repo, past, change } = changed_history(&scratch);
    let mut snapshot = Snapshot::open(&repo, Some(&past)).unwrap();
    let at = snapshot.path().to_path_buf();

    // Another git process holding the snapshot's index refuses every write to it.
    let lock = at.join(".git").join("index.lock");
    std::fs::write(&lock, "").unwrap();
    write(&at, "new.txt", "new\n");
    let refused = snapshot.record("refused");
    assert!(
        matches!(&refused, Err(onevcs::Error::Invalid { reason }) if reason.contains("index.lock")),
        "{refused:?}"
    );
    assert_eq!(
        scratch.git(&at, &["rev-parse", "HEAD"]),
        past.0,
        "HEAD did not move"
    );
    let refused = snapshot.restore_paths(&change, &[path("dir/added.txt")]);
    assert!(
        matches!(&refused, Err(onevcs::Error::Invalid { reason }) if reason.contains("index.lock")),
        "{refused:?}"
    );
    assert_eq!(
        index_entry(&scratch, &at, "dir/added.txt"),
        "",
        "nothing staged"
    );

    // Released, the same snapshot records and restores.
    std::fs::remove_file(&lock).unwrap();
    snapshot
        .restore_paths(&change, &[path("dir/added.txt")])
        .unwrap();
    let recorded = snapshot.record("once released").unwrap();
    assert_eq!(
        sorted(history::changes(&at, Some(&past), &recorded).unwrap()),
        sorted(vec![
            Change::Added {
                path: path("dir/added.txt")
            },
            Change::Added {
                path: path("new.txt")
            },
        ])
    );
    snapshot.close().unwrap();
    scratch.assert_home_untouched();
}

// A directory this process may not write into is what makes a removal fail, and
// only Unix spells that as a mode.
#[cfg(unix)]
#[test]
fn a_close_that_cannot_remove_the_snapshot_says_so() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let Changed { repo, past, .. } = changed_history(&scratch);
    let snapshot = Snapshot::open(&repo, Some(&past)).unwrap();
    let at = snapshot.path().to_path_buf();
    let sealed = at.join("dir");
    std::fs::set_permissions(&sealed, std::fs::Permissions::from_mode(0o555)).unwrap();
    let probe = sealed.join("probe");
    if std::fs::write(&probe, "").is_ok() {
        // A process that ignores modes (root) cannot be refused this way.
        std::fs::remove_file(&probe).unwrap();
        std::fs::set_permissions(&sealed, std::fs::Permissions::from_mode(0o755)).unwrap();
        snapshot.close().unwrap();
        return;
    }

    let refused = snapshot.close();
    assert!(
        matches!(&refused, Err(onevcs::Error::Invalid { reason }) if reason.contains("cannot remove")),
        "{refused:?}"
    );
    assert!(sealed.exists(), "what could not be removed is still there");
    std::fs::set_permissions(&sealed, std::fs::Permissions::from_mode(0o755)).unwrap();
    let root = at
        .parent()
        .expect("the snapshot's own directory")
        .to_path_buf();
    std::fs::remove_dir_all(&root).unwrap();
    scratch.assert_home_untouched();
}

#[test]
fn a_restored_path_is_matched_literally_never_as_a_pattern() {
    let scratch = Scratch::new();
    let repo = scratch.init("patterns");
    write(&repo, "x[ab].txt", "literal before\n");
    write(&repo, "xa.txt", "matched before\n");
    let before = scratch.commit(&repo, "before");
    write(&repo, "x[ab].txt", "literal after\n");
    write(&repo, "xa.txt", "matched after\n");
    let after = scratch.commit(&repo, "after");

    let mut snapshot = Snapshot::open(&repo, Some(&before)).unwrap();
    let at = snapshot.path().to_path_buf();
    snapshot
        .restore_paths(&after, &[path("x[ab].txt")])
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(at.join("x[ab].txt")).unwrap(),
        "literal after\n"
    );
    assert_eq!(
        std::fs::read_to_string(at.join("xa.txt")).unwrap(),
        "matched before\n",
        "a path the name would match as a pattern is left alone"
    );
    assert_eq!(
        scratch.git(&at, &["diff", "HEAD", "--name-only"]),
        "x[ab].txt"
    );
    snapshot.close().unwrap();
    scratch.assert_home_untouched();
}

#[test]
fn a_snapshot_opened_from_a_linked_worktree_borrows_the_shared_store() {
    let scratch = Scratch::new();
    let Changed { repo, past, change } = changed_history(&scratch);
    let linked = scratch.path("linked");
    scratch.git(
        &repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "--detach",
            linked.to_str().expect("a UTF-8 scratch path"),
            &past.0,
        ],
    );
    let before = fingerprint(&repo);

    // A linked worktree's store is its main repository's, which git names absolutely.
    let mut snapshot = Snapshot::open(&linked, Some(&change)).unwrap();
    assert!(snapshot.path().join("dir/added.txt").exists());
    snapshot.restore_paths(&past, &[path("gone.txt")]).unwrap();
    snapshot.record("from a linked worktree").unwrap();
    snapshot.close().unwrap();
    assert_unchanged("the main repository", &before, &fingerprint(&repo));

    // Where a store's path is not text, it is refused rather than read as some other.
    #[cfg(all(unix, not(target_vendor = "apple")))]
    {
        use std::os::unix::ffi::OsStrExt;
        let named = scratch
            .dir
            .path()
            .join(std::ffi::OsStr::from_bytes(b"caf\xe9"));
        std::fs::create_dir(&named).unwrap();
        scratch.git(&named, &["init", "--quiet"]);
        write(&named, "a.txt", "one\n");
        let only = scratch.commit(&named, "only");
        let elsewhere = scratch.path("elsewhere");
        scratch.git(
            &named,
            &[
                "worktree",
                "add",
                "--quiet",
                "--detach",
                elsewhere.to_str().unwrap(),
                &only.0,
            ],
        );
        let refused = Snapshot::open(&elsewhere, Some(&only));
        assert!(
            matches!(&refused, Err(onevcs::Error::Invalid { reason }) if reason.contains("alternates")),
            "{refused:?}"
        );
    }
    scratch.assert_home_untouched();
}

// llmlint: ignore-block[expensive_tests_stay_behind_their_own_edge] measured, not assumed:
// the two journeys below run in 0.07s and 0.19s, the cost of the module's other journeys,
// which they sit beside in `onevcs-e2e` because they drive the same `history` module over
// the same scratch repositories.
/// The committer time git recorded for `rev`, as `CommitFacts` writes it: RFC 3339 in UTC.
fn committed_at(scratch: &Scratch, repo: &Path, rev: &str) -> String {
    let seconds: i64 = scratch
        .git(repo, &["log", "-1", "--format=%ct", rev])
        .parse()
        .expect("a commit time");
    time::OffsetDateTime::from_unix_timestamp(seconds)
        .expect("a time")
        .format(&time::format_description::well_known::Rfc3339)
        .expect("a stamp")
}

#[test]
fn commit_facts_name_date_attribute_and_link_each_commit_with_no_address_anywhere() {
    let scratch = Scratch::new();
    let repo = scratch.init("facts");
    write(&repo, "a.txt", "one\n");
    let root = scratch.commit(&repo, "root");
    scratch.git(&repo, &["switch", "--quiet", "-c", "side"]);
    write(&repo, "b.txt", "side\n");
    scratch.git(&repo, &["add", "--all"]);
    scratch.git(
        &repo,
        &[
            "commit",
            "--quiet",
            "--author",
            "Ada Lovelace <ada@private.example.invalid>",
            "-m",
            "feat: on the side\n\nA body naming nothing.",
        ],
    );
    let side = Sha(scratch.git(&repo, &["rev-parse", "HEAD"]));
    scratch.git(&repo, &["switch", "--quiet", "main"]);
    write(&repo, "a.txt", "two\n");
    let second = scratch.commit(&repo, "fix: on main");
    scratch.git(
        &repo,
        &["merge", "--quiet", "--no-ff", "-m", "Merge side", "side"],
    );
    let merge = id_of(&repo, "HEAD");
    scratch.git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "git@github.com:budget-owner/budget-app.git",
        ],
    );

    let facts = history::commit_facts(&repo, None, &merge, false).expect("the read answers");
    let shas: Vec<&str> = facts.iter().map(|f| f.sha.as_str()).collect();
    assert_eq!(shas.len(), 4, "every commit of the history: {facts:?}");
    assert_eq!(shas[0], merge.0, "newest first");
    let of = |sha: &Sha| {
        facts
            .iter()
            .find(|f| f.sha.as_str() == sha.0)
            .unwrap_or_else(|| panic!("{} is listed", sha.0))
    };
    let merged = of(&merge);
    assert_eq!(
        merged
            .parents
            .iter()
            .map(|p| p.as_str())
            .collect::<Vec<_>>(),
        [second.0.as_str(), side.0.as_str()],
        "a merge names both parents, in order"
    );
    assert_eq!(merged.summary, "Merge side");
    assert_eq!(merged.author, "History Journey");
    assert_eq!(
        merged.committed_at.as_str(),
        committed_at(&scratch, &repo, &merge.0)
    );
    assert_eq!(
        merged.url.as_deref(),
        Some(
            format!(
                "https://github.com/budget-owner/budget-app/commit/{}",
                merge.0
            )
            .as_str()
        )
    );
    let attributed = of(&side);
    assert_eq!(
        attributed.author, "Ada Lovelace",
        "the author, not the committer"
    );
    assert_eq!(attributed.summary, "feat: on the side", "the subject alone");
    assert!(of(&root).parents.is_empty(), "a root commit has no parents");
    let answer = serde_json::to_string(&facts).expect("facts serialize");
    for address in [
        "@private.example.invalid",
        "journey@example.invalid",
        "ada@",
    ] {
        assert!(
            !answer.contains(address),
            "no address in the answer: {answer}"
        );
        assert!(!format!("{facts:?}").contains(address), "nor in its Debug");
    }

    // The same range from a base, first parents only.
    let first_parent = history::commit_facts(&repo, Some(&root), &merge, true).expect("answers");
    assert_eq!(
        first_parent
            .iter()
            .map(|f| f.sha.as_str())
            .collect::<Vec<_>>(),
        [merge.0.as_str(), second.0.as_str()]
    );

    // An origin on a host onevcs knows nothing of links nowhere, and so does none.
    scratch.git(
        &repo,
        &[
            "remote",
            "set-url",
            "origin",
            "https://gitlab.com/budget-owner/budget-app.git",
        ],
    );
    let unlinked = history::commit_facts(&repo, Some(&second), &merge, false).expect("answers");
    assert!(unlinked.iter().all(|f| f.url.is_none()), "{unlinked:?}");
    scratch.git(&repo, &["remote", "remove", "origin"]);
    let unlinked = history::commit_facts(&repo, Some(&second), &merge, false).expect("answers");
    assert!(unlinked.iter().all(|f| f.url.is_none()), "{unlinked:?}");
    assert_eq!(unlinked.len(), 2, "the merge and the side commit");

    // A commit the repository does not hold, and a directory that is no repository,
    // are refused rather than answered empty.
    let absent = Sha("0".repeat(40));
    assert!(history::commit_facts(&repo, None, &absent, false).is_err());
    let plain = scratch.path("plain");
    std::fs::create_dir_all(&plain).expect("a directory");
    assert!(history::commit_facts(&plain, None, &merge, false).is_err());
    scratch.assert_home_untouched();
}

/// Write a commit object with exactly these headers, past git's own checks, as a
/// repository can come to hold one.
fn crafted(scratch: &Scratch, repo: &Path, headers: &str) -> Sha {
    let tree = scratch.git(repo, &["write-tree"]);
    let object = format!("tree {tree}\n{headers}\n\na crafted commit\n");
    let source = scratch.path("crafted-object");
    std::fs::write(&source, object).expect("the object's bytes");
    Sha(scratch.git(
        repo,
        &[
            "hash-object",
            "-t",
            "commit",
            "--literally",
            "-w",
            source.to_str().expect("a UTF-8 scratch path"),
        ],
    ))
}

#[test]
fn commit_facts_refuse_a_commit_whose_author_or_time_they_cannot_read_and_a_sha256_one() {
    let scratch = Scratch::new();
    let repo = scratch.init("crafted");
    scratch.commit(&repo, "root");
    for (headers, refusal) in [
        (
            "committer C <c@example.invalid> 1700000000 +0000",
            "no author header",
        ),
        (
            "author A <a@example.invalid> 1700000000 +0000",
            "no committer header",
        ),
        (
            "author Nobody 1700000000 +0000\ncommitter C <c@example.invalid> 1700000000 +0000",
            "author is not",
        ),
        (
            "author Ada <ada@example.invalid> extra < 1700000000 +0000\n\
             committer C <c@example.invalid> 1700000000 +0000",
            "author is not",
        ),
        (
            "author Ada > <ada@example.invalid> 1700000000 +0000\n\
             committer C <c@example.invalid> 1700000000 +0000",
            "author is not",
        ),
        (
            "author Ada <ada@example.invalid> > 1700000000 +0000\n\
             committer C <c@example.invalid> 1700000000 +0000",
            "author is not",
        ),
        (
            "author Ada <ada@example.invalid>\ncommitter C <c@example.invalid> 1700000000 +0000",
            "author is not",
        ),
        (
            "author A <a@example.invalid> 1700000000 +0000\ncommitter C <c@example.invalid>",
            "no committer time",
        ),
        (
            "author A <a@example.invalid> 1700000000 +0000\n\
             committer C <c@example.invalid> 99999999999999 +0000",
            "no timestamp names",
        ),
    ] {
        let commit = crafted(&scratch, &repo, headers);
        let error = history::commit_facts(&repo, None, &commit, false)
            .expect_err("an unreadable commit is refused, never answered");
        assert!(
            error.to_string().contains(refusal),
            "{headers:?} is refused naming {refusal:?}: {error}"
        );
    }

    // A configuration git cannot read is the read's refusal, never an answer with no link.
    let unreadable = scratch.init("unreadable-config");
    let head = scratch.commit(&unreadable, "root");
    let config = unreadable.join(".git").join("config");
    let mut text = std::fs::read_to_string(&config).expect("the repository's config");
    text.push_str("[remote \"origin\"\n\turl = never read\n");
    std::fs::write(&config, text).expect("a config git cannot read");
    let error = history::commit_facts(&unreadable, None, &head, false)
        .expect_err("an unreadable configuration is refused");
    assert!(
        error
            .to_string()
            .contains("git config --get remote.origin.url failed"),
        "the refusal is the link's read, before any commit is listed: {error}"
    );

    let sha256 = scratch.path("sha256");
    std::fs::create_dir_all(&sha256).expect("a directory");
    scratch.git(&sha256, &["init", "--quiet", "--object-format=sha256"]);
    let head = scratch.commit(&sha256, "a SHA-256 commit");
    let error = history::commit_facts(&sha256, None, &head, false)
        .expect_err("a SHA-256 commit has no CommitSha");
    assert!(error.to_string().contains("SHA-1"), "{error}");
    scratch.assert_home_untouched();
}
// llmlint: ignore-end[expensive_tests_stay_behind_their_own_edge]

/// A checkout on `feature/state`, its origin GitHub in its SSH spelling, holding one
/// committed file.
fn stated_checkout(scratch: &Scratch) -> (PathBuf, Sha) {
    let repo = scratch.init("stated");
    write(&repo, "tracked.txt", "tracked\n");
    let head = scratch.commit(&repo, "seed");
    scratch.git(&repo, &["checkout", "--quiet", "-b", "feature/state"]);
    scratch.git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "git@github.com:acme-corp/widget.git",
        ],
    );
    (repo, head)
}

#[test]
fn a_checkouts_state_is_read_with_no_state_root_at_all() {
    let scratch = Scratch::new();
    std::env::remove_var("ONEVCS_HOME");
    let (repo, head) = stated_checkout(&scratch);

    let state = history::checkout_state(&repo).expect("the read answers");
    assert_eq!(
        state.identity.as_deref(),
        Some("github.com/acme-corp/widget")
    );
    assert_eq!(state.head, head);
    assert_eq!(state.head_ref, HeadRef::Branch("feature/state".to_owned()));
    assert!(state.clean);

    // Asked from a subdirectory, it is the same checkout's state.
    std::fs::create_dir(repo.join("nested")).expect("a subdirectory");
    assert_eq!(
        history::checkout_state(&repo.join("nested")).expect("the read answers"),
        state
    );

    std::env::set_var("ONEVCS_HOME", "");
    write(&repo, "untracked.txt", "untracked\n");
    let state = history::checkout_state(&repo).expect("the read answers");
    assert!(!state.clean, "an untracked file is uncommitted work");
}

#[test]
fn a_checkouts_state_leaves_an_empty_state_root_empty_and_refuses_what_is_no_checkout() {
    let scratch = Scratch::new();
    let (repo, head) = stated_checkout(&scratch);
    scratch.git(&repo, &["remote", "remove", "origin"]);
    scratch.git(&repo, &["checkout", "--quiet", "--detach"]);
    write(&repo, "tracked.txt", "modified\n");

    let state = history::checkout_state(&repo).expect("the read answers");
    assert_eq!(state.identity, None);
    assert_eq!(state.head, head);
    assert_eq!(state.head_ref, HeadRef::Detached);
    assert!(!state.clean);

    let nowhere = scratch.path("no-checkout");
    std::fs::create_dir(&nowhere).expect("a plain directory");
    let error = history::checkout_state(&nowhere).expect_err("a plain directory is refused");
    assert!(
        error.to_string().contains("is not a git repository"),
        "{error}"
    );
    let unborn = scratch.init("unborn");
    let error = history::checkout_state(&unborn).expect_err("an unborn HEAD is refused");
    assert!(
        error.to_string().contains("has no commit checked out"),
        "{error}"
    );
    scratch.assert_home_untouched();
}

#[test]
fn a_checkouts_state_leaves_its_index_unwritten_and_refuses_one_git_cannot_read() {
    let scratch = Scratch::new();
    // A host that sets nothing about optional locks, whatever this one's shell exports:
    // that is the host on which git would otherwise refresh the index. The process is
    // this test's alone under nextest.
    std::env::remove_var("GIT_OPTIONAL_LOCKS");
    let (repo, _) = stated_checkout(&scratch);
    // The same bytes, with a modification time the index did not record: its stat data
    // is stale, which is what an ordinary `git status` rewrites the index to refresh. An
    // hour earlier rather than later, since an entry newer than the index is racy and
    // git leaves it unrefreshed either way.
    let tracked = repo.join("tracked.txt");
    write(&repo, "tracked.txt", "tracked\n");
    std::fs::File::options()
        .write(true)
        .open(&tracked)
        .expect("the tracked file")
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600))
        .expect("an earlier modification time");
    let index = repo.join(".git").join("index");
    let before = std::fs::read(&index).expect("the index");

    let state = history::checkout_state(&repo).expect("the read answers");
    assert!(state.clean, "the same bytes are no change");
    assert_eq!(
        std::fs::read(&index).expect("the index"),
        before,
        "the read rewrote the index"
    );

    std::fs::write(&index, b"not an index").expect("a corrupt index");
    let error = history::checkout_state(&repo).expect_err("an unreadable index is refused");
    assert!(error.to_string().contains("git status"), "{error}");
    scratch.assert_home_untouched();
}

/// Two paths name the same place, however each was spelled (a temporary directory
/// behind a link, Windows' verbatim namespace, git's forward slashes).
fn same_place(answer: &Path, expected: &Path) -> bool {
    std::fs::canonicalize(answer).expect("the answer exists")
        == std::fs::canonicalize(expected).expect("the expected path exists")
}

fn root_of(start: &Path) -> PathBuf {
    history::worktree_root(start)
        .expect("the read answers")
        .unwrap_or_else(|| panic!("{} is inside a working tree", start.display()))
}

#[test]
fn a_paths_working_tree_root_is_its_repositorys_linked_worktrees_or_submodules_and_none_outside() {
    let scratch = Scratch::new();
    let repo = scratch.init("rooted");
    write(&repo, "deep/er/file.txt", "a file\n");
    scratch.commit(&repo, "seed");

    for start in [
        repo.clone(),
        repo.join("deep"),
        repo.join("deep/er"),
        repo.join("deep/er/file.txt"),
    ] {
        let root = root_of(&start);
        assert!(root.is_absolute(), "{}", root.display());
        assert!(
            same_place(&root, &repo),
            "{} answered {}",
            start.display(),
            root.display()
        );
    }

    let linked = scratch.path("linked");
    scratch.git(
        &repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "--detach",
            linked.to_str().expect("a UTF-8 path"),
        ],
    );
    assert!(same_place(&root_of(&linked.join("deep/er")), &linked));

    let inner = scratch.init("inner");
    write(&inner, "inside.txt", "the submodule's file\n");
    scratch.commit(&inner, "the submodule's commit");
    let inner_url = onevcs::Url::from_directory_path(&inner).expect("a file URL");
    scratch.git(
        &repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "--quiet",
            inner_url.as_str(),
            "sub",
        ],
    );
    let submodule = repo.join("sub");
    assert!(same_place(&root_of(&submodule), &submodule));
    assert!(same_place(
        &root_of(&submodule.join("inside.txt")),
        &submodule
    ));

    #[cfg(unix)]
    {
        let into_tree = scratch.path("into-tree");
        std::os::unix::fs::symlink(repo.join("deep"), &into_tree).expect("a link");
        assert!(same_place(&root_of(&into_tree), &repo));
        // A directory's name may end in a space, and the root answered keeps it.
        let spaced = scratch.init("spaced ");
        assert!(same_place(&root_of(&spaced), &spaced));
        let to_file = scratch.path("to-file");
        std::os::unix::fs::symlink(repo.join("deep/er/file.txt"), &to_file).expect("a link");
        assert!(same_place(&root_of(&to_file), &repo));
    }

    let outside = scratch.path("outside");
    std::fs::create_dir(&outside).expect("a plain directory");
    assert_eq!(
        history::worktree_root(&outside).expect("the read answers"),
        None
    );
    assert_eq!(
        history::worktree_root(&repo.join(".git")).expect("the read answers"),
        None
    );
    // A repository git cannot read is a fault, never "inside no working tree".
    let broken = scratch.init("broken");
    std::fs::write(broken.join(".git/config"), "[core\n").expect("a config git cannot parse");
    let error = history::worktree_root(&broken).expect_err("an unreadable repository");
    assert!(error.to_string().contains("rev-parse"), "{error}");
    let error = history::worktree_root(&scratch.path("nowhere")).expect_err("no such path");
    assert!(error.to_string().contains("nowhere"), "{error}");
    scratch.assert_home_untouched();
}

#[test]
fn a_working_trees_files_are_what_git_does_not_ignore_with_symlinks_unfollowed() {
    use history::{WorktreeFile, WorktreeFileKind};
    let scratch = Scratch::new();
    let repo = scratch.init("listed");
    write(&repo, "tracked.txt", "tracked\n");
    write(&repo, "dir/tracked.txt", "tracked below\n");
    write(&repo, "gone.txt", "deleted from the tree\n");
    write(&repo, "removed/kept.txt", "deleted with its directory\n");
    write(&repo, "removed/deep/kept.txt", "and with one above it\n");
    write(&repo, ".gitignore", "*.log\n");
    write(&repo, "dir/.gitignore", "local-only.txt\n");
    scratch.commit(&repo, "seed");
    std::fs::remove_file(repo.join("gone.txt")).expect("a tracked file deleted");
    std::fs::remove_dir_all(repo.join("removed")).expect("a tracked directory deleted");

    write(&repo, "untracked.txt", "nobody added this\n");
    write(&repo, "dir/sub/untracked.txt", "nor this\n");
    write(&repo, "top.log", "ignored at the root\n");
    write(
        &repo,
        "dir/deeper.log",
        "ignored by the root's pattern below it\n",
    );
    write(
        &repo,
        "dir/local-only.txt",
        "ignored by the nested .gitignore\n",
    );
    write(&repo, ".git/info/exclude", "excluded.txt\n");
    write(&repo, "excluded.txt", "ignored by info/exclude\n");
    let global = scratch.path("global-ignore");
    std::fs::write(&global, "global.txt\n").expect("an excludes file");
    scratch.git(
        &repo,
        &[
            "config",
            "core.excludesFile",
            global.to_str().expect("a UTF-8 path"),
        ],
    );
    write(&repo, "global.txt", "ignored by core.excludesFile\n");

    let nested = repo.join("nested");
    std::fs::create_dir(&nested).expect("a nested repository");
    scratch.git(&nested, &["init", "--quiet"]);
    write(&nested, "inside.txt", "the nested repository's own\n");
    scratch.commit(&nested, "nested");

    // A tracked submodule is its gitlink: neither it nor anything inside it is listed.
    let inner = scratch.init("inner");
    write(&inner, "inside.txt", "the submodule's file\n");
    scratch.commit(&inner, "the submodule's commit");
    let inner_url = onevcs::Url::from_directory_path(&inner).expect("a file URL");
    scratch.git(
        &repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "--quiet",
            inner_url.as_str(),
            "sub",
        ],
    );
    assert!(
        repo.join("sub/inside.txt").exists(),
        "the submodule is checked out"
    );

    let file = |path: &str| WorktreeFile {
        path: PathBuf::from(path),
        kind: WorktreeFileKind::File,
    };
    let mut expected = vec![
        file(".gitignore"),
        file(".gitmodules"),
        file("dir/.gitignore"),
        file("dir/sub/untracked.txt"),
        file("dir/tracked.txt"),
        file("tracked.txt"),
        file("untracked.txt"),
    ];

    #[cfg(unix)]
    {
        // A link to a file and a link to a directory, one of each committed and not: the
        // directory's contents are never listed through it.
        std::os::unix::fs::symlink("tracked.txt", repo.join("link-to-file")).expect("a link");
        std::os::unix::fs::symlink("dir", repo.join("link-to-dir")).expect("a link");
        scratch.git(&repo, &["add", "link-to-dir"]);
        scratch.git(&repo, &["commit", "--quiet", "-m", "a committed link"]);
        let link = |path: &str| WorktreeFile {
            path: PathBuf::from(path),
            kind: WorktreeFileKind::Symlink,
        };
        expected.push(link("link-to-dir"));
        expected.push(link("link-to-file"));

        // A tracked directory replaced by a link to one holding the same name: git reads
        // the tracked file as deleted, and the link as what stands there now.
        write(
            &repo,
            "moved/kept.txt",
            "tracked, then moved behind a link\n",
        );
        scratch.git(&repo, &["add", "moved/kept.txt"]);
        scratch.git(&repo, &["commit", "--quiet", "-m", "a tracked directory"]);
        std::fs::remove_dir_all(repo.join("moved")).expect("the directory goes");
        std::os::unix::fs::symlink("dir", repo.join("moved")).expect("a link in its place");
        write(&repo, "dir/kept.txt", "reached through the link\n");
        expected.push(link("moved"));
        expected.push(file("dir/kept.txt"));
    }
    expected.sort();
    let index = std::fs::read(repo.join(".git/index")).expect("the index");

    let listed = history::worktree_files(&repo).expect("the listing answers");
    assert_eq!(listed, expected);
    assert_eq!(
        history::worktree_files(&repo.join("dir/sub")).expect("the listing answers"),
        expected,
        "asked from inside, it is the whole tree, relative to its root"
    );
    assert_eq!(
        std::fs::read(repo.join(".git/index")).expect("the index"),
        index,
        "the listing wrote the index"
    );

    let conflicted = scratch.init("conflicted");
    write(&conflicted, "both.txt", "base\n");
    scratch.commit(&conflicted, "base");
    scratch.git(&conflicted, &["checkout", "--quiet", "-b", "side"]);
    write(&conflicted, "both.txt", "side\n");
    scratch.commit(&conflicted, "side");
    scratch.git(&conflicted, &["checkout", "--quiet", "main"]);
    write(&conflicted, "both.txt", "main\n");
    scratch.commit(&conflicted, "main");
    let merge = scratch.git_output(&conflicted, &["merge", "--quiet", "side"]);
    assert!(!merge.status.success(), "the merge conflicts");
    assert_eq!(
        history::worktree_files(&conflicted).expect("the listing answers"),
        vec![file("both.txt")],
        "a path in conflict is one entry, whatever stages the index holds"
    );

    // An index git cannot read is a fault, never an empty tree.
    std::fs::write(conflicted.join(".git/index"), "no index\n").expect("a corrupt index");
    let error = history::worktree_files(&conflicted).expect_err("an unreadable index");
    assert!(error.to_string().contains("ls-files"), "{error}");

    let outside = scratch.path("outside");
    std::fs::create_dir(&outside).expect("a plain directory");
    let error = history::worktree_files(&outside).expect_err("no working tree");
    assert!(error.to_string().contains("no git working tree"), "{error}");
    scratch.assert_home_untouched();
}

/// A tracked path this process may not look at is a fault, never a deleted file: the file
/// itself, and a directory above it. Once it may, the same call lists it.
#[cfg(unix)]
#[test]
fn a_tracked_path_behind_a_closed_directory_is_an_error_until_it_opens() {
    use std::os::unix::fs::PermissionsExt;
    for tracked in ["closed/file.txt", "closed/below/file.txt"] {
        let scratch = Scratch::new();
        let repo = scratch.init("closing");
        write(&repo, tracked, "tracked\n");
        scratch.commit(&repo, "seed");
        let closed = repo.join("closed");
        let permit = |mode| {
            std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(mode))
                .expect("a mode");
        };
        permit(0o000);
        // A process that ignores modes (root) cannot be refused this way.
        let refusable = std::fs::symlink_metadata(repo.join(tracked)).is_err();
        let refused = history::worktree_files(&repo);
        permit(0o755);
        if refusable {
            let error = refused.expect_err("a path that cannot be looked at");
            assert!(error.to_string().contains("cannot read"), "{error}");
            assert!(error.to_string().contains("closed/"), "{error}");
        }
        let listed = history::worktree_files(&repo).expect("the listing answers");
        assert_eq!(
            listed,
            vec![history::WorktreeFile {
                path: PathBuf::from(tracked),
                kind: history::WorktreeFileKind::File,
            }]
        );
        scratch.assert_home_untouched();
    }
}

#[test]
fn a_shallow_clones_remedy_names_the_commands_that_deepen_and_unshallow_it() {
    let scratch = Scratch::new();
    let repo = scratch.init("full");
    write(&repo, "a.txt", "one\n");
    scratch.commit(&repo, "first");
    write(&repo, "a.txt", "two\n");
    scratch.commit(&repo, "second");
    assert_eq!(
        history::shallow_remedy(&repo).expect("the read answers"),
        None
    );

    let url = onevcs::Url::from_directory_path(&repo).expect("a file URL");
    let clone = scratch.path("shallow");
    scratch.git(
        scratch.dir.path(),
        &[
            "clone",
            "--quiet",
            "--depth",
            "1",
            url.as_str(),
            clone.to_str().expect("a UTF-8 scratch path"),
        ],
    );
    let remedy = history::shallow_remedy(&clone)
        .expect("the read answers")
        .expect("a shallow clone has a remedy");
    assert!(remedy.contains("git fetch --deepen="), "{remedy}");
    assert!(remedy.contains("git fetch --unshallow"), "{remedy}");

    // The advice is what a person runs: running it leaves the clone with nothing to say.
    scratch.git(&clone, &["fetch", "--quiet", "--unshallow"]);
    assert_eq!(
        history::shallow_remedy(&clone).expect("the read answers"),
        None
    );
    let error =
        history::shallow_remedy(&scratch.path("outside-nothing")).expect_err("no repository");
    assert!(!error.to_string().is_empty());
    scratch.assert_home_untouched();
}

fn change(number: u64) -> history::ChangeNumber {
    history::ChangeNumber(std::num::NonZeroU64::new(number).expect("a change number"))
}

/// Every piece of a checkout a fetch of change requests must leave alone: every ref
/// outside the namespace the fetch owns, HEAD, the index, the working tree and config.
#[derive(Debug, PartialEq)]
struct Untouchable {
    refs: String,
    head: String,
    index: Vec<u8>,
    tree: BTreeMap<PathBuf, Vec<u8>>,
    config: String,
    fetch_head: bool,
    shallow: Option<String>,
}

fn untouchable(scratch: &Scratch, repo: &Path) -> Untouchable {
    let refs = scratch
        .git(repo, &["for-each-ref", "--format=%(refname) %(objectname)"])
        .lines()
        .filter(|line| !line.starts_with("refs/onevcs/changes/"))
        .collect::<Vec<_>>()
        .join("\n");
    let head = format!(
        "{} {}",
        scratch.git(repo, &["symbolic-ref", "HEAD"]),
        scratch.git(repo, &["rev-parse", "HEAD"])
    );
    let mut tree = fingerprint(repo);
    tree.retain(|path, _| !path.starts_with(".git"));
    Untouchable {
        refs,
        head,
        index: std::fs::read(repo.join(".git/index")).expect("the index"),
        tree,
        config: std::fs::read_to_string(repo.join(".git/config")).expect("the config"),
        fetch_head: repo.join(".git/FETCH_HEAD").exists(),
        shallow: std::fs::read_to_string(repo.join(".git/shallow")).ok(),
    }
}

/// A GitHub repository with two open pull requests whose head branches are gone, the
/// way a squash merge leaves them: only `refs/pull/<N>/head` still reaches their
/// commits. It is served from a local directory standing in for `github.com`, and the
/// checkout's origin is the GitHub URL git is told to fetch from there.
struct Hosted {
    hosts: PathBuf,
    host: PathBuf,
    author: PathBuf,
    checkout: PathBuf,
    first: Sha,
    second: Sha,
}

fn hosted(scratch: &Scratch) -> Hosted {
    let hosts = scratch.path("hosts");
    let host = hosts.join("acme-corp/widget.git");
    std::fs::create_dir_all(&host).expect("the host's repository");
    scratch.git(&host, &["init", "--quiet", "--bare"]);
    let author = scratch.init("author");
    write(&author, "base.txt", "base\n");
    scratch.commit(&author, "base");
    let host_path = host.to_str().expect("a UTF-8 path");
    scratch.git(
        &author,
        &["push", "--quiet", host_path, "HEAD:refs/heads/main"],
    );
    scratch.git(&author, &["checkout", "--quiet", "-b", "first"]);
    write(&author, "first.txt", "one\n");
    scratch.commit(&author, "first, one");
    write(&author, "first.txt", "two\n");
    let first = scratch.commit(&author, "first, two");
    scratch.git(
        &author,
        &["push", "--quiet", host_path, "HEAD:refs/pull/1/head"],
    );
    scratch.git(&author, &["checkout", "--quiet", "main"]);
    scratch.git(&author, &["checkout", "--quiet", "-b", "second"]);
    write(&author, "second.txt", "one\n");
    let second = scratch.commit(&author, "second");
    scratch.git(
        &author,
        &["push", "--quiet", host_path, "HEAD:refs/pull/2/head"],
    );

    let checkout = scratch.path("checkout");
    scratch.git(
        scratch.dir.path(),
        &[
            "clone",
            "--quiet",
            host_path,
            checkout.to_str().expect("a UTF-8 path"),
        ],
    );
    let base = onevcs::Url::from_directory_path(&hosts).expect("a file URL");
    scratch.git(
        &checkout,
        &[
            "config",
            &format!("url.{base}.insteadOf"),
            "https://github.com/",
        ],
    );
    scratch.git(
        &checkout,
        &[
            "remote",
            "set-url",
            "origin",
            "https://github.com/acme-corp/widget.git",
        ],
    );
    Hosted {
        hosts,
        host,
        author,
        checkout,
        first,
        second,
    }
}

fn outcomes(fetched: &[history::FetchedChange]) -> Vec<(u64, history::ChangeFetch)> {
    fetched
        .iter()
        .map(|answer| (answer.change.0.get(), answer.outcome.clone()))
        .collect()
}

#[test]
fn change_requests_are_fetched_from_github_kept_offline_and_nothing_else_moves() {
    use history::ChangeFetch;
    let scratch = Scratch::new();
    let hosted = hosted(&scratch);
    let checkout = &hosted.checkout;
    // A checkout in the state a caller's is likely to be in: a branch of its own, a
    // tag, a stash, an uncommitted edit, and a refspec that would map pull requests to
    // remote-tracking refs if the fetch let it.
    scratch.git(checkout, &["checkout", "--quiet", "-b", "mine"]);
    scratch.git(checkout, &["tag", "kept"]);
    write(checkout, "base.txt", "stashed\n");
    scratch.git(checkout, &["stash", "push", "--quiet"]);
    write(checkout, "base.txt", "an uncommitted edit\n");
    scratch.git(
        checkout,
        &[
            "config",
            "--add",
            "remote.origin.fetch",
            "+refs/pull/*/head:refs/remotes/origin/pr/*",
        ],
    );
    assert_eq!(
        history::change_head(checkout, change(1)).expect("the read answers"),
        None
    );
    let before = untouchable(&scratch, checkout);

    let fetched =
        history::fetch_changes(checkout, &[change(2), change(1)]).expect("the fetch answers");
    assert_eq!(
        outcomes(&fetched),
        vec![
            (
                2,
                ChangeFetch::Available {
                    head: hosted.second.clone()
                }
            ),
            (
                1,
                ChangeFetch::Available {
                    head: hosted.first.clone()
                }
            ),
        ]
    );
    assert_eq!(
        untouchable(&scratch, checkout),
        before,
        "the fetch moved something it must not"
    );

    // Kept: answered, with their whole history, by a checkout whose origin is gone.
    let moved = scratch.path("hosts-away");
    std::fs::rename(&hosted.hosts, &moved).expect("the host goes away");
    assert_eq!(
        history::change_head(checkout, change(1)).expect("the read answers"),
        Some(hosted.first.clone())
    );
    assert_eq!(
        history::change_head(checkout, change(2)).expect("the read answers"),
        Some(hosted.second.clone())
    );
    let base = history::commit(checkout, "main")
        .expect("the read answers")
        .expect("main")
        .id;
    assert_eq!(
        history::log(checkout, Some(&base), &hosted.first, false)
            .expect("the history is here")
            .len(),
        2
    );
    let unreachable =
        history::fetch_changes(checkout, &[change(1), change(2)]).expect("the fetch answers");
    for (number, outcome) in outcomes(&unreachable) {
        assert!(
            matches!(&outcome, ChangeFetch::Unreachable { detail } if !detail.is_empty()),
            "change {number}: {outcome:?}"
        );
    }
    assert_eq!(
        history::change_head(checkout, change(1)).expect("the read answers"),
        Some(hosted.first.clone()),
        "a fetch that reached nothing leaves the kept copy"
    );
    std::fs::rename(&moved, &hosted.hosts).expect("the host comes back");

    // A number the host lacks is answered for itself, and stops no other.
    let fetched =
        history::fetch_changes(checkout, &[change(99), change(2)]).expect("the fetch answers");
    assert_eq!(
        outcomes(&fetched),
        vec![
            (99, ChangeFetch::NotOnHost),
            (
                2,
                ChangeFetch::Available {
                    head: hosted.second.clone()
                }
            ),
        ]
    );
    assert_eq!(
        history::change_head(checkout, change(99)).expect("the read answers"),
        None
    );

    let fetched = history::fetch_changes(checkout, &[change(1), change(2), change(1)])
        .expect("the fetch answers");
    assert_eq!(
        outcomes(&fetched),
        vec![
            (
                1,
                ChangeFetch::Available {
                    head: hosted.first.clone()
                }
            ),
            (
                2,
                ChangeFetch::Available {
                    head: hosted.second.clone()
                }
            ),
            (
                1,
                ChangeFetch::Available {
                    head: hosted.first.clone()
                }
            ),
        ]
    );

    // A head force-pushed on the host is the head the next fetch answers.
    scratch.git(&hosted.author, &["checkout", "--quiet", "first"]);
    write(&hosted.author, "first.txt", "rewritten\n");
    scratch.git(&hosted.author, &["add", "--all"]);
    scratch.git(
        &hosted.author,
        &["commit", "--quiet", "--amend", "-m", "first, rewritten"],
    );
    let rewritten = Sha(scratch.git(&hosted.author, &["rev-parse", "HEAD"]));
    scratch.git(
        &hosted.author,
        &[
            "push",
            "--quiet",
            "--force",
            hosted.host.to_str().expect("a UTF-8 path"),
            "HEAD:refs/pull/1/head",
        ],
    );
    let fetched = history::fetch_changes(checkout, &[change(1)]).expect("the fetch answers");
    assert_eq!(
        outcomes(&fetched),
        vec![(
            1,
            ChangeFetch::Available {
                head: rewritten.clone()
            }
        )]
    );
    assert_eq!(
        history::change_head(checkout, change(1)).expect("the read answers"),
        Some(rewritten)
    );
    assert_eq!(
        untouchable(&scratch, checkout),
        before,
        "a later fetch moved something it must not"
    );
    scratch.assert_home_untouched();
}

#[test]
fn a_change_request_fetch_says_why_without_an_origin_or_on_another_host() {
    use history::ChangeFetch;
    let scratch = Scratch::new();
    let repo = scratch.init("no-origin");
    write(&repo, "a.txt", "a\n");
    scratch.commit(&repo, "seed");
    assert_eq!(
        outcomes(
            &history::fetch_changes(&repo, &[change(1), change(3)]).expect("the fetch answers")
        ),
        vec![(1, ChangeFetch::NoOrigin), (3, ChangeFetch::NoOrigin)]
    );
    assert_eq!(
        history::fetch_changes(&repo, &[]).expect("the fetch answers"),
        vec![]
    );

    scratch.git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "https://gitlab.com/group/project.git",
        ],
    );
    assert_eq!(
        outcomes(&history::fetch_changes(&repo, &[change(4)]).expect("the fetch answers")),
        vec![(
            4,
            ChangeFetch::UnsupportedHost {
                identity: "gitlab.com/group/project".to_owned()
            }
        )]
    );
    assert_eq!(
        history::change_head(&repo, change(4)).expect("the read answers"),
        None
    );

    scratch.git(&repo, &["config", "remote.origin.url", " "]);
    let error = history::fetch_changes(&repo, &[change(1)]).expect_err("a blank origin");
    assert!(error.to_string().contains("unusable URL"), "{error}");

    let outside = scratch.path("outside");
    std::fs::create_dir(&outside).expect("a plain directory");
    let error = history::fetch_changes(&outside, &[change(1)]).expect_err("not a repository");
    assert!(
        error.to_string().contains("is not a git repository"),
        "{error}"
    );
    let error = history::change_head(&outside, change(1)).expect_err("not a repository");
    assert!(
        error.to_string().contains("is not a git repository"),
        "{error}"
    );
    scratch.assert_home_untouched();
}

/// The checkout's GitHub origin served from the stand-in host under `protocol.file`
/// refused: a failure git words as neither a refusal nor an unreachable host.
#[test]
fn a_change_request_fetch_git_fails_in_words_it_cannot_classify_is_an_error() {
    let scratch = Scratch::new();
    let hosted = hosted(&scratch);
    scratch.git(
        &hosted.checkout,
        &["config", "protocol.file.allow", "never"],
    );
    let error = history::fetch_changes(&hosted.checkout, &[change(1)])
        .expect_err("git refusing its own transport is a fault");
    assert!(error.to_string().contains("not allowed"), "{error}");
    assert_eq!(
        history::change_head(&hosted.checkout, change(1)).expect("the read answers"),
        None
    );
    scratch.assert_home_untouched();
}

/// Point the hosted checkout's origin at `url` and drop the rewrite to the local stand-in,
/// so what answers is the double the caller puts at the host boundary.
fn without_its_stand_in(scratch: &Scratch, hosted: &Hosted, url: &str) {
    let base = onevcs::Url::from_directory_path(&hosted.hosts).expect("a file URL");
    let rewrite = format!("url.{base}.insteadOf");
    scratch.git(&hosted.checkout, &["config", "--unset", &rewrite]);
    scratch.git(&hosted.checkout, &["remote", "set-url", "origin", url]);
}

/// Every change request asked for is `Denied` in git's own words, every one of `reasons`
/// among them, and the refusal leaves no copy and moves nothing.
fn assert_denied(scratch: &Scratch, checkout: &Path, reasons: &[&str]) {
    use history::ChangeFetch;
    let before = untouchable(scratch, checkout);
    let fetched =
        history::fetch_changes(checkout, &[change(2), change(1)]).expect("the fetch answers");
    let numbers: Vec<u64> = fetched.iter().map(|answer| answer.change.0.get()).collect();
    assert_eq!(numbers, vec![2, 1]);
    for answer in &fetched {
        let ChangeFetch::Denied { detail } = &answer.outcome else {
            panic!("a refusal is Denied: {answer:?}");
        };
        for reason in reasons {
            assert!(detail.contains(reason), "{reason:?} is not in {detail:?}");
        }
        assert!(!detail.contains(TURNED_DOWN), "{detail}");
        assert_eq!(
            history::change_head(checkout, answer.change).expect("the read answers"),
            None
        );
    }
    assert_eq!(untouchable(scratch, checkout), before);
}

/// The password the HTTP host turns down.
const TURNED_DOWN: &str = "turned-down";

/// Serve GitHub's HTTP refusals on a loopback port until the test's process ends: `401`
/// to a caller with no credential, as GitHub first answers git, and `refusal` (a status
/// line and GitHub's words for it) to one with any.
fn refusing_http_host(refusal: (&'static str, &'static str)) -> std::net::SocketAddr {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a loopback port");
    let address = listener.local_addr().expect("the port bound");
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.expect("git connects");
            let request: Vec<String> = BufReader::new(&stream)
                .lines()
                .map(|line| line.expect("a request line"))
                .take_while(|line| !line.is_empty())
                .collect();
            let authorized = request
                .iter()
                .any(|line| line.to_lowercase().starts_with("authorization:"));
            let (status, body) = if authorized {
                refusal
            } else {
                ("401 Unauthorized", "")
            };
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\
                 WWW-Authenticate: Basic realm=\"GitHub\"\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .expect("git reads the refusal");
        }
    });
    address
}

#[test]
fn a_change_request_fetch_github_refuses_over_https_is_denied_with_gits_reason() {
    let refusals: [((&str, &str), &[&str]); 2] = [
        (
            (
                "401 Unauthorized",
                "Invalid username or token. Password authentication is not supported for \
                 Git operations.",
            ),
            &["Invalid username or token", "Authentication failed"],
        ),
        (
            ("404 Not Found", "Repository not found."),
            &["Repository not found.", "/acme-corp/widget.git/' not found"],
        ),
    ];
    for (refusal, reasons) in refusals {
        let scratch = Scratch::new();
        let hosted = hosted(&scratch);
        without_its_stand_in(&scratch, &hosted, "https://github.com/acme-corp/widget.git");
        let address = refusing_http_host(refusal);
        let rewrite = format!("url.http://journey:{TURNED_DOWN}@{address}/.insteadOf");
        for (key, value) in [
            (rewrite.as_str(), "https://github.com/"),
            // This host's proxy and credential helpers have no part in the answer.
            ("http.proxy", ""),
            ("credential.helper", ""),
        ] {
            scratch.git(&hosted.checkout, &["config", key, value]);
        }
        assert_denied(&scratch, &hosted.checkout, reasons);
        scratch.assert_home_untouched();
    }
}

#[test]
fn a_change_request_fetch_github_refuses_over_ssh_is_denied_with_gits_reason() {
    let scratch = Scratch::new();
    // It would take the place of the command configured below.
    std::env::remove_var("GIT_SSH_COMMAND");
    std::env::set_var("LC_ALL", "de_DE.UTF-8");
    let hosted = hosted(&scratch);
    without_its_stand_in(&scratch, &hosted, "git@github.com:acme-corp/widget.git");
    let ssh = scratch.path("ssh");
    // Refuses the key only when asked, as git asks ssh, for this repository on GitHub, and
    // by a git told to speak untranslated: its words are what the answer is read from, and
    // this host may have no translation of them for a missing one to show itself by.
    // llmlint: ignore-block[e2e_not_mocked] the host is the one thing doubled: onevcs and git are real, and git starts this through its own `core.sshCommand`. A real refusal of a key needs an sshd, which the Windows and macOS hosts this runs on do not all have, and GitHub itself is out of an offline tier's reach.
    std::fs::write(
        &ssh,
        "case \"$LC_ALL $*\" in\n\
         \"C \"*\"git@github.com git-upload-pack 'acme-corp/widget.git'\")\n\
         echo 'git@github.com: Permission denied (publickey).' >&2;;\n\
         *) echo \"not what git asks ssh: $LC_ALL $*\" >&2;;\n\
         esac\n\
         exit 255\n",
    )
    .expect("the ssh command");
    // llmlint: ignore-end[e2e_not_mocked]
    let ssh = ssh.to_str().expect("a UTF-8 path").replace('\\', "/");
    for (key, value) in [
        ("core.sshCommand", format!("sh '{ssh}'").as_str()),
        ("ssh.variant", "ssh"),
    ] {
        scratch.git(&hosted.checkout, &["config", key, value]);
    }
    assert_denied(
        &scratch,
        &hosted.checkout,
        &[
            "Permission denied (publickey)",
            "Could not read from remote repository",
        ],
    );
    scratch.assert_home_untouched();
}

/// An origin only git's rewrite makes GitHub's is GitHub's: it is fetched from, here
/// through a proxy nothing listens on so that no request leaves this machine, and its
/// failure is the host's unreachability rather than an unsupported host.
#[test]
fn an_origin_git_rewrites_to_github_is_fetched_from_github() {
    use history::ChangeFetch;
    let scratch = Scratch::new();
    // The proxy is the one route out; a bypass this host's shell exports would skip it.
    for name in ["NO_PROXY", "no_proxy"] {
        std::env::remove_var(name);
    }
    let repo = scratch.init("shorthand");
    write(&repo, "a.txt", "a\n");
    scratch.commit(&repo, "seed");
    scratch.git(
        &repo,
        &["remote", "add", "origin", "gh:acme-corp/widget.git"],
    );
    scratch.git(
        &repo,
        &["config", "url.https://github.com/.insteadOf", "gh:"],
    );
    scratch.git(&repo, &["config", "http.proxy", "http://127.0.0.1:1"]);
    let fetched = history::fetch_changes(&repo, &[change(1)]).expect("the fetch answers");
    let [answer] = fetched.as_slice() else {
        panic!("one answer per change: {fetched:?}");
    };
    assert!(
        matches!(&answer.outcome, ChangeFetch::Unreachable { detail } if detail.contains("127.0.0.1")),
        "{answer:?}"
    );
    scratch.assert_home_untouched();
}

/// Arrange for `action`, a shell command, to run just before the first git command
/// `command` names by its opening arguments: a window milliseconds wide, so it is arranged
/// rather than waited for, the way `racing.rs` arranges its windows. `git` becomes a shim
/// that runs `action` there once and then the real git, which `action` may call as
/// `"$real"`. The path answered exists once the action has run.
#[cfg(unix)]
fn before_the_first(scratch: &Scratch, command: &str, action: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let found = Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .expect("sh runs");
    let real = String::from_utf8(found.stdout).expect("a UTF-8 path");
    let real = real.trim();
    assert!(!real.is_empty(), "git is on PATH");
    let bin = scratch.path("shim-bin");
    std::fs::create_dir(&bin).expect("a directory for the shim");
    let fired = scratch.path("shim-fired");
    let shim = bin.join("git");
    let script = format!(
        "#!/bin/sh\n\
         real='{real}'\n\
         case \"$*\" in '{command}'*)\n\
         if [ ! -e '{fired}' ]; then\n\
         : > '{fired}'\n\
         {action} || exit 97\n\
         fi;;\n\
         esac\n\
         exec \"$real\" \"$@\"\n",
        fired = fired.display(),
    );
    std::fs::write(&shim, script).expect("the shim");
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).expect("executable");
    // Set before onevcs first asks for git, which it then resolves off `PATH` for good;
    // the process is this test's alone under nextest.
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&inherited)))
        .expect("a PATH");
    std::env::set_var("PATH", path);
    fired
}

/// The host stops serving a change request between listing it and fetching it. The one
/// fetch of both then fails, and each is fetched and answered for itself.
#[cfg(unix)]
#[test]
fn a_change_request_the_host_drops_after_listing_it_stops_no_other() {
    use history::ChangeFetch;
    let scratch = Scratch::new();
    let hosted = hosted(&scratch);
    let host = hosted.host.to_str().expect("a UTF-8 path");
    scratch.git(
        &hosted.author,
        &["push", "--quiet", host, "main:refs/pull/3/head"],
    );
    let fired = before_the_first(
        &scratch,
        "fetch",
        &format!("\"$real\" --git-dir='{host}' update-ref -d refs/pull/3/head"),
    );

    let fetched = history::fetch_changes(&hosted.checkout, &[change(3), change(1)])
        .expect("the fetch answers");
    assert!(
        fired.exists(),
        "the host dropped the change between listing and fetching it"
    );
    assert_eq!(
        outcomes(&fetched),
        vec![
            (3, ChangeFetch::NotOnHost),
            (
                1,
                ChangeFetch::Available {
                    head: hosted.first.clone()
                }
            ),
        ]
    );
    scratch.assert_home_untouched();
}

/// The host goes away between listing the change requests and fetching them: every one is
/// answered as unreachable, none as missing, and no copy is kept.
#[cfg(unix)]
#[test]
fn a_host_that_goes_away_after_listing_answers_every_change_request_unreachable() {
    use history::ChangeFetch;
    let scratch = Scratch::new();
    let hosted = hosted(&scratch);
    let host = hosted.host.to_str().expect("a UTF-8 path");
    let fired = before_the_first(&scratch, "fetch", &format!("mv '{host}' '{host}.away'"));

    let fetched = history::fetch_changes(&hosted.checkout, &[change(2), change(1)])
        .expect("the fetch answers");
    assert!(
        fired.exists(),
        "the host went away between listing and fetching"
    );
    let numbers: Vec<u64> = fetched.iter().map(|answer| answer.change.0.get()).collect();
    assert_eq!(numbers, vec![2, 1]);
    for answer in &fetched {
        assert!(
            matches!(&answer.outcome, ChangeFetch::Unreachable { detail } if detail.contains("widget.git")),
            "{answer:?}"
        );
        assert_eq!(
            history::change_head(&hosted.checkout, answer.change).expect("the read answers"),
            None
        );
    }
    scratch.assert_home_untouched();
}

/// The host serves the change request and this repository cannot keep it, because another
/// git holds the lock on the ref it is kept under: a fault here, never an answer about the
/// host. Once the lock is gone the same call answers.
#[test]
fn a_change_request_whose_local_ref_is_locked_is_an_error_until_the_lock_goes() {
    use history::ChangeFetch;
    let scratch = Scratch::new();
    let hosted = hosted(&scratch);
    let kept = hosted.checkout.join(".git/refs/onevcs/changes/1");
    std::fs::create_dir_all(&kept).expect("the ref's directory");
    let lock = kept.join("head.lock");
    std::fs::write(&lock, "").expect("another git's lock");

    let asked = [change(2), change(1)];
    let error = history::fetch_changes(&hosted.checkout, &asked)
        .expect_err("a ref that cannot be written is a fault");
    assert!(error.to_string().contains("cannot lock ref"), "{error}");
    assert_eq!(
        history::change_head(&hosted.checkout, change(1)).expect("the read answers"),
        None
    );

    std::fs::remove_file(&lock).expect("the lock goes");
    let fetched = history::fetch_changes(&hosted.checkout, &asked).expect("the fetch answers");
    let available = |head: &Sha| ChangeFetch::Available { head: head.clone() };
    assert_eq!(
        outcomes(&fetched),
        vec![
            (2, available(&hosted.second)),
            (1, available(&hosted.first))
        ]
    );
    scratch.assert_home_untouched();
}

/// More change requests in one call than one listing names: every one is answered, in
/// order, from the listings of each batch together.
#[test]
fn a_call_for_more_change_requests_than_one_listing_names_answers_every_one() {
    use history::ChangeFetch;
    let scratch = Scratch::new();
    let hosted = hosted(&scratch);
    let host = hosted.host.to_str().expect("a UTF-8 path");
    scratch.git(
        &hosted.author,
        &["push", "--quiet", host, "main:refs/pull/150/head"],
    );
    let main = id_of(&hosted.author, "main");
    let asked: Vec<_> = (1..=150).rev().map(change).collect();
    let fetched = history::fetch_changes(&hosted.checkout, &asked).expect("the fetch answers");
    let expected: Vec<_> = (1..=150u64)
        .rev()
        .map(|number| {
            let outcome = match number {
                1 => ChangeFetch::Available {
                    head: hosted.first.clone(),
                },
                2 => ChangeFetch::Available {
                    head: hosted.second.clone(),
                },
                150 => ChangeFetch::Available { head: main.clone() },
                _ => ChangeFetch::NotOnHost,
            };
            (number, outcome)
        })
        .collect();
    assert_eq!(outcomes(&fetched), expected);
    scratch.assert_home_untouched();
}

/// A depth-1 clone of the hosted repository, its origin the GitHub URL git is told to
/// fetch from the stand-in.
fn shallow_checkout(scratch: &Scratch, hosted: &Hosted) -> PathBuf {
    let url = onevcs::Url::from_directory_path(&hosted.host).expect("a file URL");
    let shallow = scratch.path("shallow");
    let at = shallow.to_str().expect("a UTF-8 path");
    scratch.git(
        scratch.dir.path(),
        &["clone", "--quiet", "--depth", "1", url.as_str(), at],
    );
    let hosts = onevcs::Url::from_directory_path(&hosted.hosts).expect("a file URL");
    let rewrite = format!("url.{hosts}.insteadOf");
    scratch.git(&shallow, &["config", &rewrite, "https://github.com/"]);
    let origin = "https://github.com/acme-corp/widget.git";
    scratch.git(&shallow, &["remote", "set-url", "origin", origin]);
    shallow
}

/// A depth-1 clone, as CI checks one out, fetches every commit a change request's head
/// reaches, those below the clone's own boundary included, and stays the shallow clone it
/// was. What it fetched outlives a `git gc`, which counts nothing below a boundary as
/// reachable.
#[test]
fn a_shallow_clone_fetches_a_change_requests_whole_history_and_stays_shallow() {
    use history::ChangeFetch;
    let scratch = Scratch::new();
    let hosted = hosted(&scratch);
    let host = hosted.host.to_str().expect("a UTF-8 path");
    let author = &hosted.author;
    scratch.git(author, &["checkout", "--quiet", "main"]);
    let base = id_of(author, "HEAD");
    write(author, "middle.txt", "middle\n");
    let middle = scratch.commit(author, "middle");
    write(author, "tip.txt", "tip\n");
    let tip = scratch.commit(author, "tip");
    scratch.git(author, &["push", "--quiet", host, "main"]);
    write(author, "third.txt", "third\n");
    let third = scratch.commit(author, "third");
    scratch.git(author, &["push", "--quiet", host, "HEAD:refs/pull/3/head"]);

    let shallow = shallow_checkout(&scratch, &hosted);

    let held = |id: &Sha| {
        history::commit(&shallow, &id.0)
            .expect("the read answers")
            .is_some()
    };
    assert!(history::is_shallow(&shallow).expect("the read answers"));
    assert!(held(&tip) && !held(&middle) && !held(&base));
    let before = untouchable(&scratch, &shallow);
    let fetch = |number: u64, head: &Sha| {
        let fetched = history::fetch_changes(&shallow, &[change(number)]).expect("it answers");
        let available = ChangeFetch::Available { head: head.clone() };
        assert_eq!(outcomes(&fetched), vec![(number, available)]);
    };

    // Cut from below the boundary, so it reaches the oldest commit and not the middle one.
    fetch(1, &hosted.first);
    assert!(held(&base) && !held(&middle));
    // Cut from the boundary commit itself, which the clone holds and whose parent it lacks.
    fetch(3, &third);
    assert!(held(&middle), "the boundary commit's parent is here");
    // A branch whose name ends as the ref of a change request the host lacks does: it is
    // advertised for the same pattern, and names no change request.
    let lookalike = "first:refs/heads/refs/pull/99/head";
    scratch.git(author, &["push", "--quiet", host, lookalike]);
    let fetched = history::fetch_changes(&shallow, &[change(99)]).expect("it answers");
    assert_eq!(outcomes(&fetched), vec![(99, ChangeFetch::NotOnHost)]);
    assert_eq!(
        history::change_head(&shallow, change(99)).expect("the read answers"),
        None
    );
    // Asked again with its history held, and once more after its head moved on the host.
    fetch(3, &third);
    write(author, "third.txt", "third, again\n");
    let moved = scratch.commit(author, "third, again");
    scratch.git(author, &["push", "--quiet", host, "HEAD:refs/pull/3/head"]);
    fetch(3, &moved);
    assert_eq!(
        untouchable(&scratch, &shallow),
        before,
        "the fetch moved something it must not"
    );

    scratch.git(&shallow, &["gc", "--quiet", "--prune=now"]);
    std::fs::remove_dir_all(&hosted.hosts).expect("the host goes away");
    // Every parent named from the head down to the root commit is here, read by id.
    let mut walked = Vec::new();
    let mut next = history::change_head(&shallow, change(3)).expect("the read answers");
    while let Some(id) = next {
        let commit = history::commit(&shallow, &id.0)
            .expect("the read answers")
            .unwrap_or_else(|| panic!("{} is not held", id.0));
        next = commit.parents.first().cloned();
        walked.push(id);
    }
    assert_eq!(walked, vec![moved, third, tip, middle.clone(), base]);
    let snapshot = Snapshot::open(&shallow, Some(&middle)).expect("its files are here too");
    assert!(snapshot.path().join("middle.txt").exists());
    assert!(!snapshot.path().join("tip.txt").exists());
    snapshot.close().expect("it closes");
    assert!(history::is_shallow(&shallow).expect("the read answers"));
    scratch.assert_home_untouched();
}

/// A shallow clone's own refs cannot be written, because another git holds the lock: the
/// ref a held change request is kept under, then the one its ancestors are. Each is a
/// fault, and once the lock goes the same call answers and keeps both.
#[test]
fn a_shallow_clone_whose_refs_are_locked_is_an_error_until_the_lock_goes() {
    use history::ChangeFetch;
    let scratch = Scratch::new();
    let hosted = hosted(&scratch);
    let host = hosted.host.to_str().expect("a UTF-8 path");
    let author = &hosted.author;
    scratch.git(author, &["checkout", "--quiet", "main"]);
    let base = id_of(author, "HEAD");
    write(author, "tip.txt", "tip\n");
    let tip = scratch.commit(author, "tip");
    let refs = ["main", "HEAD:refs/pull/3/head", "HEAD:refs/pull/4/head"];
    scratch.git(author, &[&["push", "--quiet", host], &refs[..]].concat());
    let shallow = shallow_checkout(&scratch, &hosted);
    let namespace = shallow.join(".git/refs/onevcs/changes");
    let kept = |name: &str| {
        let name = format!("refs/onevcs/changes/{name}");
        let read = scratch.git_output(&shallow, &["rev-parse", "--verify", "--quiet", &name]);
        read.status.success()
    };
    let ancestor = format!("ancestors/{}", base.0);

    // Change 3 is fetched; change 4, the same head, is then held already.
    for (number, locked) in [(3, ancestor.clone()), (4, "4/head".to_owned())] {
        let lock = namespace.join(format!("{locked}.lock"));
        std::fs::create_dir_all(lock.parent().expect("a directory")).expect("the ref's directory");
        std::fs::write(&lock, "").expect("another git's lock");
        let error = history::fetch_changes(&shallow, &[change(number)])
            .expect_err("a ref that cannot be written is a fault");
        assert!(error.to_string().contains("cannot lock ref"), "{error}");
        assert!(!kept(&locked), "{locked}");

        std::fs::remove_file(&lock).expect("the lock goes");
        let fetched = history::fetch_changes(&shallow, &[change(number)]).expect("it answers");
        let available = ChangeFetch::Available { head: tip.clone() };
        assert_eq!(outcomes(&fetched), vec![(number, available)]);
        assert!(kept(&locked), "{locked}");
        assert!(kept(&ancestor));
    }
    scratch.assert_home_untouched();
}

/// A shallow clone's record of its boundary names a commit the clone no longer holds, as
/// one pruned since: the change request is fetched whole all the same. A record git cannot
/// read is a fault.
#[test]
fn a_shallow_clone_naming_a_boundary_it_lacks_still_fetches_and_an_unreadable_one_is_an_error() {
    use history::ChangeFetch;
    let scratch = Scratch::new();
    let hosted = hosted(&scratch);
    let shallow = shallow_checkout(&scratch, &hosted);
    let record = shallow.join(".git/shallow");
    let mut boundary = std::fs::read_to_string(&record).expect("the boundary");
    boundary.push_str(&format!("{}\n", "a".repeat(40)));
    std::fs::write(&record, &boundary).expect("a boundary commit not held");
    let fetched = history::fetch_changes(&shallow, &[change(1)]).expect("the fetch answers");
    let head = hosted.first.clone();
    assert_eq!(
        outcomes(&fetched),
        vec![(1, ChangeFetch::Available { head })]
    );
    assert_eq!(
        std::fs::read_to_string(&record).expect("the boundary"),
        boundary
    );

    std::fs::write(&record, "no commit\n").expect("a record git cannot read");
    let error = history::fetch_changes(&shallow, &[change(1)]).expect_err("a corrupt boundary");
    assert!(error.to_string().contains("shallow"), "{error}");
    scratch.assert_home_untouched();
}

/// Another git fetches the rest of a shallow clone's history while its boundary is being
/// read, and takes the record of it away: a fault, and the same call then answers.
#[cfg(unix)]
#[test]
fn a_clone_unshallowed_while_its_boundary_is_read_is_an_error_and_then_answers() {
    use history::ChangeFetch;
    let scratch = Scratch::new();
    let hosted = hosted(&scratch);
    let shallow = shallow_checkout(&scratch, &hosted);
    let fired = before_the_first(
        &scratch,
        "rev-parse --git-path shallow",
        "\"$real\" fetch --quiet --unshallow",
    );
    let error = history::fetch_changes(&shallow, &[change(2)]).expect_err("no boundary to read");
    assert!(fired.exists(), "the clone was unshallowed midway");
    assert!(error.to_string().contains("cannot read"), "{error}");
    let fetched = history::fetch_changes(&shallow, &[change(2)]).expect("the fetch answers");
    let head = hosted.second.clone();
    assert_eq!(
        outcomes(&fetched),
        vec![(2, ChangeFetch::Available { head })]
    );
    scratch.assert_home_untouched();
}

/// The refs a fetch of change requests kept in `repo`, by name.
fn kept_refs(scratch: &Scratch, repo: &Path) -> Vec<String> {
    let format = "--format=%(refname)";
    scratch
        .git(
            repo,
            &["for-each-ref", format, "refs/onevcs/changes/*/head"],
        )
        .lines()
        .map(str::to_owned)
        .collect()
}

/// The host's refs for two change requests name a file's contents rather than a commit,
/// one of which the checkout already holds: a fault that keeps no ref for either, in a
/// full clone and a shallow one, and leaves the good change request beside them kept.
#[test]
fn a_change_request_whose_ref_on_the_host_names_no_commit_is_an_error_that_keeps_no_ref() {
    let scratch = Scratch::new();
    let hosted = hosted(&scratch);
    let shallow = shallow_checkout(&scratch, &hosted);
    // A clone made by path copies every object the host has, reachable or not.
    scratch.git(&hosted.checkout, &["prune", "--expire=now"]);
    let held = scratch.git(&hosted.host, &["rev-parse", "main:base.txt"]);
    let lacked = scratch.git(&hosted.host, &["rev-parse", "refs/pull/2/head:second.txt"]);
    scratch.git(&hosted.host, &["update-ref", "refs/pull/5/head", &held]);
    scratch.git(&hosted.host, &["update-ref", "refs/pull/6/head", &lacked]);
    for checkout in [&hosted.checkout, &shallow] {
        let has = |id: &str| {
            let read = scratch.git_output(checkout, &["cat-file", "-e", id]);
            read.status.success()
        };
        assert!(has(&held) && !has(&lacked), "{}", checkout.display());
        // Asked again once every object is held, which a shallow clone answers itself.
        for _ in 0..2 {
            let error = history::fetch_changes(checkout, &[change(5), change(6), change(1)])
                .expect_err("no commit");
            assert!(
                error.to_string().contains("refs/onevcs/changes/5/head"),
                "{error}"
            );
            assert_eq!(
                kept_refs(&scratch, checkout),
                ["refs/onevcs/changes/1/head"],
                "{}",
                checkout.display()
            );
        }
        for (number, head) in [(1, Some(hosted.first.clone())), (5, None), (6, None)] {
            assert_eq!(
                history::change_head(checkout, change(number)).expect("the read answers"),
                head
            );
        }
    }
    scratch.assert_home_untouched();
}

/// The host's ref names an annotated tag: the commit it tags is the head, whether the
/// tag is fetched or, asked again, already held.
#[test]
fn a_change_request_whose_ref_on_the_host_names_a_tag_answers_the_commit_it_tags() {
    let scratch = Scratch::new();
    let hosted = hosted(&scratch);
    let shallow = shallow_checkout(&scratch, &hosted);
    let host = hosted.host.to_str().expect("a UTF-8 path");
    let first = &hosted.first;
    scratch.git(
        &hosted.author,
        &["tag", "-a", "-m", "tagged", "t", &first.0],
    );
    let refspec = "refs/tags/t:refs/pull/7/head";
    scratch.git(&hosted.author, &["push", "--quiet", host, refspec]);
    for checkout in [&hosted.checkout, &shallow] {
        for _ in 0..2 {
            let fetched = history::fetch_changes(checkout, &[change(7)]).expect("it answers");
            let head = first.clone();
            assert_eq!(
                outcomes(&fetched),
                vec![(7, history::ChangeFetch::Available { head })]
            );
        }
        assert_eq!(
            history::change_head(checkout, change(7)).expect("the read answers"),
            Some(first.clone())
        );
    }
    scratch.assert_home_untouched();
}

/// A checkout holds a change request's commits but not their files, as a store pruned of
/// them does: the fetch brings the files, in a full clone and a shallow one.
#[test]
fn a_change_request_held_without_its_files_is_fetched_with_them() {
    let scratch = Scratch::new();
    let hosted = hosted(&scratch);
    let shallow = shallow_checkout(&scratch, &hosted);
    // A clone made by path copies every object the host has, reachable or not.
    scratch.git(&hosted.checkout, &["prune", "--expire=now"]);
    let first = &hosted.first;
    let range = format!("main..{}", first.0);
    let commits = scratch.git(&hosted.author, &["rev-list", &range]);
    for checkout in [&hosted.checkout, &shallow] {
        for id in commits.lines() {
            let loose = format!("objects/{}/{}", &id[..2], &id[2..]);
            let to = checkout.join(".git").join(&loose);
            std::fs::create_dir_all(to.parent().expect("a directory")).expect("its directory");
            std::fs::copy(hosted.author.join(".git").join(&loose), &to).expect("the commit alone");
        }
        assert!(history::commit(checkout, &first.0)
            .expect("the read answers")
            .is_some());
        let fetched = history::fetch_changes(checkout, &[change(1)]).expect("it answers");
        let head = first.clone();
        assert_eq!(
            outcomes(&fetched),
            vec![(1, history::ChangeFetch::Available { head })]
        );
        let snapshot = Snapshot::open(checkout, Some(first)).expect("its files are here");
        let read = std::fs::read_to_string(snapshot.path().join("first.txt"));
        assert_eq!(read.expect("the file"), "two\n");
        snapshot.close().expect("it closes");
    }
    scratch.assert_home_untouched();
}
