//! A worker committing to its branch at the worst moment: after every screen a verb ran,
//! as the verb's own `git push` starts — or at whichever later git command a journey
//! names, where what reads the branch after its screen is not a push.
//!
//! The defect this arranges is a verb that read a branch's tip, held it to the public
//! boundary, and then pushed the branch **by name** — so whatever the branch pointed at
//! when git resolved the refspec reached the origin, screened or not. Waiting for that
//! window is hopeless; it is a few milliseconds wide. So the one program substituted is
//! `git`, with itself: a shim on the binary's `PATH` that, the first time it is asked to
//! `push` (or the n-th time it is asked for the verb a journey names), commits one more
//! file onto the branch in the repository it was run in, runs whatever else the journey
//! said happens at that moment, and then runs the real git command with the arguments
//! it was given. Every other git command, and that one itself, is the real git.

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
    verb: String,
    nth: usize,
    message: String,
    also: Option<PathBuf>,
}

impl RacingCommit {
    /// A shim that, at the first `git push` unless [`at`](Self::at) names another
    /// moment, commits `contents` at `path` onto
    /// `branch` — through the index of the worktree it is checked out in, as its worker
    /// would, and by plumbing where no worktree has it, so either way the branch is all that moves.
    pub fn new(world: &World, branch: &str, path: &str, contents: &str) -> Self {
        let bin = world.path(format!("racing-bin-{}", branch.replace('/', "-")));
        std::fs::create_dir_all(&bin).expect("the shim's directory");
        let real = which_git();
        let shim = bin.join("git");
        std::fs::write(
            &shim,
            r#"#!/bin/sh
# The verb: the first word after any `-c name=value` or `-C dir`.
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
if [ "$verb" = "$RACE_VERB" ] && [ -f "$RACE_ARMED" ]; then
  seen=$(( $(cat "$RACE_SEEN" 2>/dev/null || printf 0) + 1 ))
  printf '%s\n' "$seen" >"$RACE_SEEN"
fi
if [ "$verb" = "$RACE_VERB" ] && [ -f "$RACE_ARMED" ] && [ "$seen" -ge "$RACE_NTH" ]; then
  rm -f "$RACE_ARMED"
  g() { "$REAL_GIT" -c user.name=racer -c user.email=racer@example.com "$@"; }
  # The worktree the branch is checked out in, this one or another of the repository's.
  where="$(g worktree list --porcelain | awk -v b="branch refs/heads/$RACE_BRANCH" \
    '/^worktree /{w=substr($0,10)} $0==b{print w}')"
  if [ -n "$where" ]; then
    (
      cd "$where"
      mkdir -p "$(dirname "$RACE_PATH")"
      printf '%s' "$RACE_CONTENTS" >"$RACE_PATH"
      g add -- "$RACE_PATH"
      g commit -q --no-verify -m "$RACE_MESSAGE"
    )
  else
    parent="$(g rev-parse "refs/heads/$RACE_BRANCH")"
    blob="$(printf '%s' "$RACE_CONTENTS" | g hash-object -w --stdin)"
    index="$(g rev-parse --git-dir)/racing-index.$$"
    GIT_INDEX_FILE="$index" g read-tree "$parent"
    GIT_INDEX_FILE="$index" g update-index --add --cacheinfo "100644,$blob,$RACE_PATH"
    tree="$(GIT_INDEX_FILE="$index" g write-tree)"
    rm -f "$index"
    commit="$(g commit-tree "$tree" -p "$parent" -m "$RACE_MESSAGE")"
    g update-ref "refs/heads/$RACE_BRANCH" "$commit" "$parent"
  fi
  g rev-parse "refs/heads/$RACE_BRANCH" >"$RACE_RECORD"
  [ -z "$RACE_ALSO" ] || bash "$RACE_ALSO" >/dev/null 2>&1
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
            verb: "push".to_owned(),
            nth: 1,
            message: "docs: committed while the push was starting".to_owned(),
            also: None,
        }
    }

    /// Race at the `nth` time the verb is `verb` rather than at the first push.
    pub fn at(mut self, verb: &str, nth: usize) -> Self {
        verb.clone_into(&mut self.verb);
        self.nth = nth;
        self
    }

    /// The raced commit's whole message.
    pub fn message(mut self, message: &str) -> Self {
        message.clone_into(&mut self.message);
        self
    }

    /// `script`, run under `bash` right after the raced commit and before the real git
    /// command, as something else that happens at the same moment.
    pub fn also(mut self, script: &str) -> Self {
        let path = self.bin.join("also.sh");
        std::fs::write(&path, script).expect("the script");
        self.also = Some(path);
        self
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
            .env("RACE_CONTENTS", &self.contents)
            .env("RACE_VERB", &self.verb)
            .env("RACE_NTH", self.nth.to_string())
            .env("RACE_SEEN", self.bin.join("seen"))
            .env("RACE_MESSAGE", &self.message)
            .env(
                "RACE_ALSO",
                self.also.as_deref().unwrap_or_else(|| Path::new("")),
            );
    }

    /// The commit the shim made, once it has — the branch's tip the moment the push
    /// started, which nothing screened.
    pub fn raced(&self) -> String {
        assert!(
            !self.armed.exists(),
            "the shim never reached its moment, so nothing raced"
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
