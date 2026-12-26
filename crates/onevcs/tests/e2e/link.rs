//! `onevcs::file_link`, driven over real git, a real bare origin standing for the
//! GitHub origin, and real onevcs sessions; then `onevcs link` and `onevcs::web_link`,
//! which answer from recorded facts with none of those there.
//!
//! `file_link`'s journeys are in process, like `history` and `library`, because the surface under test is a
//! library one: there is no command for it, since nothing but a linking consumer (the
//! engine, at dispatch) asks it. The GitHub origin is stood in for the way every other
//! journey stands one in — a real bare repository the checkout is cloned from and
//! pushes to, registered with `--origin https://github.com/acme-corp/hosted.git` — so
//! what the origin carries is decided by real pushes. The substituted `gh` records every
//! call it is asked for, and each journey ends holding that it was asked for none.

use std::path::{Path, PathBuf};

use onevcs::{file_link, web_link, FileLink, Git, LinkAnswer, LinkRequest, UnlinkedReason};
use serde_json::{json, Value};

use crate::library::{hosted, open};
use crate::world::{inhabit, World};

const SKILL: &str = ".agents/skills/review/SKILL.md";
const SPACED: &str = "docs/with space.md";

/// A registered hosted repository whose `main` carries a skill under a symlinked
/// skills directory and a file whose name has a space, pushed. Answers the world, the
/// registered checkout, and the substituted host's call count so far.
fn pushed_skills() -> (World, PathBuf, usize) {
    let world = World::new();
    inhabit(&world);
    let (origin, _identity) = hosted(&world, "{publication: change-open, approvals: none}");
    world.install_fake_host(&origin);
    let checkout = world.path("hosted");
    std::fs::create_dir_all(checkout.join(".agents/skills/review")).expect("a skills directory");
    std::fs::create_dir_all(checkout.join(".claude")).expect("a .claude directory");
    std::fs::create_dir_all(checkout.join("docs")).expect("a docs directory");
    std::fs::write(checkout.join(SKILL), "# review\nRead the diff.\n").expect("a skill");
    std::fs::write(checkout.join(SPACED), "spaced\n").expect("a spaced file");
    std::os::unix::fs::symlink("../.agents/skills", checkout.join(".claude/skills"))
        .expect("a linked skills directory");
    world.git(&checkout, &["add", "-A"]);
    world.git(&checkout, &["commit", "-q", "-m", "feat: a skill"]);
    world.git(&checkout, &["push", "-q", "origin", "main"]);
    let calls = world.host_calls().len();
    (world, checkout, calls)
}

fn head(world: &World, repo: &Path) -> String {
    world.git(repo, &["rev-parse", "HEAD"])
}

fn linked(commit: &str, path: &str, url_path: &str) -> FileLink {
    FileLink::Linked {
        url: format!("https://github.com/acme-corp/hosted/blob/{commit}/{url_path}"),
        commit: commit.to_owned(),
        path: path.to_owned(),
    }
}

fn unlinked(reason: UnlinkedReason, path: Option<&str>) -> FileLink {
    FileLink::Unlinked {
        reason,
        path: path.map(str::to_owned),
    }
}

/// No case asks a host: the substituted `gh` recorded nothing beyond `before`.
fn asked_no_host(world: &World, before: usize) {
    assert_eq!(
        world.host_calls().len(),
        before,
        "a link asked a host: {:?}",
        world.host_calls()
    );
}

#[test]
fn a_file_at_a_pushed_head_links_head_and_its_serialized_shape_is_the_contracts() {
    let (world, checkout, calls) = pushed_skills();
    let commit = head(&world, &checkout);

    let spaced = file_link(&checkout, Path::new(SPACED));
    assert_eq!(spaced, linked(&commit, SPACED, "docs/with%20space.md"));
    assert_eq!(
        serde_json::to_value(&spaced).expect("serializable"),
        serde_json::json!({
            "state": "linked",
            "url": format!("https://github.com/acme-corp/hosted/blob/{commit}/docs/with%20space.md"),
            "commit": commit,
            "path": SPACED,
        })
    );

    // Reached through `.claude/skills -> ../.agents/skills`, absolute as a caller hands it.
    let through_link = file_link(&checkout, &checkout.join(".claude/skills/review/SKILL.md"));
    assert_eq!(
        through_link,
        linked(&commit, SKILL, ".agents/skills/review/SKILL.md")
    );
    assert_eq!(commit.len(), 40);
    // A file at the repository's root.
    assert_eq!(
        file_link(&checkout, Path::new("README.md")),
        linked(&commit, "README.md", "README.md")
    );

    let outside = file_link(&checkout, &world.path(".gitconfig"));
    assert_eq!(
        serde_json::to_value(&outside).expect("serializable"),
        serde_json::json!({ "state": "unlinked", "reason": "outside-repository" }),
        "a path onevcs never learned is omitted, not null"
    );
    let round_trip: FileLink = serde_json::from_value(
        serde_json::json!({ "state": "unlinked", "reason": "not-on-host", "path": SKILL }),
    )
    .expect("the contract's shape reads back");
    assert_eq!(round_trip, unlinked(UnlinkedReason::NotOnHost, Some(SKILL)));
    asked_no_host(&world, calls);
}

