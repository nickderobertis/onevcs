//! A plain reopen's `change-reopened`, read by every release this project pins that can
//! read a kind added after it, and never taken for a reopen that restored a base.
//!
//! A change request whose head and base both exist reopens without writing either
//! branch, and records `change-reopened` with `restored_base` and `at` as `null` — where
//! a reopen that restored a base names it and the commit. The released builds that know
//! the kind read `restored_base` as a string to decide whether a later retarget may
//! delete the old base, so the form a plain reopen writes is held here to what they read:
//!
//! - **0.77.1**, the latest release and one that knows the kind, reads the event as an
//!   envelope of that kind, payload and all.
//! - **0.32.2** and **0.40.1**, from before the kind, read past it on both of their
//!   readers, exactly as `tests/unknown_kind.rs` holds them to for any later kind.
//! - **0.13.0** is asked nothing here: its `EventKind` is closed, so no form of a
//!   `change-reopened` — a restoring reopen's included — is a line it can read
//!   (`compat/AGENTS.md`).
//!
//! The reopen is this build's own operation, over a real registered checkout and a real
//! bare origin, with this build's test host (`onevcs-testing`) answering as the host; a
//! later retarget of the same change request with `remove_restored_base` — 0.77.1's own,
//! through the test host published beside it over the same host document, and this
//! build's — is refused and deletes nothing.

// llmlint: ignore-file[e2e_not_mocked] the remote host's decisioning — which change
// requests exist and whether one is closed — is the one boundary an offline check cannot
// drive; `onevcs-testing` is the host this repository publishes for exactly that. The
// origin is a real bare repository and every branch question is asked of it through git.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use onevcs_current::{ChangeSpec, Hosting, Providers, ReopenRequest, RetargetRequest};
use onevcs_testing::FileHost;
use serde_json::{json, Value};

const SLUG: &str = "acme-corp/project";
const IDENTITY: &str = "github.com/acme-corp/project";
const KIND: &str = "change-reopened";

/// A scratch host: its own home and state root, removed when the journey ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "oc-reopened-{}-{:x}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("a clock after the epoch")
                .subsec_nanos()
        ));
        std::fs::create_dir_all(&root).expect("a scratch directory");
        // Plain, never verbatim: Windows' `canonicalize` answers `\\?\C:\...`, and git
        // cannot read its configuration under a `HOME` spelled that way ("unknown error
        // occurred while reading the configuration files").
        let root = plain_path(root.canonicalize().expect("a canonical scratch root"));
        std::fs::write(
            root.join(".gitconfig"),
            "[user]\n\tname = Compat\n\temail = compat@example.invalid\n[init]\n\t\
             defaultBranch = main\n[commit]\n\tgpgsign = false\n[maintenance]\n\tauto = false\n",
        )
        .expect("a git configuration");
        // Every build resolves the state root and git's configuration from the process
        // environment, which is why this binary runs one journey per process.
        std::env::set_var("HOME", &root);
        std::env::set_var("USERPROFILE", &root);
        std::env::set_var("ONEVCS_HOME", root.join(".onevcs"));
        std::env::set_var("ONEVCS_LOCK_TIMEOUT_SECONDS", "60");
        Scratch(root)
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.0.join(relative)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `path` without Windows' verbatim `\\?\` prefix, which git and a `HOME` cannot take.
fn plain_path(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|p| p.strip_prefix(r"\\?\")) {
        Some(plain) => PathBuf::from(plain),
        None => path,
    }
}

