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

/// Where a staging keeps its copy of the index beside it until the staging is decided.
///
/// Unix only, like the journeys that put something in its way.
#[cfg(unix)]
pub fn index_backup(world: &World, worktree: &Path) -> PathBuf {
    let index = index_file(world, worktree);
    let mut name = index.file_name().expect("the index's name").to_owned();
    name.push(".onevcs-before-staging");
    index.with_file_name(name)
}

/// A `git` on the binary's `PATH` that, the first time it is asked for a command ending in `args`,
/// runs `script` under `sh` in the directory it was run in — with `INDEX` and `BACKUP`
/// set to the worktree's index and its staging copy — and then runs the real git with
/// those arguments. A script that fails is that command failing, with what it wrote to
/// stderr, as a git refusing it would. Every other command, and that one itself, is the real git.
///
/// It is how a journey makes the filesystem refuse at one named moment of a staging,
/// which no wait could arrange.
#[cfg(unix)]
pub struct AtGit {
    bin: PathBuf,
    armed: PathBuf,
    args: String,
    real: PathBuf,
}

#[cfg(unix)]
impl AtGit {
    /// Arm `script` for the first `git <args>`.
    pub fn new(world: &World, args: &str, script: &str) -> Self {
        use std::os::unix::fs::PermissionsExt;

        let bin = world.path("at-git-bin");
        std::fs::create_dir_all(&bin).expect("the shim's directory");
        std::fs::write(bin.join("moment.sh"), script).expect("the moment's script");
        let shim = bin.join("git");
        std::fs::write(
            &shim,
            r#"#!/bin/sh
case " $*" in *" $AT_GIT_ARGS") asked=1 ;; *) asked=0 ;; esac
if [ "$asked" = 1 ] && [ -f "$AT_GIT_ARMED" ]; then
  rm -f "$AT_GIT_ARMED"
  INDEX="$("$REAL_GIT" rev-parse --path-format=absolute --git-path index)"
  BACKUP="$INDEX.onevcs-before-staging"
  export INDEX BACKUP
  sh "$AT_GIT_SCRIPT" >/dev/null || exit $?
fi
exec "$REAL_GIT" "$@"
"#,
        )
        .expect("the shim");
        std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755))
            .expect("the shim is executable");
        let armed = bin.join("armed");
        std::fs::write(&armed, "").expect("armed");
        let real = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .map(|directory| directory.join("git"))
            .find(|candidate| candidate.is_file())
            .expect("git is on PATH");
        Self {
            bin,
            armed,
            args: args.to_owned(),
            real,
        }
    }

    /// `command`, with the shim ahead of the real `git` on its `PATH`.
    pub fn around(&self, command: &mut assert_cmd::Command) {
        let mut paths = vec![self.bin.clone()];
        paths.extend(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        ));
        command
            .env("PATH", std::env::join_paths(paths).expect("a PATH"))
            .env("REAL_GIT", &self.real)
            .env("AT_GIT_ARGS", &self.args)
            .env("AT_GIT_ARMED", &self.armed)
            .env("AT_GIT_SCRIPT", self.bin.join("moment.sh"));
    }

    /// Whether the moment came, so a journey's premise is proved built.
    pub fn reached(&self) -> bool {
        !self.armed.exists()
    }
}