#[test]
fn unpushed_commits_link_the_newest_pushed_ancestor_and_never_an_edit_nobody_pushed() {
    let (world, checkout, calls) = pushed_skills();
    let pushed = head(&world, &checkout);

    // Two unpushed commits that leave the skill alone: it still links what was pushed.
    world.commit_file(&checkout, "notes.md", "one\n", "docs: one");
    world.commit_file(&checkout, "notes.md", "two\n", "docs: two");
    assert_eq!(
        file_link(&checkout, Path::new(SKILL)),
        linked(&pushed, SKILL, ".agents/skills/review/SKILL.md")
    );
    // A file that exists only in an unpushed commit is on no page.
    assert_eq!(
        file_link(&checkout, Path::new("notes.md")),
        unlinked(UnlinkedReason::NotOnHost, Some("notes.md"))
    );

    // An unpushed commit that changes the skill: no pushed commit holds these bytes.
    world.commit_file(
        &checkout,
        SKILL,
        "# review\nRead it twice.\n",
        "feat: stricter",
    );
    assert_eq!(
        file_link(&checkout, Path::new(SKILL)),
        unlinked(UnlinkedReason::NotOnHost, Some(SKILL))
    );

    // An uncommitted edit to a file the pushed commit holds.
    std::fs::write(checkout.join(SPACED), "edited\n").expect("an edit");
    assert_eq!(
        file_link(&checkout, Path::new(SPACED)),
        unlinked(UnlinkedReason::NotOnHost, Some(SPACED))
    );

    // Once pushed, the changed skill links the new head.
    world.git(&checkout, &["push", "-q", "origin", "main"]);
    let now = head(&world, &checkout);
    assert_eq!(
        file_link(&checkout, Path::new(SKILL)),
        linked(&now, SKILL, ".agents/skills/review/SKILL.md")
    );
    // Bytes an older pushed commit held, where the newest pushed one holds others:
    // only the newest carried commit is asked, never searched back for a match.
    std::fs::write(checkout.join(SKILL), "# review\nRead the diff.\n").expect("the old bytes");
    assert_eq!(
        file_link(&checkout, Path::new(SKILL)),
        unlinked(UnlinkedReason::NotOnHost, Some(SKILL))
    );
    asked_no_host(&world, calls);
}

#[test]
fn a_session_clone_of_the_execution_checkout_links_only_what_the_github_origin_carries() {
    let (world, checkout, calls) = pushed_skills();
    let pushed = head(&world, &checkout);
    // A branch the execution checkout holds and never pushed, changing the skill.
    world.git(&checkout, &["checkout", "-q", "-b", "skills-edit"]);
    world.commit_file(&checkout, SKILL, "# review\nLocal only.\n", "feat: local");
    world.git(&checkout, &["checkout", "-q", "main"]);

    let session = open(&Git, "skills-edit");
    let worktree = &session.worktree;
    assert_eq!(
        std::fs::read_to_string(worktree.join(SKILL)).expect("the continued skill"),
        "# review\nLocal only.\n"
    );
    // The premise: cloning from the execution checkout gave the session a
    // remote-tracking ref for the branch GitHub has never seen.
    assert!(
        world
            .git_raw(
                worktree,
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    "refs/remotes/origin/skills-edit"
                ]
            )
            .status
            .success(),
        "the session clone carries origin/skills-edit from its lender"
    );

    // A record this build cannot read, beside the session's own, takes nothing away.
    world.unreadable_record();
    assert_eq!(
        file_link(worktree, Path::new(SKILL)),
        unlinked(UnlinkedReason::NotOnHost, Some(SKILL)),
        "a ref only the local checkout holds is no proof the commit is on GitHub"
    );
    // A file the branch left alone links the newest commit GitHub carries, not
    // `no-web-host`: the clone's own origin is a path, its identity is not.
    assert_eq!(
        file_link(worktree, Path::new(SPACED)),
        linked(&pushed, SPACED, "docs/with%20space.md")
    );
    // Work the session commits itself moves nothing for a file it did not touch.
    world.commit_file(worktree, "session.md", "work\n", "feat: session work");
    assert_eq!(
        file_link(worktree, &worktree.join(SPACED)),
        linked(&pushed, SPACED, "docs/with%20space.md")
    );

    // The checkout the record names as holding GitHub's refs, gone: nothing proves
    // anything, and the session clone's own refs are still not asked in its place.
    let moved = world.path("hosted-moved");
    std::fs::rename(&checkout, &moved).expect("the execution checkout moved away");
    let answer = file_link(worktree, Path::new(SPACED));
    std::fs::rename(&moved, &checkout).expect("the execution checkout put back");
    assert_eq!(answer, unlinked(UnlinkedReason::Unreadable, Some(SPACED)));
    asked_no_host(&world, calls);
}