fn git(cwd: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("git runs");
    assert!(
        output.status.success(),
        "git {} failed in {}: {}",
        args.join(" "),
        cwd.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn commit(worktree: &Path, file: &str) {
    std::fs::write(worktree.join(file), format!("{file}\n")).expect("a file to commit");
    git(worktree, &["add", "-A"]);
    git(
        worktree,
        &["commit", "-q", "-m", &format!("feat: write {file}")],
    );
}

/// Every stream on this host, by token, as the lines its writers left.
fn streams(scratch: &Scratch) -> BTreeMap<String, Vec<String>> {
    std::fs::read_dir(scratch.path(".onevcs/streams"))
        .expect("the streams directory")
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let token = name.strip_suffix(".ndjson")?.to_owned();
            let text = std::fs::read_to_string(entry.path()).expect("a stream reads");
            Some((token, text.lines().map(str::to_owned).collect()))
        })
        .collect()
}

/// Every branch the origin holds, and its tip.
fn origin_refs(origin: &Path) -> String {
    git(
        origin,
        &[
            "for-each-ref",
            "--format=%(refname) %(objectname)",
            "refs/heads",
        ],
    )
}

#[test]
fn a_plain_reopens_event_is_read_by_the_releases_and_never_taken_for_a_restored_base() {
    let scratch = Scratch::new();
    let origin = scratch.path("project.git");
    let seed = scratch.path("seed");
    std::fs::create_dir_all(&seed).expect("a seed");
    git(&seed, &["init", "-q", "-b", "main"]);
    commit(&seed, "README.md");
    git(
        &scratch.0,
        &["init", "-q", "--bare", &origin.to_string_lossy()],
    );
    git(&seed, &["push", "-q", &origin.to_string_lossy(), "main"]);
    // The change request's head, and a second branch a retarget could move it onto.
    git(&seed, &["checkout", "-q", "-b", "feature/x"]);
    commit(&seed, "x.txt");
    git(
        &seed,
        &["push", "-q", &origin.to_string_lossy(), "feature/x"],
    );
    git(
        &seed,
        &[
            "push",
            "-q",
            &origin.to_string_lossy(),
            "main:refs/heads/release",
        ],
    );
    let checkout = scratch.path("project");
    git(
        &scratch.0,
        &[
            "clone",
            "-q",
            &origin.to_string_lossy(),
            &checkout.to_string_lossy(),
        ],
    );
    let hosted =
        onevcs_current::Url::parse(&format!("https://{IDENTITY}.git")).expect("an origin URL");
    onevcs_current::register_checkout(&checkout, Some(&hosted)).expect("this build registers it");

    // A draft on the host, closed unmerged — as deleting its head closes one — with its
    // head back on the origin and its base never gone.
    let host = FileHost::create(scratch.path("host.json")).expect("a host document");
    let opened = host
        .for_repo(SLUG)
        .expect("the host answers for the repository")
        .open_change(ChangeSpec {
            head: "feature/x".to_owned(),
            base: "main".to_owned(),
            title: "feat: write x.txt".to_owned(),
            body: None,
            draft: None,
            draft_awaiting_checks: true,
        })
        .expect("a draft opens");
    host.close_unmerged(&opened.id).expect("and is closed");
    let refs = origin_refs(&origin);
    let providers = Providers {
        vcs: Providers::real().vcs,
        hosting: &host,
    };

    let reopened = onevcs_current::reopen_change(
        &providers,
        &ReopenRequest {
            repo: IDENTITY.to_owned(),
            change: opened.url.clone(),
            restore_base_at: None,
        },
    )
    .expect("this build reopens it over its base");
    assert_eq!(reopened.restored_base, None);
    assert_eq!(origin_refs(&origin), refs, "neither branch was written");

    let streams = streams(&scratch);
    let (token, lines) = streams
        .iter()
        .find(|(_, lines)| lines.iter().any(|line| line.contains(KIND)))
        .expect("a stream carrying the reopen");
    let written: Vec<Value> = lines
        .iter()
        .map(|line| serde_json::from_str(line).expect("a JSON line"))
        .collect();
    let event = written
        .iter()
        .find(|envelope| envelope["kind"] == KIND)
        .expect("the reopen's event");
    assert_eq!(
        event["payload"],
        json!({"change_url": opened.url.as_str(), "restored_base": null, "at": null}),
        "a plain reopen records no restored base"
    );

    // 0.77.1 knows the kind, and reads the event whole.
    {
        use onevcs_reopen_era as era;
        let session = era::SessionToken(token.clone());
        let read = era::EventStream::open(&session)
            .and_then(|mut stream| stream.read())
            .unwrap_or_else(|e| panic!("0.77.1 reads {token}: {e}"));
        let read: Vec<Value> = read
            .iter()
            .map(|envelope| serde_json::to_value(envelope).expect("an envelope serializes"))
            .collect();
        assert_eq!(
            read, written,
            "0.77.1 reads every event, the reopen included"
        );
    }

    // 0.32.2 and 0.40.1 have no word for the kind, and read past it on both readers,
    // handing back exactly the events whose kinds they know.
    macro_rules! reads_past {
        ($release:ident, $name:literal) => {{
            use $release as release;
            assert!(
                serde_json::from_value::<release::EventKind>(json!(KIND)).is_err(),
                "the premise: {} has no word for {KIND}",
                $name
            );
            let known: Vec<&Value> = written
                .iter()
                .filter(|e| serde_json::from_value::<release::EventKind>(e["kind"].clone()).is_ok())
                .collect();
            let session = release::SessionToken(token.clone());
            let as_lines = release::EventLines::open(&session, None)
                .and_then(|mut lines| lines.read())
                .unwrap_or_else(|e| panic!("{} reads {token} as lines: {e}", $name));
            assert_eq!(
                as_lines.iter().map(|line| &line.text).collect::<Vec<_>>(),
                lines.iter().collect::<Vec<_>>(),
                "{} keeps every line, as this build wrote it",
                $name
            );
            let values = release::EventStream::open(&session)
                .and_then(|mut stream| stream.read())
                .unwrap_or_else(|e| panic!("{} reads {token} as values: {e}", $name));
            let values: Vec<Value> = values
                .iter()
                .map(|envelope| serde_json::to_value(envelope).expect("an envelope serializes"))
                .collect();
            assert_eq!(
                values.iter().collect::<Vec<_>>(),
                known,
                "{} hands back every event it knows, and passes over the reopen",
                $name
            );
        }};
    }
    reads_past!(onevcs, "0.32.2");
    reads_past!(onevcs_previous, "0.40.1");

    // A later retarget of the same change request removes no base — asked of 0.77.1's
    // own retarget, over the same host document, and of this build's: a plain reopen
    // restored none.
    {
        use onevcs_reopen_era as era;
        let host = onevcs_testing_reopen_era::FileHost::create(scratch.path("host.json"))
            .expect("0.77.1's test host attaches to the same document");
        let providers = era::Providers {
            vcs: era::Providers::real().vcs,
            hosting: &host,
        };
        let refused = era::retarget_change(
            &providers,
            &era::RetargetRequest {
                repo: IDENTITY.to_owned(),
                change: era::Url::parse(opened.url.as_str()).expect("the change's URL"),
                base: "release".to_owned(),
                body: None,
                remove_restored_base: true,
            },
        )
        .expect_err("0.77.1 takes a plain reopen for one that restored no base");
        assert!(
            refused
                .to_string()
                .contains("\"main\" is not a base `onevcs change reopen` restored"),
            "{refused}"
        );
    }
    let refused = onevcs_current::retarget_change(
        &providers,
        &RetargetRequest {
            repo: IDENTITY.to_owned(),
            change: opened.url.clone(),
            base: "release".to_owned(),
            body: None,
            remove_restored_base: true,
        },
    )
    .expect_err("a base a plain reopen left in place is not one to remove");
    assert!(
        refused
            .to_string()
            .contains("\"main\" is not a base `onevcs change reopen` restored"),
        "{refused}"
    );
    assert_eq!(origin_refs(&origin), refs, "no base was removed");
}
