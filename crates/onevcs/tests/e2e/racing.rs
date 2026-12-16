//! A worker committing to its branch at the worst moment: after every screen a verb ran,
//! as the verb's own `git push` starts.
//!
//! The defect this arranges is a verb that read a branch's tip, held it to the public
//! boundary, and then pushed the branch **by name** — so whatever the branch pointed at
//! when git resolved the refspec reached the origin, screened or not. Waiting for that
//! window is hopeless; it is a few milliseconds wide. So the one program substituted is
//! `git`, with itself: a shim on the binary's `PATH` that, the first time it is asked to
//! `push`, commits one more file onto the branch in the repository it was run in and
//! then runs the real `git push` with the arguments it was given. Every other git
//! command, and the push itself, is the real git.

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::world::World;

/// The shim, and what it was armed with.
pub struct RacingCommit {
    bin: PathBuf,
    armed: PathBuf,
    record: PathBuf,
    branch: String,
    path: String,
    contents: String,
    real: PathBuf,
}

impl RacingCommit {
    /// A shim that, at the first `git push`, commits `contents` at `path` onto
    /// `branch` — in the worktree's own index where the branch is checked out there,
    /// and by plumbing where it is not, so either way the branch is all that moves.
    pub fn new(world: &World, branch: &str, path: &str, contents: &str) -> Self {
        let bin = world.path(format!("racing-bin-{}", branch.replace('/', "-")));
        std::fs::create_dir_all(&bin).expect("the shim's directory");
        let real = which_git();
        let shim = bin.join("git");
        std::fs::write(
            &shim,
            r#"#!/bin/sh
# Only the push: the first word after any `-c name=value` or `-C dir`.
verb=""
skip=0
for argument in "$@"; do
  if [ "$skip" = 1 ]; then skip=0; continue; fi
  case "$argument" in
    -c|-C) skip=1 ;;
    -*) ;;
    *) verb="$argument"; break ;;
  esac
done
if [ "$verb" = push ] && [ -f "$RACE_ARMED" ]; then
  rm -f "$RACE_ARMED"
  g() { "$REAL_GIT" -c user.name=racer -c user.email=racer@example.com "$@"; }
  if [ "$(g symbolic-ref -q HEAD)" = "refs/heads/$RACE_BRANCH" ]; then
    mkdir -p "$(dirname "$RACE_PATH")"
    printf '%s' "$RACE_CONTENTS" >"$RACE_PATH"
    g add -- "$RACE_PATH"
    g commit -q --no-verify -m "docs: committed while the push was starting"
  else
    parent="$(g rev-parse "refs/heads/$RACE_BRANCH")"
    blob="$(printf '%s' "$RACE_CONTENTS" | g hash-object -w --stdin)"
    index="$(g rev-parse --git-dir)/racing-index.$$"
    GIT_INDEX_FILE="$index" g read-tree "$parent"
    GIT_INDEX_FILE="$index" g update-index --add --cacheinfo "100644,$blob,$RACE_PATH"
    tree="$(GIT_INDEX_FILE="$index" g write-tree)"
    rm -f "$index"
    commit="$(g commit-tree "$tree" -p "$parent" -m "docs: committed while the push was starting")"
    g update-ref "refs/heads/$RACE_BRANCH" "$commit" "$parent"
  fi
  g rev-parse "refs/heads/$RACE_BRANCH" >"$RACE_RECORD"
fi
exec "$REAL_GIT" "$@"
"#,
        )
        .expect("the shim");
        std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755))
            .expect("the shim is executable");
        let armed = bin.join("armed");
        std::fs::write(&armed, "").expect("armed");
        Self {
            record: bin.join("raced"),
            bin,
            armed,
            branch: branch.to_owned(),
            path: path.to_owned(),
            contents: contents.to_owned(),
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
            .env("RACE_ARMED", &self.armed)
            .env("RACE_RECORD", &self.record)
            .env("RACE_BRANCH", &self.branch)
            .env("RACE_PATH", &self.path)
            .env("RACE_CONTENTS", &self.contents);
    }

    /// The commit the shim made, once it has — the branch's tip the moment the push
    /// started, which nothing screened.
    pub fn raced(&self) -> String {
        assert!(
            !self.armed.exists(),
            "the shim never saw a push, so nothing raced"
        );
        std::fs::read_to_string(&self.record)
            .expect("the shim recorded the commit it made")
            .trim()
            .to_owned()
    }
}

/// Whether `object` is anywhere in the bare repository `origin`.
pub fn origin_has(world: &World, origin: &Path, object: &str) -> bool {
    world
        .git_raw(origin, &["cat-file", "-e", &format!("{object}^{{commit}}")])
        .status
        .success()
}

fn which_git() -> PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|directory| directory.join("git"))
        .find(|candidate| candidate.is_file())
        .expect("git is on PATH")
}