#[test]
fn a_local_identity_another_host_and_a_file_outside_the_repository_have_no_link() {
    let (world, checkout, calls) = pushed_skills();

    // A checkout registered with no `--origin`: its identity is its local origin's path.
    let local_origin = world.bare_origin("local");
    let local = world.clone_of(&local_origin, "local");
    world
        .onevcs()
        .args(["register", &local.to_string_lossy()])
        .assert()
        .success();
    assert_eq!(
        file_link(&local, Path::new("README.md")),
        unlinked(UnlinkedReason::NoWebHost, Some("README.md"))
    );

    // A repository nobody registered, with no origin at all.
    let alone = world.path("alone");
    std::fs::create_dir_all(&alone).expect("a directory");
    world.git(&alone, &["init", "-q"]);
    world.commit_file(&alone, "a.md", "a\n", "chore: a");
    assert_eq!(
        file_link(&alone, Path::new("a.md")),
        unlinked(UnlinkedReason::NoWebHost, Some("a.md"))
    );

    // A host this build builds no web link for.
    let elsewhere = world.clone_of(&local_origin, "elsewhere");
    world.git(
        &elsewhere,
        &[
            "remote",
            "set-url",
            "origin",
            "https://gitlab.com/acme-corp/elsewhere.git",
        ],
    );
    assert_eq!(
        file_link(&elsewhere, Path::new("README.md")),
        unlinked(UnlinkedReason::NoWebHost, Some("README.md"))
    );

    // Outside the repository, directly and through a symlink that leaves it.
    assert_eq!(
        file_link(&checkout, &world.path(".gitconfig")),
        unlinked(UnlinkedReason::OutsideRepository, None)
    );
    std::os::unix::fs::symlink(world.path(".gitconfig"), checkout.join("escape.md"))
        .expect("a symlink out");
    assert_eq!(
        file_link(&checkout, Path::new("escape.md")),
        unlinked(UnlinkedReason::OutsideRepository, None)
    );
    asked_no_host(&world, calls);
}

#[test]
fn a_missing_file_an_unreadable_file_and_a_broken_worktree_are_unreadable() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;
    let (world, checkout, calls) = pushed_skills();

    assert_eq!(
        file_link(&checkout, Path::new("docs/absent.md")),
        unlinked(UnlinkedReason::Unreadable, None)
    );

    let locked = checkout.join(SPACED);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000))
        .expect("a file nobody may read");
    let premise = std::fs::read(&locked);
    let answer = file_link(&checkout, Path::new(SPACED));
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o644))
        .expect("readable again, so the scratch host can be removed");
    assert!(
        premise.is_err(),
        "this process can read a mode-000 file, so the premise is not built"
    );
    assert_eq!(answer, unlinked(UnlinkedReason::Unreadable, Some(SPACED)));

    // The repository's root is no file, and a name that is not UTF-8 is no path this
    // answer can carry.
    assert_eq!(
        file_link(&checkout, Path::new(".")),
        unlinked(UnlinkedReason::Unreadable, None)
    );
    let undecodable = checkout.join(std::ffi::OsStr::from_bytes(b"docs/\xff.md"));
    match std::fs::write(&undecodable, "bytes\n") {
        Ok(()) => {}
        // APFS refuses a name that is not UTF-8 outright, so on macOS no such file can
        // exist; asking for the name a user might still hold answers the same.
        Err(refused)
            if cfg!(target_os = "macos") && refused.raw_os_error() == Some(libc::EILSEQ) => {}
        Err(other) => panic!("a name that is not UTF-8: {other}"),
    }
    assert_eq!(
        file_link(&checkout, &undecodable),
        unlinked(UnlinkedReason::Unreadable, None)
    );

    // A worktree whose `.git` names a git directory that is gone: git's read fails.
    let broken = world.path("broken");
    std::fs::create_dir_all(&broken).expect("a directory");
    std::fs::write(
        broken.join(".git"),
        format!("gitdir: {}\n", world.path("gone").display()),
    )
    .expect("a dangling .git file");
    std::fs::write(broken.join("a.md"), "a\n").expect("a file");
    assert_eq!(
        file_link(&broken, Path::new("a.md")),
        unlinked(UnlinkedReason::Unreadable, None)
    );

    // Session records nobody may list: the worktree could be a session's, whose own
    // refs prove nothing, so no identity is guessed.
    world.unreadable_record();
    assert_eq!(
        world.with_unreadable_records(|| file_link(&checkout, Path::new(SKILL))),
        unlinked(UnlinkedReason::Unreadable, Some(SKILL))
    );
    // A registry this build cannot read names no identity.
    std::fs::write(world.home().join("registry.json"), "not json\n").expect("a broken registry");
    assert_eq!(
        file_link(&checkout, Path::new(SKILL)),
        unlinked(UnlinkedReason::Unreadable, Some(SKILL))
    );
    asked_no_host(&world, calls);
}

#[test]
fn a_merge_links_the_commit_on_heads_first_parent_line_that_a_pushed_merge_carried() {
    let (world, checkout, calls) = pushed_skills();
    // The skill changes on a side branch that origin's `main` merges in as its second
    // parent; HEAD then continues that side branch with an unpushed commit.
    world.git(&checkout, &["checkout", "-q", "-b", "feature"]);
    world.commit_file(&checkout, SKILL, "# review\nVersion two.\n", "feat: two");
    let side = head(&world, &checkout);
    world.git(&checkout, &["checkout", "-q", "main"]);
    world.commit_file(&checkout, "notes.md", "main\n", "docs: main");
    world.git(
        &checkout,
        &["merge", "-q", "--no-ff", "feature", "-m", "merge feature"],
    );
    world.git(&checkout, &["push", "-q", "origin", "main"]);
    world.git(&checkout, &["checkout", "-q", "feature"]);
    world.commit_file(&checkout, "other.md", "unpushed\n", "docs: unpushed");
    assert_eq!(
        file_link(&checkout, Path::new(SKILL)),
        linked(&side, SKILL, ".agents/skills/review/SKILL.md"),
        "a commit reached only through a merge's second parent is carried all the same"
    );

    // An unpushed merge that brings the skill in from an unpushed side: HEAD's first
    // parent is pushed and holds other bytes, so nothing links.
    world.git(&checkout, &["checkout", "-q", "main"]);
    world.git(&checkout, &["checkout", "-q", "-b", "local-side"]);
    world.commit_file(
        &checkout,
        SKILL,
        "# review\nVersion three.\n",
        "feat: three",
    );
    world.git(&checkout, &["checkout", "-q", "main"]);
    world.git(
        &checkout,
        &["merge", "-q", "--no-ff", "local-side", "-m", "merge local"],
    );
    assert_eq!(
        file_link(&checkout, Path::new(SKILL)),
        unlinked(UnlinkedReason::NotOnHost, Some(SKILL))
    );
    asked_no_host(&world, calls);
}

