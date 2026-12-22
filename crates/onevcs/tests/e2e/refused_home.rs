//! `history::checkout_state` answers with a state root that refuses everything, and
//! never asks it anything.
//!
//! The promise is that the read reaches neither the registry nor anything else under
//! `ONEVCS_HOME`. A directory whose mode refuses access would not prove it: the
//! registry's loader reads an unreadable document as an empty registry, so a read that
//! consulted it would still answer, and nothing would say it had looked. So the state
//! root here is a FUSE mount of this suite's own, caching nothing, whose root is mode
//! `000` and which answers every request but its root's attributes `EACCES` — and
//! records every request it receives, the root's attributes included. Any path under
//! it the read resolved, opened, listed, created or merely stat'ed reaches the mount as
//! a request, so the journey fails on the first one made by its own process or one it
//! started; a desktop daemon probing the new mount is not the read.
//!
//! Linux only, and refused rather than skipped where it cannot mount, for the reasons
//! `refusing_fs` gives.

// llmlint: ignore-file[e2e_not_mocked] nothing under test is substituted: the read is
// the real `history::checkout_state` over a real git checkout made with real `git`.
// `Refusing` is not a stand-in for any layer the read uses; it is the state root the
// read promises never to reach, mounted through the real kernel FUSE driver, and its
// record of requests is the instrument. A real directory cannot be that instrument —
// the registry's loader reads an unreadable document as an empty registry, so a touch
// of an ordinary directory, even one refusing access by mode, would go unseen.

use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use fuser::{
    AccessFlags, BackgroundSession, Config, Errno, FileHandle, FileType, Filesystem, INodeNo,
    MountOption, OpenFlags, ReplyAttr, ReplyDirectory, ReplyEmpty, ReplyEntry, ReplyOpen,
    ReplyStatfs, Request,
};
use onevcs::history::{self, HeadRef};

use crate::refusing_fs::{assert_mountable, entry};

/// Nothing is cached, so every request the read makes reaches this filesystem.
const NO_CACHE_TTL: Duration = Duration::from_secs(0);

/// Every request the mount received, in order, spelled for a failure message.
type Asked = Arc<Mutex<Vec<String>>>;

/// A state root that refuses every access and remembers each one.
struct Refusing {
    asked: Asked,
    /// This journey's own process id.
    journey: u32,
}

impl Refusing {
    /// Record a request made by this journey's process or anything it started. A
    /// desktop's own daemons probe every new mount (`gvfsd-trash` among them), and what
    /// they ask is theirs, not the read's.
    fn asked(&self, req: &Request, request: String) {
        if started_here(req.pid(), self.journey) {
            self.asked
                .lock()
                .expect("the record")
                .push(format!("{request} by {}", req.pid()));
        }
    }
}

/// Whether the thread `pid` belongs to `journey` or to a process descended from it,
/// read off `/proc`. One that is already gone cannot be ruled out, so it counts.
fn started_here(pid: u32, journey: u32) -> bool {
    let field = |status: &str, name: &str| -> Option<u32> {
        status
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .and_then(|value| value.trim().parse().ok())
    };
    let mut at = pid;
    loop {
        let Ok(status) = std::fs::read_to_string(format!("/proc/{at}/status")) else {
            return true;
        };
        let (Some(tgid), Some(parent)) = (field(&status, "Tgid:"), field(&status, "PPid:")) else {
            return true;
        };
        if tgid == journey {
            return true;
        }
        if parent <= 1 {
            return false;
        }
        at = parent;
    }
}

impl Filesystem for Refusing {
    fn lookup(&self, req: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEntry) {
        self.asked(req, format!("lookup {name:?} in {parent:?}"));
        reply.error(Errno::EACCES);
    }

    // The root's attributes are answered, as the kernel needs them to keep the mount;
    // asking for them is still recorded, since a stat of the state root is a touch of it.
    fn getattr(&self, req: &Request, ino: INodeNo, _fh: Option<FileHandle>, reply: ReplyAttr) {
        self.asked(req, format!("getattr {ino:?}"));
        if ino == INodeNo::ROOT {
            reply.attr(
                &NO_CACHE_TTL,
                &entry(INodeNo::ROOT, SystemTime::now(), FileType::Directory, 0o000),
            );
        } else {
            reply.error(Errno::EACCES);
        }
    }

