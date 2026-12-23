//! What the journeys about nested repositories build in a session's worktree, and how
//! they read back that a refused staging left it exactly as it was.
//!
//! Shared by `preserve.rs`, `sealed.rs` and `pool.rs`, because preserving a session's
//! work, committing a sealed one and returning a slot all meet the same thing: a
//! repository of its own sitting untracked inside the worktree. Everything here is
//! real git in a real worktree.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::world::World;

/// An untracked repository of its own at `path` inside `worktree`, holding one commit
/// — what a worker's `git clone` into its tree leaves. Answers the commit it is at.
pub fn nested_repository(world: &World, worktree: &Path, path: &str) -> String {
    let at = worktree.join(path);
    std::fs::create_dir_all(&at).expect("a directory for the nested repository");
    world.git(&at, &["init", "-q"]);
    world.commit_file(
        &at,
        "lib.txt",
        "nested\n",
        "feat: the nested repository's own",
    );
    world.git(&at, &["rev-parse", "HEAD"]).trim().to_owned()
}

/// Write `.gitmodules` into the worktree, untracked, as a worker declaring a
/// submodule by hand writes it.
pub fn declare(worktree: &Path, body: &str) {
    std::fs::write(worktree.join(".gitmodules"), body).expect("a .gitmodules file");
}

/// The files [`half_staged_work`] writes, which a refused staging must leave as they
/// were.
pub const WORK_FILES: [&str; 4] = ["README.md", "staged.txt", "intended.txt", "unstaged.txt"];

/// Work whose staged and unstaged halves differ: a new file staged, a tracked file
/// staged and then edited again, a new file only intended to be added (`git add -N`),
/// and a new file nobody staged.
pub fn half_staged_work(world: &World, worktree: &Path) {
    std::fs::write(worktree.join("staged.txt"), "staged\n").expect("a staged file");
    std::fs::write(worktree.join("README.md"), "staged edit\n").expect("a staged edit");
    world.git(worktree, &["add", "staged.txt", "README.md"]);
    std::fs::write(worktree.join("README.md"), "staged edit\nthen more\n")
        .expect("an unstaged edit over the staged one");
    std::fs::write(worktree.join("intended.txt"), "intended\n").expect("an intended file");
    world.git(worktree, &["add", "-N", "intended.txt"]);
    std::fs::write(worktree.join("unstaged.txt"), "not staged\n").expect("an untracked file");
}

/// Everything a refused staging must not move: the commit, the index file byte for
/// byte (stat data and intent-to-add entries included) and entry by entry, both halves
/// of the diff, the status, and each named file's bytes.
#[derive(Debug, PartialEq, Eq)]
pub struct Standing {
    head: String,
    index_bytes: Option<Vec<u8>>,
    index: String,
    staged: String,
    unstaged: String,
    status: String,
    files: BTreeMap<String, Option<Vec<u8>>>,
}

/// Where git keeps a worktree's index.
pub fn index_file(world: &World, worktree: &Path) -> PathBuf {
    worktree.join(world.git(worktree, &["rev-parse", "--git-path", "index"]))
}

/// Read a worktree's [`Standing`], with the bytes of `files`.
///
/// Every read here runs without git's optional locks, so none of them refreshes the
/// index it is reading.
pub fn standing(world: &World, worktree: &Path, files: &[&str]) -> Standing {
    let read = |args: &[&str]| world.git_env(worktree, &[("GIT_OPTIONAL_LOCKS", "0")], args);
    Standing {
        head: read(&["rev-parse", "HEAD"]),
        index_bytes: std::fs::read(index_file(world, worktree)).ok(),
        index: read(&["ls-files", "--stage"]),
        staged: read(&["diff", "--cached"]),
        unstaged: read(&["diff"]),
        status: read(&["status", "--porcelain"]),
        files: files
            .iter()
            .map(|file| ((*file).to_owned(), std::fs::read(worktree.join(file)).ok()))
            .collect(),
    }
}

/// The mode and object a branch's tree records at `path`, as `ls-tree` prints them.
pub fn entry_at(world: &World, repo: &Path, branch: &str, path: &str) -> String {
    world.git(repo, &["ls-tree", branch, "--", path])
}

/// The `.gitmodules` [`committed_submodule`] declares `vendor/lib` with, URL and all.
pub const DECLARED: &str =
    "[submodule \"lib\"]\n\tpath = vendor/lib\n\turl = https://example.invalid/lib.git\n";

/// The ways a worker's edit can take an already committed submodule's declaration
/// away while its gitlink stays exactly where `HEAD` has it: the whole file, its URL,
/// or the URL's value.
pub const UNDECLARINGS: [(&str, Option<&str>); 3] = [
    ("the .gitmodules file removed", None),
    (
        "the URL removed",
        Some("[submodule \"lib\"]\n\tpath = vendor/lib\n"),
    ),
    (
        "the URL emptied",
        Some("[submodule \"lib\"]\n\tpath = vendor/lib\n\turl =\n"),
    ),
];

/// Commit a submodule at `vendor/lib` that [`DECLARED`] declares, as the branch's
/// own work, and answer the commit its gitlink records.
pub fn committed_submodule(world: &World, worktree: &Path) -> String {
    let commit = nested_repository(world, worktree, "vendor/lib");
    declare(worktree, DECLARED);
    world.git(worktree, &["add", ".gitmodules", "vendor/lib"]);
    world.git(worktree, &["commit", "-q", "-m", "feat: vendor a library"]);
    commit
}

/// Take the submodule's declaration away as `undeclaring` says, leaving its gitlink
/// untouched.
pub fn undeclare(worktree: &Path, undeclaring: Option<&str>) {
    match undeclaring {
        None => std::fs::remove_file(worktree.join(".gitmodules")).expect("the file removed"),
        Some(body) => declare(worktree, body),
    }
}