#[test]
fn a_name_is_matched_exactly_and_encoded_whole_and_only_a_regular_file_links() {
    let (world, checkout, calls) = pushed_skills();
    let special = "docs/ü [x]*#?.md";
    std::fs::write(checkout.join(special), "special\n").expect("a file with reserved characters");
    // A file the name, read as a pattern, would also match — holding other bytes.
    std::fs::write(checkout.join("docs/x.md"), "plain\n").expect("a pattern's match");
    std::fs::create_dir_all(checkout.join("tools")).expect("a tools directory");
    std::fs::write(checkout.join("tools/run.sh"), "#!/bin/sh\n").expect("a script");
    world.git(
        &checkout,
        &["update-index", "--add", "--chmod=+x", "tools/run.sh"],
    );
    std::os::unix::fs::symlink("target.md", checkout.join("docs/pointer.md")).expect("a symlink");
    world.git(&checkout, &["add", "-A"]);
    world.git(&checkout, &["commit", "-q", "-m", "docs: names"]);
    world.git(&checkout, &["push", "-q", "origin", "main"]);
    let commit = head(&world, &checkout);

    assert_eq!(
        file_link(&checkout, Path::new(special)),
        linked(&commit, special, "docs/%C3%BC%20%5Bx%5D%2A%23%3F.md")
    );
    assert_eq!(
        file_link(&checkout, Path::new("tools/run.sh")),
        linked(&commit, "tools/run.sh", "tools/run.sh"),
        "an executable file is a regular file"
    );

    // On disk a regular file holding exactly the bytes the commit holds as a symlink:
    // the page for that path shows a link, never these bytes.
    std::fs::remove_file(checkout.join("docs/pointer.md")).expect("the symlink removed");
    std::fs::write(checkout.join("docs/pointer.md"), "target.md").expect("the link's bytes");
    assert_eq!(
        file_link(&checkout, Path::new("docs/pointer.md")),
        unlinked(UnlinkedReason::NotOnHost, Some("docs/pointer.md"))
    );
    // A clean filter that changes what is stored: the comparison is of the bytes on
    // disk, never of what git would store for them.
    world.git(&checkout, &["config", "filter.upper.clean", "tr a-z A-Z"]);
    std::fs::write(
        checkout.join(".gitattributes"),
        "docs/filtered.md filter=upper\n",
    )
    .expect("attributes");
    std::fs::write(checkout.join("docs/filtered.md"), "lower\n").expect("a filtered file");
    world.git(&checkout, &["add", ".gitattributes", "docs/filtered.md"]);
    world.git(&checkout, &["commit", "-q", "-m", "docs: filtered"]);
    world.git(&checkout, &["push", "-q", "origin", "main"]);
    assert_eq!(
        world.git(&checkout, &["cat-file", "-p", "HEAD:docs/filtered.md"]),
        "LOWER",
        "the premise: git stored other bytes than the file holds"
    );
    assert_eq!(
        file_link(&checkout, Path::new("docs/filtered.md")),
        unlinked(UnlinkedReason::NotOnHost, Some("docs/filtered.md"))
    );

    // A replacement ref that makes the pushed head read as a commit holding the bytes
    // on disk: GitHub shows the commit itself, so the replacement is not read.
    let pushed = head(&world, &checkout);
    world.git(&checkout, &["checkout", "-q", "-b", "stand-in", "HEAD~1"]);
    world.commit_file(&checkout, SKILL, "# review\nReplaced.\n", "feat: stand-in");
    let stand_in = head(&world, &checkout);
    world.git(&checkout, &["checkout", "-q", "main"]);
    world.git(&checkout, &["replace", &pushed, &stand_in]);
    std::fs::write(checkout.join(SKILL), "# review\nReplaced.\n").expect("an edit");
    assert_eq!(
        file_link(&checkout, Path::new(SKILL)),
        unlinked(UnlinkedReason::NotOnHost, Some(SKILL))
    );

    // A file in a directory no pushed commit has.
    std::fs::create_dir_all(checkout.join("fresh")).expect("a new directory");
    std::fs::write(checkout.join("fresh/new.md"), "new\n").expect("a new file");
    assert_eq!(
        file_link(&checkout, Path::new("fresh/new.md")),
        unlinked(UnlinkedReason::NotOnHost, Some("fresh/new.md"))
    );
    asked_no_host(&world, calls);
}