    fn open(&self, req: &Request, ino: INodeNo, _flags: OpenFlags, reply: ReplyOpen) {
        self.asked(req, format!("open {ino:?}"));
        reply.error(Errno::EACCES);
    }

    fn opendir(&self, req: &Request, ino: INodeNo, _flags: OpenFlags, reply: ReplyOpen) {
        self.asked(req, format!("opendir {ino:?}"));
        reply.error(Errno::EACCES);
    }

    fn readdir(
        &self,
        req: &Request,
        ino: INodeNo,
        _fh: FileHandle,
        _offset: u64,
        reply: ReplyDirectory,
    ) {
        self.asked(req, format!("readdir {ino:?}"));
        reply.error(Errno::EACCES);
    }

    fn access(&self, req: &Request, ino: INodeNo, _mask: AccessFlags, reply: ReplyEmpty) {
        self.asked(req, format!("access {ino:?}"));
        reply.error(Errno::EACCES);
    }

    fn statfs(&self, req: &Request, ino: INodeNo, reply: ReplyStatfs) {
        self.asked(req, format!("statfs {ino:?}"));
        reply.error(Errno::EACCES);
    }
}

/// Mount the refusing state root at `root`, an empty directory.
fn mount(root: &Path, asked: &Asked) -> BackgroundSession {
    assert_mountable();
    let mut options = Config::default();
    options.mount_options = vec![MountOption::FSName("onevcs-refuses-home".to_owned())];
    fuser::spawn_mount(
        Refusing {
            asked: Arc::clone(asked),
            journey: std::process::id(),
        },
        root,
        &options,
    )
    .unwrap_or_else(|e| panic!("the refusing state root mounts at {}: {e}", root.display()))
}

fn git(cwd: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args([
            "-c",
            "user.name=Refused Home",
            "-c",
            "user.email=journey@example.invalid",
            "-c",
            "commit.gpgSign=false",
        ])
        .args(args)
        .current_dir(cwd)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .expect("git runs");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn a_checkouts_state_is_answered_without_touching_a_state_root_that_refuses_everything() {
    let scratch = tempfile::tempdir().expect("a scratch directory");
    let repo = scratch.path().join("checkout");
    std::fs::create_dir(&repo).expect("a checkout directory");
    git(&repo, &["init", "--quiet", "--initial-branch=main"]);
    std::fs::write(repo.join("tracked.txt"), "tracked\n").expect("a file");
    git(&repo, &["add", "tracked.txt"]);
    git(&repo, &["commit", "--quiet", "-m", "seed"]);
    git(&repo, &["checkout", "--quiet", "-b", "feature/refused"]);
    git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/acme-corp/widget.git",
        ],
    );
    std::fs::write(repo.join("tracked.txt"), "modified\n").expect("a modification");

    let home = scratch.path().join("onevcs-home");
    std::fs::create_dir(&home).expect("a mount point");
    let asked = Asked::default();
    let mounted = mount(&home, &asked);
    // Each test runs in its own process under nextest, so this is the test's alone.
    std::env::set_var("ONEVCS_HOME", &home);
    // The premise, checked: the mount is in place and refuses an ordinary read of the
    // registry, so a read that consulted it could not have done so unseen.
    assert!(std::fs::read(home.join("registry.json")).is_err());
    asked.lock().expect("the record").clear();

    let state = history::checkout_state(&repo);
    let touched = std::mem::take(&mut *asked.lock().expect("the record"));
    mounted
        .umount_and_join()
        .expect("the refusing state root unmounts");

    let state = state.expect("the read answers with a state root that refuses everything");
    assert_eq!(
        state.identity.as_deref(),
        Some("github.com/acme-corp/widget")
    );
    assert_eq!(
        state.head_ref,
        HeadRef::Branch("feature/refused".to_owned())
    );
    assert!(!state.clean, "a modified file is uncommitted work");
    let head = history::commit(&repo, "HEAD")
        .expect("the head reads")
        .expect("the head is a commit");
    assert_eq!(state.head, head.id);
    assert!(
        touched.is_empty(),
        "the read asked the state root at ONEVCS_HOME: {touched:?}"
    );
}