#[test]
fn a_repository_reached_through_its_origins_links_and_one_whose_refs_prove_nothing_does_not() {
    let (world, checkout, calls) = pushed_skills();
    let pushed = head(&world, &checkout);
    let skill = linked(&pushed, SKILL, ".agents/skills/review/SKILL.md");

    // Clones nobody registered of the registered checkout, by path and by `file://`:
    // the chain reaches the checkout, whose refs GitHub's fetch wrote.
    let by_path = world.clone_of(&checkout, "by-path");
    assert_eq!(file_link(&by_path, Path::new(SKILL)), skill);
    let by_url = world.path("by-url");
    world.git(
        &world.path(""),
        &[
            "clone",
            "-q",
            &format!("file://{}", checkout.display()),
            &by_url.to_string_lossy(),
        ],
    );
    assert_eq!(file_link(&by_url, Path::new(SKILL)), skill);

    // The checkout then fetches a commit this plain clone never received: that tip is
    // unreadable here, so it reaches nothing and proves nothing — never a link to bytes
    // no readable proof shows are there.
    world.commit_file(&checkout, "later.md", "later\n", "docs: later");
    world.git(&checkout, &["push", "-q", "origin", "main"]);
    assert_eq!(
        file_link(&by_path, Path::new(SKILL)),
        unlinked(UnlinkedReason::NotOnHost, Some(SKILL))
    );
    world.git(&by_path, &["pull", "-q", "--ff-only"]);
    assert_eq!(
        file_link(&by_path, Path::new(SKILL)),
        linked(
            &head(&world, &checkout),
            SKILL,
            ".agents/skills/review/SKILL.md"
        ),
        "once the clone holds the tip it proves the line again"
    );

    // A clone whose own origin is the GitHub URL: its remote-tracking refs are the proof.
    let direct = world.clone_of(&world.path("hosted.git"), "direct");
    let github = "https://github.com/acme-corp/hosted.git";
    world.git(&direct, &["remote", "set-url", "origin", github]);
    assert_eq!(
        file_link(&direct, Path::new(SKILL)),
        linked(
            &head(&world, &direct),
            SKILL,
            ".agents/skills/review/SKILL.md"
        )
    );
    // …and a history that shares nothing with what it fetched has nothing carried.
    world.git(&direct, &["checkout", "-q", "--orphan", "unrelated"]);
    world.git(&direct, &["commit", "-q", "-m", "chore: unrelated"]);
    assert_eq!(
        file_link(&direct, Path::new(SKILL)),
        unlinked(UnlinkedReason::NotOnHost, Some(SKILL))
    );

    // A GitHub origin never fetched from: no ref proves anything.
    let unfetched = world.path("unfetched");
    std::fs::create_dir_all(&unfetched).expect("a directory");
    world.git(&unfetched, &["init", "-q"]);
    world.git(&unfetched, &["remote", "add", "origin", github]);
    world.commit_file(&unfetched, "a.md", "a\n", "chore: a");
    assert_eq!(
        file_link(&unfetched, Path::new("a.md")),
        unlinked(UnlinkedReason::NotOnHost, Some("a.md"))
    );

    // A local origin that is gone, and two repositories naming each other: no identity
    // can be read.
    let dangling = world.clone_of(&checkout, "dangling");
    let gone = world.path("gone").to_string_lossy().into_owned();
    world.git(&dangling, &["remote", "set-url", "origin", &gone]);
    assert_eq!(
        file_link(&dangling, Path::new(SKILL)),
        unlinked(UnlinkedReason::Unreadable, Some(SKILL))
    );
    let left = world.clone_of(&checkout, "left");
    let right = world.clone_of(&checkout, "right");
    world.git(
        &left,
        &["remote", "set-url", "origin", &right.to_string_lossy()],
    );
    world.git(
        &right,
        &["remote", "set-url", "origin", &left.to_string_lossy()],
    );
    assert_eq!(
        file_link(&left, Path::new(SKILL)),
        unlinked(UnlinkedReason::Unreadable, Some(SKILL))
    );
    asked_no_host(&world, calls);
}

/// The commit every recorded fact below names, in a repository nothing here ever cloned.
const RECORDED: &str = "0123456789abcdef0123456789abcdef01234567";

/// Every request beside its answer, a refusal among the links on purpose: a repository in
/// each spelling, each kind of page, and each value that is none.
fn recorded_facts() -> Vec<(Value, Value)> {
    let identity = "github.com/acme-corp/recorded";
    let page =
        |rest: &str| json!({ "url": format!("https://github.com/acme-corp/recorded/{rest}") });
    let no_web_host = json!({ "reason": "no-web-host" });
    let invalid = json!({ "reason": "invalid" });
    let commit = |repository: &str| json!({ "kind": "commit", "repository": repository, "commit": RECORDED });
    let file = |revision: &str, path: &str| json!({ "kind": "file", "repository": identity, "revision": revision, "path": path });
    let lines = |first: u32, last: u32| {
        json!({
            "kind": "file", "repository": identity, "revision": RECORDED,
            "path": "docs/rules.md", "lines": [first, last],
        })
    };
    let compare = |base: &str, head: &str| json!({ "kind": "compare", "repository": identity, "base": base, "head": head });

    let mut facts = vec![
        (
            file(RECORDED, "docs/with space/ü#?.md"),
            page(&format!(
                "blob/{RECORDED}/docs/with%20space/%C3%BC%23%3F.md"
            )),
        ),
        (
            lines(3, 9),
            page(&format!("blob/{RECORDED}/docs/rules.md?plain=1#L3-L9")),
        ),
        (
            lines(4, 4),
            page(&format!("blob/{RECORDED}/docs/rules.md?plain=1#L4")),
        ),
        (file("feat/a#b", "a.rs"), page("blob/feat/a%23b/a.rs")),
        (compare("v1.0.0", "feat/x"), page("compare/v1.0.0...feat/x")),
        (
            json!({ "kind": "change", "repository": identity, "number": 42 }),
            page("pull/42"),
        ),
    ];
    for spelling in [
        identity,
        "https://github.com/acme-corp/recorded.git",
        "https://GitHub.com/acme-corp/recorded/",
        "http://github.com:80/acme-corp/recorded",
        "ssh://git@github.com:22/acme-corp/recorded.git",
        "git://github.com/acme-corp/recorded.git",
        "git@github.com:acme-corp/recorded.git",
        "git@github.com:/acme-corp/recorded.git",
        "github.com:acme-corp/recorded",
        " https://github.com/acme-corp/recorded.git\n",
    ] {
        facts.push((commit(spelling), page(&format!("commit/{RECORDED}"))));
    }
    for elsewhere in [
        "gitlab.com/acme-corp/recorded",
        "https://gitlab.com/acme-corp/group/recorded.git",
        "git@gitlab.com:acme-corp/recorded.git",
        "https://[::1]:8443/acme-corp/recorded.git",
        "s3://bucket/recorded",
        "/srv/git/recorded.git",
        "../recorded",
        "recorded",
        "file:///srv/git/recorded.git",
    ] {
        facts.push((commit(elsewhere), no_web_host.clone()));
    }
    for malformed in [
        "",
        "https://github.com",
        "https:///acme-corp/recorded",
        "https://github.com:port/acme-corp/recorded",
        "https://elsewhere.example?@github.com/acme-corp/recorded",
        "https://github.com/acme-corp",
        "https://github.com/acme-corp/recorded/tree/main",
        "https://github.com/acme-corp/..",
        "github.com/acme corp/recorded",
        "@:acme-corp/recorded",
        "github.com/acme-corp/rec\norded",
    ] {
        facts.push((commit(malformed), invalid.clone()));
    }
    for revision in [
        "", "@", "-f", "a..b", "a b", "HEAD~1", "main@{1}", "a//b", ".a", "a.lock", "a.",
    ] {
        facts.push((file(revision, "a.rs"), invalid.clone()));
        facts.push((compare("main", revision), invalid.clone()));
        facts.push((compare(revision, "main"), invalid.clone()));
        facts.push((
            json!({ "kind": "commit", "repository": identity, "commit": revision }),
            invalid.clone(),
        ));
    }
    for path in ["", "/etc/passwd", "docs/", "a//b", "../a", "a/./b", "a\0b"] {
        facts.push((file(RECORDED, path), invalid.clone()));
    }
    for (first, last) in [(0, 3), (9, 3)] {
        facts.push((lines(first, last), invalid.clone()));
    }
    // A link last, so an answer left out or moved anywhere above shows here too.
    facts.push((commit(identity), page(&format!("commit/{RECORDED}"))));
    facts
}

fn document(requests: &[Value]) -> String {
    json!({ "schema_version": 1, "requests": requests }).to_string()
}

/// What `onevcs link` answered `requests`, held to exit 0 and an empty standard error.
fn link_answers(command: &mut assert_cmd::Command, requests: &[Value]) -> Vec<Value> {
    let output = command
        .arg("link")
        .write_stdin(document(requests))
        .output()
        .expect("the binary runs");
    let said = String::from_utf8_lossy(&output.stderr);
    assert_eq!((output.status.code(), &*said), (Some(0), ""));
    let printed: Value = serde_json::from_slice(&output.stdout).expect("one JSON document");
    assert_eq!(printed["schema_version"], 1);
    printed["answers"].as_array().expect("a list").clone()
}

/// What `web_link` answers `requests`, each read and written as the wire spells it.
fn library_answers(requests: &[Value]) -> Vec<Value> {
    requests
        .iter()
        .map(|request| {
            let read: LinkRequest =
                serde_json::from_value(request.clone()).expect("a link request");
            assert_eq!(
                serde_json::to_value(&read).expect("serializable"),
                *request,
                "a request round-trips, and one with no lines names none"
            );
            let answer = web_link(&read);
            let written = serde_json::to_value(&answer).expect("serializable");
            let back: LinkAnswer = serde_json::from_value(written.clone()).expect("an answer");
            assert_eq!(back, answer);
            written
        })
        .collect()
}

/// A directory of stand-ins for every program that could reach a host, each adding a line
/// to the log [`asked_no_host`] counts and answering nothing.
fn recorders(world: &World) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let programs = world.path("recorders");
    std::fs::create_dir_all(&programs).expect("a directory");
    std::fs::create_dir_all(world.path("gh-state")).expect("a directory");
    let log = world.path("gh-state/gh-calls.log");
    for program in ["gh", "git", "ssh", "curl"] {
        let at = programs.join(program);
        std::fs::write(
            &at,
            format!(
                "#!/bin/sh\necho \"{program} $*\" >> '{}'\nexit 1\n",
                log.display()
            ),
        )
        .expect("a recorder");
        std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o755))
            .expect("an executable recorder");
    }
    programs
}

/// Every path under `root`, with its mode, modification time and bytes.
fn everything_in(root: &Path) -> Vec<(PathBuf, u32, std::time::SystemTime, Option<Vec<u8>>)> {
    use std::os::unix::fs::PermissionsExt;
    let mut found = Vec::new();
    let mut unread = vec![root.to_path_buf()];
    while let Some(path) = unread.pop() {
        let held = std::fs::symlink_metadata(&path).expect("a path just listed");
        let bytes = held
            .is_file()
            .then(|| std::fs::read(&path).expect("readable"));
        if held.is_dir() {
            let listed = std::fs::read_dir(&path).expect("a listable directory");
            unread.extend(listed.map(|entry| entry.expect("an entry").path()));
        }
        found.push((
            path,
            held.permissions().mode(),
            held.modified().expect("a modification time"),
            bytes,
        ));
    }
    found.sort();
    found
}

#[test]
fn recorded_facts_link_alike_by_command_and_library_with_no_checkout_and_no_host_asked() {
    let world = World::new();
    inhabit(&world);
    let programs = recorders(&world);
    std::env::set_var("PATH", &programs);
    std::env::set_var("ONEVCS_GH", programs.join("gh"));
    // The premise: a command that does ask a host is counted.
    world
        .onevcs()
        .env("ONEVCS_GH", programs.join("gh"))
        .env("GH_TOKEN", "a-stand-in")
        .args([
            "host",
            "run-jobs",
            "--repo",
            "acme-corp/recorded",
            "--run",
            "1",
        ])
        .assert()
        .failure();
    let before = world.host_calls().len();
    assert!(before > 0, "the recorders record");

    let (requests, expected): (Vec<Value>, Vec<Value>) = recorded_facts().into_iter().unzip();
    let by_command = link_answers(world.onevcs().env("PATH", &programs), &requests);
    let by_library = library_answers(&requests);
    assert_eq!(by_command.len(), requests.len());
    for (index, request) in requests.iter().enumerate() {
        assert_eq!(by_command[index], expected[index], "the command: {request}");
        assert_eq!(by_library[index], expected[index], "the library: {request}");
    }
    assert!(link_answers(&mut world.onevcs(), &[]).is_empty());
    asked_no_host(&world, before);
}

/// The recorders above count what is asked through a program; this counts what a process
/// asks of the network itself, and sees every file it names. Linux only, as `strace` is.
#[cfg(target_os = "linux")]
#[test]
fn neither_the_command_nor_the_library_opens_a_connection_or_names_the_state_root() {
    let world = World::new();
    let traced = |name: &str, program: &std::ffi::OsStr, arguments: &[&str], input: &str| {
        let log = world.path(format!("{name}.trace"));
        let base = world.onevcs_std();
        let mut command = assert_cmd::Command::new("strace");
        command
            .args([
                "-f",
                "-qq",
                "-s",
                "4096",
                "-e",
                "trace=%file,%network",
                "-o",
            ])
            .arg(&log)
            .arg(program)
            .args(arguments)
            .env_clear()
            .envs(
                base.get_envs()
                    .filter_map(|(key, value)| Some((key, value?))),
            )
            .write_stdin(input);
        let output = command
            .output()
            .expect("strace runs: `just bootstrap` installs it");
        let trace = std::fs::read_to_string(&log).expect("the trace");
        let count = |call: &str| trace.lines().filter(|line| line.contains(call)).count();
        let requests = count("AF_INET");
        let named = count(&world.home().to_string_lossy());
        (output, count("execve("), requests, named)
    };
    let binary = world.onevcs_std().get_program().to_owned();

    // The premise: a connection a process opens is counted. Nothing listens on port 1.
    let dial = "exec 3<>/dev/tcp/127.0.0.1/1";
    let (_, _, dialled, _) = traced("dialled", "bash".as_ref(), &["-c", dial], "");
    assert!(dialled > 0, "a connection shows in the trace");

    let (requests, expected): (Vec<Value>, Vec<Value>) = recorded_facts().into_iter().unzip();
    let (output, started, asked, named) =
        traced("command", &binary, &["link"], &document(&requests));
    let printed: Value = serde_json::from_slice(&output.stdout).expect("one JSON document");
    assert_eq!(printed["answers"], json!(expected));
    assert_eq!(
        (started, asked, named),
        (1, 0, 0),
        "itself alone, no host, no state"
    );

    let suite = std::env::current_exe().expect("this test binary");
    let alone = ["--exact", "link::the_library_links_every_recorded_fact"];
    let (output, started, asked, named) = traced("library", suite.as_os_str(), &alone, "");
    let said = String::from_utf8_lossy(&output.stdout);
    assert!(said.contains("1 passed"), "the library was asked: {said}");
    assert_eq!(
        (started, asked, named),
        (1, 0, 0),
        "itself alone, no host, no state"
    );
}

/// What the traced journey above runs as a process of its own.
#[test]
fn the_library_links_every_recorded_fact() {
    let (requests, expected): (Vec<Value>, Vec<Value>) = recorded_facts().into_iter().unzip();
    assert_eq!(library_answers(&requests), expected);
}

#[test]
fn a_credential_in_a_remote_address_reaches_no_output() {
    let world = World::new();
    let (user, token) = ("deploy-bot", "s3cr3t-t0ken");
    let requests: Vec<Value> = [
        format!("https://{user}:{token}@github.com/acme-corp/recorded.git"),
        format!("https://{token}@github.com/acme-corp/recorded"),
        format!("https://{user}:{token}@at@github.com/acme-corp/recorded.git"),
        format!("ssh://{user}:{token}@github.com/acme-corp/recorded.git"),
        format!("{user}@github.com:acme-corp/recorded.git"),
        format!("https://{user}:{token}@gitlab.com/acme-corp/recorded.git"),
        format!("https://{user}:{token}@github.com/acme-corp"),
        format!("https://{user}:{token}/x@github.com/acme-corp/recorded.git"),
    ]
    .iter()
    .map(|repository| json!({ "kind": "change", "repository": repository, "number": 7 }))
    .collect();
    let linked = json!({ "url": "https://github.com/acme-corp/recorded/pull/7" });
    let mut expected = vec![linked; 5];
    expected.push(json!({ "reason": "no-web-host" }));
    expected.push(json!({ "reason": "invalid" }));
    expected.push(json!({ "reason": "invalid" }));
    assert_eq!(link_answers(&mut world.onevcs(), &requests), expected);
    assert_eq!(library_answers(&requests), expected);

    // Input refused outright, the address standing where each part of it is refused.
    let address = format!("https://{user}:{token}@github.com/acme-corp/recorded.git");
    for refused in [
        json!({ "schema_version": address, "requests": [] }).to_string(),
        json!({ "schema_version": 1, "requests": address }).to_string(),
        document(&[json!(address)]),
        document(&[json!({ "kind": address, "repository": address })]),
        document(&[json!({ "kind": "change", "repository": address, "number": address })]),
        format!("{{\"schema_version\": 1, \"requests\": [\"{address}\""),
        address.clone(),
    ] {
        let output = world
            .onevcs()
            .arg("link")
            .write_stdin(refused)
            .output()
            .expect("the binary runs");
        let said = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{said}");
        assert!(output.stdout.is_empty() && !said.is_empty());
        assert!(!said.contains(user) && !said.contains(token), "{said}");
    }
}

#[test]
fn links_are_answered_with_no_git_or_gh_and_a_state_directory_nobody_may_write() {
    use std::os::unix::fs::PermissionsExt;
    let world = World::new();
    let nothing = world.path("no-programs");
    std::fs::create_dir_all(&nothing).expect("an empty directory");
    std::fs::create_dir_all(world.sessions_dir()).expect("a state directory");
    // A document any reader of the state root would refuse or migrate.
    std::fs::write(world.home().join("registry.json"), "{\"version\": 2}").expect("a registry");
    let close = |mode| {
        for directory in [world.sessions_dir(), world.home()] {
            std::fs::set_permissions(directory, std::fs::Permissions::from_mode(mode))
                .expect("this host sets its own modes");
        }
    };
    close(0o555);
    let premise = std::fs::write(world.home().join("probe"), "");
    let before = everything_in(&world.home());

    let (requests, expected): (Vec<Value>, Vec<Value>) = recorded_facts().into_iter().unzip();
    let mut command = world.onevcs();
    command
        .env("PATH", &nothing)
        .env_remove("ONEVCS_GH")
        // A bound the git-running commands refuse to start over: nothing here runs git.
        .env("ONEVCS_GIT_TIMEOUT", "never");
    let output = command
        .arg("link")
        .write_stdin(document(&requests))
        .output()
        .expect("the binary runs");
    let after = everything_in(&world.home());
    close(0o755);

    assert!(
        premise.is_err(),
        "this process can write a mode-555 directory, so the premise is not built"
    );
    let said = String::from_utf8_lossy(&output.stderr);
    assert_eq!((output.status.code(), &*said), (Some(0), ""));
    let printed: Value = serde_json::from_slice(&output.stdout).expect("one JSON document");
    assert_eq!(printed["answers"], json!(expected));
    assert!(before == after, "the state directory is as it was");
}

#[test]
fn input_that_is_not_a_link_document_is_refused_saying_where() {
    let world = World::new();
    let link =
        json!({ "kind": "change", "repository": "github.com/acme-corp/recorded", "number": 1 });
    let with = |field: &str, value: Value| {
        let mut request = link.clone();
        request[field] = value;
        document(&[link.clone(), request])
    };
    for (input, named) in [
        (String::new(), "not JSON: line 1, column 0"),
        ("{\n  nope".to_owned(), "not JSON: line 2, column 3"),
        ("[]".to_owned(), "`schema_version` is 1"),
        (
            json!({ "requests": [] }).to_string(),
            "`schema_version` is 1",
        ),
        (
            json!({ "schema_version": 2, "requests": [] }).to_string(),
            "`schema_version` is 1",
        ),
        (
            json!({ "schema_version": 1 }).to_string(),
            "no `requests` list",
        ),
        (with("kind", json!("blame")), "requests[1]"),
        (with("number", json!(0)), "requests[1]"),
        (with("repository", Value::Null), "requests[1]"),
    ] {
        let output = world
            .onevcs()
            .arg("link")
            .write_stdin(input.clone())
            .output()
            .expect("the binary runs");
        let said = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{input}: {said}");
        assert!(
            output.stdout.is_empty(),
            "nothing is half answered: {input}"
        );
        assert!(said.contains(named), "{input}: {said}");
    }
}
