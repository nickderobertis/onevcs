//! The public boundary, asked through `onevcs boundary check` and `inspect`.
//!
//! Every journey here registers synthetic repositories the way an operator does —
//! real git repositories whose manifests and declarations are *committed* — and puts
//! output to the compiled binary over stdin, reading the verdict it prints and the
//! exit code it ends with. Nothing in this module names a real repository: every
//! owner, name, package and term is invented.
//!
//! The terms a check derives are read out of each private repository's committed
//! tree, so a journey arranges them by committing a manifest, and arranges a dirty
//! worktree by editing one and not committing it.

// llmlint: ignore-file[e2e_not_mocked] the remote host's answer about a repository's
// visibility is the one boundary an offline gate cannot drive, and `world.rs`'s program
// answers it as `gh` from a file the journey writes. Everything else is real: the
// repositories are real git repositories, the registry is the binary's own, and every
// verdict is the compiled binary's.

#![cfg(unix)]

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::registry::configure_rules;
use crate::world::World;

/// Every synthetic private word a journey here uses, none of which may reach a
/// refusal, a verdict, or anything else this crate prints.
pub const PRIVATE_WORDS: [&str; 12] = [
    "hiddenco",
    "quietharbor",
    "meadowlark",
    "stillwater",
    "harborlight",
    "quietledger",
    "otherhold",
    "thirdkeep",
    "driftmoss",
    "cinderpath",
    "lanternwheel",
    "renamedmoss",
];

/// A host with one public repository registered, and the private ones a journey adds.
pub struct Boundary {
    pub world: World,
    /// The public repository's bare origin.
    pub origin: PathBuf,
    /// Its registered checkout.
    pub public: PathBuf,
}

impl Boundary {
    /// `sample-owner/openwidget`, public by the host's own answer, publishing under
    /// `default_policy`.
    pub fn new(default_policy: &str) -> Self {
        let world = World::new();
        let origin = world.bare_origin("openwidget");
        let public = world.clone_of(&origin, "openwidget");
        world.install_fake_host(&origin);
        world.host_visibility("sample-owner/openwidget", "public");
        register(&world, &public, "sample-owner/openwidget");
        configure_rules(
            &world,
            format!("version: 4\nrules: []\ndefault: {default_policy}\n"),
        );
        Boundary {
            world,
            origin,
            public,
        }
    }

    /// A private repository `owner/name`, its tree holding `files` committed, which
    /// the host says is private, registered.
    pub fn private(&self, slug: &str, files: &[(&str, &str)]) -> PathBuf {
        self.world.host_visibility(slug, "private");
        let checkout = self.repository(slug, files);
        register(&self.world, &checkout, slug);
        checkout
    }

    /// A repository `owner/name` with `files` committed, not registered.
    pub fn repository(&self, slug: &str, files: &[(&str, &str)]) -> PathBuf {
        let checkout = self
            .world
            .path(format!("private-{}", slug.replace('/', "-")));
        std::fs::create_dir_all(&checkout).expect("a checkout directory");
        self.world.git(&checkout, &["init", "-q", "-b", "main"]);
        std::fs::write(checkout.join("README.md"), "# a repository\n").expect("a readme");
        for (path, contents) in files {
            let path = checkout.join(path);
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("a directory");
            std::fs::write(path, contents).expect("a committed file");
        }
        self.world.git(&checkout, &["add", "-A"]);
        self.world
            .git(&checkout, &["commit", "-q", "-m", "chore: the repository"]);
        checkout
    }

    /// A repository whose tree is `files`, outside every registry, for a private
    /// repository to add as a submodule.
    pub fn upstream(&self, name: &str, files: &[(&str, &str)]) -> PathBuf {
        self.repository(&format!("upstream/{name}"), files)
    }

    /// A repository `owner/name` with `files` committed and then each `(path,
    /// upstream)` added as a submodule by `git submodule add` and initialized with
    /// the submodules it carries itself, not registered.
    pub fn superproject(
        &self,
        slug: &str,
        files: &[(&str, &str)],
        submodules: &[(&str, &Path)],
    ) -> PathBuf {
        let checkout = self.repository(slug, files);
        for (path, upstream) in submodules {
            self.world.git(
                &checkout,
                &[
                    "-c",
                    "protocol.file.allow=always",
                    "submodule",
                    "add",
                    "-q",
                    &upstream.to_string_lossy(),
                    path,
                ],
            );
        }
        self.world.git(
            &checkout,
            &["commit", "-q", "-m", "chore: add the submodules"],
        );
        self.world.git(
            &checkout,
            &[
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "-q",
                "--init",
                "--recursive",
            ],
        );
        checkout
    }

    /// A plain clone of `checkout`, whose submodules are never initialized.
    pub fn uninitialized_clone(&self, checkout: &Path, name: &str) -> PathBuf {
        let clone = self.world.path(format!("clone-{name}"));
        self.world.git(
            &self.world.path(""),
            &[
                "clone",
                "-q",
                &checkout.to_string_lossy(),
                &clone.to_string_lossy(),
            ],
        );
        clone
    }

    /// Point the gitlink at `path` in `checkout` at a commit `upstream` makes after
    /// the submodule was cloned, so the submodule's repository does not hold it.
    pub fn record_unfetched_commit(&self, checkout: &Path, path: &str, upstream: &Path) {
        std::fs::write(upstream.join("CHANGELOG.md"), "a later commit\n").expect("a change");
        self.world.git(upstream, &["add", "-A"]);
        self.world
            .git(upstream, &["commit", "-q", "-m", "chore: a later commit"]);
        let later = self.world.git(upstream, &["rev-parse", "HEAD"]);
        self.world.git(
            checkout,
            &[
                "update-index",
                "--cacheinfo",
                &format!("160000,{later},{path}"),
            ],
        );
        self.world.git(
            checkout,
            &["commit", "-q", "-m", "chore: move the submodule"],
        );
    }

    /// Register `checkout` as the private `owner/name`.
    pub fn register_private(&self, slug: &str, checkout: &Path) {
        self.world.host_visibility(slug, "private");
        register(&self.world, checkout, slug);
    }

    /// `onevcs boundary terms` scoped to `identities`: its exit code and stdout, which
    /// names terms and so is never held to neutrality; stderr is.
    pub fn terms(&self, identities: &[&str]) -> (i32, String) {
        let output = self
            .world
            .onevcs()
            .args(["boundary", "terms", "--input", "-"])
            .write_stdin(json!({"scope": identities}).to_string())
            .output()
            .expect("the binary runs");
        assert_neutral(&String::from_utf8_lossy(&output.stderr));
        (
            output.status.code().expect("the binary exits"),
            String::from_utf8(output.stdout).expect("stdout is UTF-8"),
        )
    }

    /// `onevcs boundary check` over `input`, as a caller pipes one in.
    pub fn check(&self, destination: &str, input: &Value) -> Checked {
        let output = self
            .world
            .onevcs()
            .args([
                "boundary",
                "check",
                "--destination",
                destination,
                "--input",
                "-",
            ])
            .write_stdin(input.to_string())
            .output()
            .expect("the binary runs");
        Checked::of(output)
    }

    /// `check` of one piece of public text, under a scope.
    pub fn text(&self, text: &str, scope: Option<&[&str]>) -> Checked {
        let mut input = json!({"text": [text]});
        if let Some(scope) = scope {
            input["scope"] = json!(scope);
        }
        self.check("public", &input)
    }

    /// `onevcs boundary inspect --refresh` of one repository, which asks the host whatever
    /// answer is kept; `boundary_questions.rs` is where the kept ones are journeyed.
    pub fn refresh(&self, repository: &str) -> Checked {
        let output = self
            .world
            .onevcs()
            .args(["boundary", "inspect", "--input", "-", "--json", "--refresh"])
            .write_stdin(json!({"repository": repository}).to_string())
            .output()
            .expect("the binary runs");
        Checked::of(output)
    }

    /// The registry as the binary left it.
    pub fn registry(&self) -> Value {
        serde_json::from_str(
            &std::fs::read_to_string(self.world.home().join("registry.json")).expect("a registry"),
        )
        .expect("the registry is JSON")
    }
}

/// Register `checkout` as `github.com/<slug>`, the way an operator does.
pub fn register(world: &World, checkout: &Path, slug: &str) {
    world
        .onevcs()
        .args([
            "register",
            &checkout.to_string_lossy(),
            "--origin",
            &format!("https://github.com/{slug}.git"),
        ])
        .assert()
        .success();
}

/// What one boundary command answered.
pub struct Checked {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Checked {
    fn of(output: std::process::Output) -> Checked {
        let checked = Checked {
            code: output.status.code().expect("the binary exits"),
            stdout: String::from_utf8(output.stdout).expect("stdout is UTF-8"),
            stderr: String::from_utf8(output.stderr).expect("stderr is UTF-8"),
        };
        checked.is_neutral();
        checked
    }

    /// The verdict word.
    pub fn verdict(&self) -> String {
        let value: Value = serde_json::from_str(self.stdout.trim()).unwrap_or_else(|e| {
            panic!(
                "the verdict is JSON ({e}): {}\nstderr: {}",
                self.stdout, self.stderr
            )
        });
        value["verdict"]
            .as_str()
            .expect("a verdict word")
            .to_owned()
    }

    /// Refused, exit 1, with the neutral reason on stderr.
    pub fn refused(&self) -> bool {
        self.code == 1 && self.verdict() == "refuse"
    }

    /// Passed, exit 0.
    pub fn passed(&self) -> bool {
        self.code == 0 && self.verdict() == "pass"
    }

    /// Unavailable, a non-zero exit that is not a refusal.
    pub fn unavailable(&self) -> bool {
        self.code != 0 && self.code != 1 && self.verdict() == "unavailable"
    }

    /// Nothing either stream says names a private word.
    pub fn is_neutral(&self) {
        assert_neutral(&format!("{}\n{}", self.stdout, self.stderr));
    }
}

/// Fail if `said` carries any synthetic private word.
pub fn assert_neutral(said: &str) {
    let lowered = said.to_lowercase();
    for word in PRIVATE_WORDS {
        assert!(
            !lowered.contains(word),
            "{word:?} reached public-facing output:\n{said}"
        );
    }
}

#[test]
fn a_qualified_name_and_its_url_forms_refuse_anywhere_and_bare_words_only_as_words() {
    let host = Boundary::new("{publication: local-direct, approvals: none}");
    host.private(
        "hiddenco/quietharbor",
        &[("Cargo.toml", "[package]\nname = \"quietharbor-core\"\n")],
    );

    for refused in [
        "see hiddenco/quietharbor for the original",
        "git clone git@github.com:hiddenco/quietharbor.git",
        "https://github.com/HiddenCo/QuietHarbor",
        "the remote github.com/hiddenco/quietharbor",
        "xhiddenco/quietharborage",
        "we built quietharbor last year",
        "depends on quietharbor-core",
        "QUIETHARBOR.",
        // The owner owns no public repository, so it is a whole-word term of its own.
        "a hiddenco example",
        // A compatibility spelling, and one padded with characters nobody sees, are
        // the term once normalized.
        "ｈｉｄｄｅｎｃｏ/ｑｕｉｅｔｈａｒｂｏｒ",
        "quiet\u{200b}harbor",
        // Text that is not ASCII is folded as Unicode folds it, and a term found twice
        // is one refusal.
        "Über QUIETHARBOR",
        "quietharbor, and quietharbor again",
    ] {
        let checked = host.text(refused, None);
        assert!(
            checked.refused(),
            "{refused:?} must refuse: {}",
            checked.stdout
        );
        assert!(
            checked
                .stderr
                .contains("public output carries a term of a private repository in its text"),
            "{}",
            checked.stderr
        );
    }
    for passed in [
        "quietharborage is a different word",
        "my_quietharbor_var",
        "a generic widget example",
    ] {
        let checked = host.text(passed, None);
        assert!(checked.passed(), "{passed:?} must pass: {}", checked.stdout);
        assert!(checked.stderr.is_empty(), "{}", checked.stderr);
    }

    // Paths and metadata are matched exactly as text is, and say which they were.
    let checked = host.check(
        "public",
        &json!({"paths": ["src/quietharbor/mod.rs"], "metadata": []}),
    );
    assert!(checked.refused());
    assert!(
        checked.stdout.contains("\"surface\":\"path\""),
        "{}",
        checked.stdout
    );
    let checked = host.check("public", &json!({"metadata": ["fix: port quietharbor"]}));
    assert!(
        checked.stdout.contains("\"surface\":\"metadata\""),
        "{}",
        checked.stdout
    );
}

#[test]
fn an_owner_of_only_private_repositories_is_a_term_even_when_its_login_is_a_common_word() {
    let host = Boundary::new("{publication: local-direct, approvals: none}");
    // `harbor` is on the generic-word list, which narrows bare and package names and
    // never an owner: owning nothing public, it is a whole-word term of its own.
    host.private("harbor/quietwharf", &[]);
    assert!(host.text("a safe harbor nearby", None).refused());
    assert!(host.text("the harborage", None).passed());
    assert!(host.text("see harbor/quietwharf", None).refused());

    // Once the same owner also owns a public repository, its login is no term — while
    // its private repository's qualified name still is.
    let public = host.repository("harbor/openlog", &[]);
    host.world.host_visibility("harbor/openlog", "public");
    register(&host.world, &public, "harbor/openlog");
    assert!(host.text("a safe harbor nearby", None).passed());
    assert!(host.text("see harbor/quietwharf", None).refused());
}

#[test]
fn generic_and_public_names_narrow_to_the_qualified_name_and_a_public_owner_is_no_term() {
    let host = Boundary::new("{publication: local-direct, approvals: none}");
    // A private repository named after a common word, and packages named after the
    // public repository and its owner: each narrows to the qualified name.
    host.private(
        "hiddenco/docs",
        &[
            (
                "package.json",
                r#"{"name": "openwidget", "workspaces": ["packages/*"]}"#,
            ),
            (
                "packages/server/package.json",
                r#"{"name": "@hiddenco/server"}"#,
            ),
        ],
    );
    // An owner that also owns a public repository is never a term, though the
    // repository's own name still is.
    host.world
        .host_visibility("sample-owner/quietledger", "private");
    host.private("sample-owner/quietledger", &[]);

    for passed in [
        "see the docs",
        "the openwidget library",
        "a server",
        "maintained by sample-owner",
    ] {
        assert!(host.text(passed, None).passed(), "{passed:?} must pass");
    }
    for refused in [
        "hiddenco/docs",
        "github.com/hiddenco/docs.git",
        "@hiddenco/server",
        "sample-owner/quietledger",
        "the quietledger tool",
    ] {
        assert!(
            host.text(refused, None).refused(),
            "{refused:?} must refuse"
        );
    }
}

#[test]
fn conventional_test_and_tooling_package_names_narrow_while_distinctive_ones_stay_terms() {
    let host = Boundary::new("{publication: local-direct, approvals: none}");
    // Packages named the way repositories name their test, tooling and workspace-support
    // packages — a scoped workspace member, hyphenated names, names carrying digits —
    // declared beside a distinctive package and a compound no entry spells.
    host.private(
        "hiddenco/quietharbor",
        &[
            (
                "package.json",
                r#"{"name": "quietharbor-web", "workspaces": ["tests/e2e", "packages/*"]}"#,
            ),
            ("tests/e2e/package.json", r#"{"name": "@sample/e2e"}"#),
            ("packages/i18n/package.json", r#"{"name": "i18n"}"#),
            ("packages/lint/package.json", r#"{"name": "eslint-config"}"#),
            ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n"),
            (
                "crates/test-utils/Cargo.toml",
                "[package]\nname = \"test-utils\"\n",
            ),
            ("crates/k8s/Cargo.toml", "[package]\nname = \"k8s\"\n"),
            (
                "crates/engine/Cargo.toml",
                "[package]\nname = \"stillwater-engine\"\n",
            ),
            (
                "crates/compound/Cargo.toml",
                "[package]\nname = \"e2e-harness\"\n",
            ),
            ("pyproject.toml", "[project]\nname = \"testkit\"\n"),
        ],
    );
    // A repository named by an entry, under an owner whose login is one too.
    host.private("canary/e2e", &[]);

    for passed in [
        "run the e2e suite",
        "add a test-utils helper",
        "the i18n strings",
        "k8s manifests",
        "extend eslint-config",
        "testkit fixtures",
    ] {
        let checked = host.text(passed, None);
        assert!(checked.passed(), "{passed:?} must pass: {}", checked.stdout);
    }
    let checked = host.check(
        "public",
        &json!({"paths": [
            "crates/sample/tests/e2e/new_case.rs",
            "tests/e2e/package.json",
            "crates/test-utils/src/lib.rs",
            "packages/i18n/en.json",
            "deploy/k8s/service.yaml",
        ]}),
    );
    assert!(checked.passed(), "{}", checked.stdout);

    for refused in [
        // Each narrowed name still narrows to its repository's qualified name.
        "see hiddenco/quietharbor",
        "github.com/hiddenco/quietharbor.git",
        // A distinctive package beside the generic ones.
        "the stillwater-engine crate",
        "the quietharbor-web app",
        // Every segment of `e2e-harness` is an entry and the compound is not.
        "the e2e-harness runner",
        // The owner owns nothing public, so its login is a term although it is an entry.
        "a canary release",
        "see canary/e2e",
    ] {
        let checked = host.text(refused, None);
        assert!(
            checked.refused(),
            "{refused:?} must refuse: {}",
            checked.stdout
        );
    }
    for refused in [
        "crates/stillwater-engine/src/lib.rs",
        "tests/e2e-harness/main.rs",
    ] {
        let checked = host.check("public", &json!({"paths": [refused]}));
        assert!(
            checked.refused(),
            "{refused:?} must refuse: {}",
            checked.stdout
        );
        assert!(
            checked.stdout.contains("\"surface\":\"path\""),
            "{}",
            checked.stdout
        );
    }
}

#[test]
fn every_supported_manifest_names_package_terms_from_its_committed_tree_alone() {
    let host = Boundary::new("{publication: local-direct, approvals: none}");
    let checkout = host.private(
        "hiddenco/meadowlark",
        &[
            (
                "Cargo.toml",
                "[workspace]\nmembers = [\"crates/*\", \"tools/meadowlark-cli\"]\nexclude = [\"crates/skipped\"]\n",
            ),
            ("crates/meadowlark-engine/Cargo.toml", "[package]\nname = \"meadowlark-engine\"\n"),
            ("crates/skipped/Cargo.toml", "[package]\nname = \"unlisted-crate\"\n"),
            ("tools/meadowlark-cli/Cargo.toml", "[package]\nname = \"meadowlark-cli\"\n"),
            ("pyproject.toml", "[project]\nname = \"meadowlark-py\"\n[tool.poetry]\nname = \"meadowlark-poetry\"\n"),
            ("package.json", r#"{"name": "meadowlark-web", "workspaces": {"packages": ["apps/*"]}}"#),
            ("apps/site/package.json", r#"{"name": "@meadowlark/site-kit"}"#),
        ],
    );
    // A workspace object naming no packages, and a literal member it excludes, name no
    // package beyond the root's own.
    host.private(
        "otherhold/quietledger",
        &[
            (
                "package.json",
                r#"{"name": "ledger-ui-kit", "workspaces": {"nohoist": []}}"#,
            ),
            (
                "Cargo.toml",
                "[workspace]\nmembers = [\"legacy\"]\nexclude = [\"legacy\"]\n",
            ),
        ],
    );
    assert!(host.text("the ledger-ui-kit package", None).refused());
    for refused in [
        "meadowlark-engine",
        "meadowlark-cli",
        "meadowlark-py",
        "meadowlark-poetry",
        "meadowlark-web",
        "@meadowlark/site-kit",
        "site-kit",
    ] {
        assert!(
            host.text(refused, None).refused(),
            "{refused:?} must refuse"
        );
    }
    assert!(
        host.text("unlisted-crate", None).passed(),
        "an excluded member declares nothing"
    );

    // What the worktree says that nothing committed is never read: a package renamed
    // and not committed, and a declaration nobody added, change no verdict.
    std::fs::write(
        checkout.join("tools/meadowlark-cli/Cargo.toml"),
        "[package]\nname = \"renamed-in-the-worktree\"\n",
    )
    .expect("a dirty manifest");
    std::fs::write(
        checkout.join("private-terms.toml"),
        "schema_version = 1\nterms = [\"uncommittedterm\"]\n",
    )
    .expect("an untracked declaration");
    assert!(host.text("meadowlark-cli", None).refused());
    assert!(host.text("renamed-in-the-worktree", None).passed());
    assert!(host.text("uncommittedterm", None).passed());
}

#[test]
fn declared_terms_and_exceptions_narrow_or_drop_what_was_derived() {
    let host = Boundary::new("{publication: local-direct, approvals: none}");
    host.private(
        "hiddenco/stillwater",
        &[
            ("Cargo.toml", "[package]\nname = \"harborlight\"\n"),
            ("pyproject.toml", "[project]\nname = \"meadowlark-kit\"\n"),
            (
                "private-terms.toml",
                "schema_version = 1\nterms = [\"Lantern\", \"quietledger\"]\n\n\
                 [[exceptions]]\nterm = \"Lantern\"\naction = \"case-sensitive\"\n\n\
                 [[exceptions]]\nterm = \"quietledger\"\naction = \"drop\"\n\n\
                 [[exceptions]]\nterm = \"harborlight\"\naction = \"owner-name-only\"\n\n\
                 [[exceptions]]\nterm = \"meadowlark-kit\"\naction = \"whole-word\"\n",
            ),
        ],
    );
    // case-sensitive keeps the exception's own spelling and lets every other through.
    assert!(host.text("a Lantern lit", None).refused());
    assert!(host.text("a lantern lit", None).passed());
    // drop removes a declared rule entirely.
    assert!(host.text("quietledger", None).passed());
    // owner-name-only leaves the package to its qualified repository.
    assert!(host.text("harborlight", None).passed());
    assert!(host.text("hiddenco/stillwater", None).refused());
    // whole-word keeps a rule that was already a word as it was.
    assert!(host.text("the meadowlark-kit package", None).refused());
    assert!(host.text("meadowlark-kits", None).passed());
}

#[test]
fn a_malformed_ambiguous_or_unaimed_declaration_makes_the_check_unavailable_and_says_nothing_of_it()
{
    for (declaration, why) in [
        ("schema_version = 3\n", "a version this build does not read"),
        (
            "schema_version = 1\n[[replacements]]\nterm = \"quietharbor\"\nwith = \"a service\"\n",
            "a version-1 declaration carrying replacements",
        ),
        (
            "schema_version = 2\n[[replacements]]\nterm = \"quietharbor\"\nwith = \"a service\"\nreject = true\n",
            "a version-2 replacement that both replaces and rejects",
        ),
        (
            "schema_version = 2\nphrases = [\"\"]\n",
            "a version-2 declaration with an empty phrase",
        ),
        ("schema_version = 1\nterms = [\"\"]\n", "an empty term"),
        ("schema_version = 1\ntermz = []\n", "an unknown key"),
        (
            "schema_version = 1\n[[exceptions]]\nterm = \"quietharbor\"\naction = \"drop\"\n\
             [[exceptions]]\nterm = \"QuietHarbor\"\naction = \"whole-word\"\n",
            "two exceptions for one term",
        ),
        (
            "schema_version = 1\n[[exceptions]]\nterm = \"elsewhere\"\naction = \"drop\"\n",
            "an exception naming no term",
        ),
        (
            "schema_version = 1\n[[exceptions]]\nterm = \"hiddenco/quietharbor\"\naction = \"drop\"\n",
            "an exception naming the repository's own owner/name",
        ),
        ("not toml at all", "a document that does not parse"),
    ] {
        let host = Boundary::new("{publication: local-direct, approvals: none}");
        host.private(
            "hiddenco/quietharbor",
            &[("private-terms.toml", declaration)],
        );
        let checked = host.text("a generic example", None);
        assert!(checked.unavailable(), "{why}: {}", checked.stdout);
        assert_eq!(checked.code, 2, "{why}");
        assert!(
            checked.stderr.contains(
                "the public boundary check is unavailable: a private repository's committed \
                 manifests or term declaration could not be read"
            ),
            "{why}: {}",
            checked.stderr
        );
        // …and a destination that is not public is not a public write at all, so the
        // same broken declaration is never read for it.
        assert!(host
            .check("private", &json!({"text": ["hiddenco/quietharbor"]}))
            .passed());
    }

    // A manifest that does not parse, a member named literally whose manifest is not
    // committed, a member outside the repository, a workspace list that is not one,
    // and an exception naming an empty term are unreadable in the same way.
    for files in [
        vec![("Cargo.toml", "[package\nname = ")],
        vec![(
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/missing\"]\n",
        )],
        vec![
            ("Cargo.toml", "[workspace]\nmembers = [\"crates/empty\"]\n"),
            ("crates/empty/README.md", "no manifest here\n"),
        ],
        vec![("Cargo.toml", "[workspace]\nmembers = [\"../outside\"]\n")],
        vec![("Cargo.toml", "[workspace]\nmembers = \"crates\"\n")],
        vec![(
            "Cargo.toml",
            "[workspace]\nmembers = []\nexclude = \"crates\"\n",
        )],
        vec![("package.json", "{\"name\": ")],
        vec![("package.json", r#"{"workspaces": "packages"}"#)],
        vec![(
            "package.json",
            r#"{"workspaces": {"packages": "packages"}}"#,
        )],
        vec![("package.json", r#"{"workspaces": [7]}"#)],
        vec![(
            "private-terms.toml",
            "schema_version = 1\n[[exceptions]]\nterm = \" \"\naction = \"drop\"\n",
        )],
    ] {
        let host = Boundary::new("{publication: local-direct, approvals: none}");
        host.private("hiddenco/quietharbor", &files);
        assert!(host.text("anything", None).unavailable(), "{files:?}");
    }
}

#[test]
fn the_term_scope_selects_which_private_repositories_terms_come_from() {
    let host = Boundary::new("{publication: local-direct, approvals: none}");
    host.private("hiddenco/quietharbor", &[]);
    host.private("otherhold/meadowlark", &[]);
    let a = "github.com/hiddenco/quietharbor";
    let b = "github.com/otherhold/meadowlark";

    // A scope naming A refuses A and lets B's qualified name through.
    assert!(host.text("see hiddenco/quietharbor", Some(&[a])).refused());
    assert!(host.text("see otherhold/meadowlark", Some(&[a])).passed());
    // A scope may name an identity by any of its spellings.
    assert!(host
        .text(
            "see hiddenco/quietharbor",
            Some(&["https://github.com/hiddenco/quietharbor.git"])
        )
        .refused());
    // No scope is every registered private and unknown identity, so B refuses too.
    assert!(host.text("see otherhold/meadowlark", None).refused());
    // A scoped public identity contributes nothing.
    assert!(host
        .text(
            "see sample-owner/openwidget",
            Some(&["github.com/sample-owner/openwidget"])
        )
        .passed());

    // A third private identity whose committed manifest is malformed makes an
    // unscoped check unavailable, and an empty scope — which reads nothing — passes
    // the same output.
    host.private(
        "thirdkeep/stillwater",
        &[("Cargo.toml", "this is not a manifest = [")],
    );
    let unscoped = host.text("see hiddenco/quietharbor", None);
    assert!(unscoped.unavailable(), "{}", unscoped.stdout);
    let empty: &[&str] = &[];
    assert!(host.text("see hiddenco/quietharbor", Some(empty)).passed());
    // Scoped to it, the unreadable one is unavailable, never a pass; scoped away from
    // it, the others answer as before.
    assert!(host
        .text("generic", Some(&["github.com/thirdkeep/stillwater"]))
        .unavailable());
    assert!(host
        .text("see hiddenco/quietharbor", Some(&[a, b]))
        .refused());

    // A scoped identity that is not registered is unavailable, and the refusal does
    // not echo it.
    let unregistered = host.text("generic", Some(&["github.com/hiddenco/harborlight"]));
    assert!(unregistered.unavailable());
    assert!(unregistered
        .stderr
        .contains("a repository in its term scope is not registered"));
}

#[test]
fn an_unknown_or_local_only_repository_is_private_and_contributes_its_terms() {
    let host = Boundary::new("{publication: local-direct, approvals: none}");
    // The host will not say, so the identity stays unknown — which is private.
    host.world.host_visibility("hiddenco/quietharbor", "refuse");
    let checkout = host.repository("hiddenco/quietharbor", &[]);
    register(&host.world, &checkout, "hiddenco/quietharbor");
    assert!(host.text("hiddenco/quietharbor", None).refused());
    assert_eq!(
        host.registry()["identities"]["github.com/hiddenco/quietharbor"].get("visibility"),
        None,
        "nothing observed is recorded as nothing"
    );

    // A repository with no host at all — its origin a path — has no owner, and its
    // directory name and packages are its terms.
    let local = host.world.path("stillwater");
    std::fs::create_dir_all(&local).expect("a directory");
    host.world.git(&local, &["init", "-q", "-b", "main"]);
    std::fs::write(
        local.join("Cargo.toml"),
        "[package]\nname = \"harborlight\"\n",
    )
    .expect("a manifest");
    host.world.git(&local, &["add", "-A"]);
    host.world
        .git(&local, &["commit", "-q", "-m", "chore: init"]);
    let bare = host.world.bare_origin("stillwater-origin");
    host.world.git(
        &local,
        &["remote", "add", "origin", &bare.to_string_lossy()],
    );
    host.world
        .onevcs()
        .args(["register", &local.to_string_lossy()])
        .assert()
        .success();
    assert!(host.text("the harborlight crate", None).refused());
}

#[test]
fn a_registry_or_a_checkout_the_check_cannot_read_is_unavailable_and_never_a_pass() {
    let host = Boundary::new("{publication: local-direct, approvals: none}");
    // A repository with no commit yet has a name and nothing committed to read.
    host.world
        .host_visibility("hiddenco/quietharbor", "private");
    let empty = host.world.path("private-empty");
    std::fs::create_dir_all(&empty).expect("a directory");
    host.world.git(&empty, &["init", "-q", "-b", "main"]);
    register(&host.world, &empty, "hiddenco/quietharbor");
    assert!(host.text("see hiddenco/quietharbor", None).refused());
    assert!(host.text("a generic example", None).passed());

    // A private identity the registry holds whose checkout has since been removed, so
    // there is nothing committed to read it from.
    let gone = host.private("otherhold/meadowlark", &[]);
    std::fs::remove_dir_all(&gone).expect("the checkout removed");
    let path = host.world.home().join("registry.json");
    let checked = host.text("a generic example", None);
    assert!(checked.unavailable(), "{}", checked.stdout);
    let before_rules_check = std::fs::read_to_string(&path).expect("a registry");

    // A rules file that does not parse.
    std::fs::write(&path, &before_rules_check).expect("the registry back");
    configure_rules(&host.world, "version: 4\nrules: [\n");
    let checked = host.text("a generic example", None);
    assert!(checked
        .stderr
        .contains("the public boundary check is unavailable: the rules file could not be read"));
    configure_rules(
        &host.world,
        "version: 4\nrules: []\ndefault: {publication: local-direct, approvals: none}\n",
    );

    // A registry that does not parse at all.
    std::fs::write(&path, "{ not json").expect("a broken registry");
    let checked = host.text("a generic example", None);
    assert!(checked.unavailable());
    assert!(checked
        .stderr
        .contains("the public boundary check is unavailable: the registry could not be read"));
    // …while an empty scope reads nothing, and passes.
    let none: &[&str] = &[];
    assert!(host.text("a generic example", Some(none)).passed());
}

#[test]
fn inspect_answers_visibility_alone_refreshed_recorded_and_overridden() {
    let host = Boundary::new("{publication: local-direct, approvals: none}");
    host.private("hiddenco/quietharbor", &[]);

    // The public repository, refreshed from the host and recorded with when.
    let answer = host.refresh("github.com/sample-owner/openwidget");
    assert_eq!(answer.code, 0, "{}", answer.stderr);
    assert_eq!(answer.stdout.trim(), r#"{"visibility":"public"}"#);
    let recorded = &host.registry()["identities"]["github.com/sample-owner/openwidget"];
    assert_eq!(recorded["visibility"], "public");
    assert_eq!(recorded["observation"], "host");
    assert!(recorded["observed_at"]
        .as_str()
        .is_some_and(|at| at.ends_with('Z')));

    // Any spelling of a repository answers the same, and nothing about it is echoed.
    let answer = host.refresh("https://github.com/hiddenco/quietharbor.git");
    assert_eq!(answer.stdout.trim(), r#"{"visibility":"private"}"#);

    // The host changes its answer, and the next refresh records it.
    host.world
        .host_visibility("sample-owner/openwidget", "private");
    assert_eq!(
        host.refresh("openwidget").stdout.trim(),
        r#"{"visibility":"private"}"#
    );
    // A refresh that fails records unknown rather than keeping the last answer, and
    // unknown is private.
    host.world
        .host_visibility("sample-owner/openwidget", "refuse");
    assert_eq!(
        host.refresh("openwidget").stdout.trim(),
        r#"{"visibility":"unknown"}"#
    );
    let recorded = &host.registry()["identities"]["github.com/sample-owner/openwidget"];
    assert_eq!(recorded.get("visibility"), None, "{recorded}");
    assert_eq!(recorded.get("observed_at"), None, "{recorded}");

    // A rule's visibility wins, and the host is not asked over it.
    configure_rules(
        &host.world,
        "version: 4\nrules:\n  - match: {host: github.com, owner: sample-owner, name: openwidget}\n    \
         visibility: public\ndefault: {publication: local-direct, approvals: none}\n",
    );
    let asked = host.world.host_calls().len();
    assert_eq!(
        host.refresh("openwidget").stdout.trim(),
        r#"{"visibility":"public"}"#
    );
    assert_eq!(
        host.world.host_calls().len(),
        asked,
        "the host was asked over a rule"
    );
    assert_eq!(
        host.registry()["identities"]["github.com/sample-owner/openwidget"]["observation"],
        "override"
    );
    // A version 3 rules file cannot say it, and says so by name.
    configure_rules(
        &host.world,
        "version: 3\nrules:\n  - match: {owner: sample-owner}\n    visibility: public\n\
         default: {publication: local-direct, approvals: none}\n",
    );
    let refused = host.refresh("openwidget");
    assert_eq!(refused.code, 2);

    // A repository this host does not know is refused without echoing it.
    let unknown = host.refresh("hiddenco/harborlight");
    assert_eq!(unknown.code, 2);
    assert!(unknown.stdout.is_empty());
    assert!(
        !unknown.stderr.contains("harborlight"),
        "{}",
        unknown.stderr
    );

    // An input that is not the inspect shape is refused at the boundary.
    let output = host
        .world
        .onevcs()
        .args(["boundary", "inspect", "--input", "-", "--json"])
        .write_stdin(r#"{"repository": "openwidget", "terms": true}"#)
        .output()
        .expect("the binary runs");
    assert_eq!(output.status.code(), Some(2));
}

/// How many times the substituted host was asked a repository's visibility through
/// GitHub's GraphQL API.
fn graphql_visibility_reads(host: &Boundary) -> usize {
    host.world
        .host_calls()
        .iter()
        .filter(|call| call.starts_with("api graphql") && call.contains("{ visibility }"))
        .count()
}

/// The recorded real-`gh` read of `repository.visibility` (see
/// `tests/fixtures/graphql-recordings/README.md`): its argument vector, one argument a
/// line, and GitHub's answer.
fn recorded_visibility_read() -> (Vec<String>, Value) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/graphql-recordings");
    let args = std::fs::read_to_string(dir.join("printobserver-visibility.args"))
        .expect("the recorded argument vector");
    let answer = std::fs::read_to_string(dir.join("printobserver-visibility.json"))
        .expect("the recorded answer");
    (
        args.lines().map(str::to_owned).collect(),
        serde_json::from_str(&answer).expect("the recorded answer is JSON"),
    )
}

#[test]
fn the_substituted_gh_answers_the_visibility_read_as_github_does() {
    let host = Boundary::new("{publication: local-direct, approvals: none}");
    let (args, recorded) = recorded_visibility_read();
    crate::recorded_shape::conforms(&recorded).expect("the recording is GitHub's shape");
    // The values GitHub's schema gives a repository's visibility are exactly the three
    // the GitHub host reads: a fourth would be refused as an answer that does not say.
    assert_eq!(
        crate::recorded_shape::enum_values("RepositoryVisibility"),
        Some(
            ["INTERNAL", "PRIVATE", "PUBLIC"]
                .map(str::to_owned)
                .into_iter()
                .collect()
        )
    );
    for visibility in ["PUBLIC", "PRIVATE", "INTERNAL"] {
        host.world
            .host_graphql_visibility("nickderobertis/printobserver", visibility);
        let answered = std::process::Command::new(host.world.path("bin/gh"))
            .args(&args)
            .env("ONEVCS_FAKE_GH_STATE", host.world.path("gh-state"))
            .env("HOME", host.world.path(""))
            .output()
            .expect("the substituted host runs");
        assert!(answered.status.success(), "{visibility}: {answered:?}");
        let answer: Value = serde_json::from_slice(&answered.stdout).expect("a JSON answer");
        crate::recorded_shape::conforms(&answer)
            .unwrap_or_else(|why| panic!("{visibility}: {why}"));
        assert_eq!(answer["data"]["repository"]["visibility"], visibility);
    }
}

#[test]
fn inspect_answers_from_graphql_when_the_rest_quota_is_spent() {
    let host = Boundary::new("{publication: local-direct, approvals: none}");
    host.world
        .host_visibility("sample-owner/openwidget", "rate-limited:1792285566");
    for (graphql, answered) in [
        ("PUBLIC", "public"),
        ("PRIVATE", "private"),
        ("INTERNAL", "private"),
    ] {
        host.world
            .host_graphql_visibility("sample-owner/openwidget", graphql);
        let asked = graphql_visibility_reads(&host);
        let answer = host.refresh("github.com/sample-owner/openwidget");
        assert_eq!(answer.code, 0, "{graphql}: {}", answer.stderr);
        assert_eq!(
            answer.stdout.trim(),
            format!(r#"{{"visibility":"{answered}"}}"#),
            "{graphql}"
        );
        assert_eq!(graphql_visibility_reads(&host), asked + 1, "{graphql}");
        // What the binary sent is the read recorded against GitHub, byte for byte but
        // for the repository it names.
        let (recorded, _) = recorded_visibility_read();
        let sent = recorded
            .join(" ")
            .replace("owner=nickderobertis", "owner=sample-owner")
            .replace("name=printobserver", "name=openwidget");
        assert_eq!(
            host.world
                .host_calls()
                .iter()
                .rev()
                .find(|call| call.starts_with("api graphql")),
            Some(&sent),
            "{graphql}"
        );
        // Recorded exactly as a REST answer is: observed by the host, stamped now.
        let recorded = &host.registry()["identities"]["github.com/sample-owner/openwidget"];
        assert_eq!(recorded["visibility"], answered, "{graphql}: {recorded}");
        assert_eq!(recorded["observation"], "host", "{graphql}: {recorded}");
        assert!(
            recorded["observed_at"]
                .as_str()
                .is_some_and(|at| at.ends_with('Z')),
            "{graphql}: {recorded}"
        );
    }

    // A GraphQL answer that does not say, and a GraphQL refusal, are refused as the REST
    // read refuses one, and recorded unknown over the answer held before.
    for refused in ["fieldless", "refuse"] {
        host.world
            .host_graphql_visibility("sample-owner/openwidget", "PUBLIC");
        assert_eq!(
            host.refresh("openwidget").stdout.trim(),
            r#"{"visibility":"public"}"#
        );
        host.world
            .host_graphql_visibility("sample-owner/openwidget", refused);
        assert_eq!(
            host.refresh("openwidget").stdout.trim(),
            r#"{"visibility":"unknown"}"#,
            "{refused}"
        );
        let recorded = &host.registry()["identities"]["github.com/sample-owner/openwidget"];
        assert_eq!(recorded.get("visibility"), None, "{refused}: {recorded}");
        assert_eq!(recorded.get("observed_at"), None, "{refused}: {recorded}");
    }
}

#[test]
fn inspect_answers_unknown_and_records_nothing_when_neither_api_answers() {
    let host = Boundary::new("{publication: local-direct, approvals: none}");
    // The host said public, and that observation is recorded.
    assert_eq!(
        host.refresh("github.com/sample-owner/openwidget")
            .stdout
            .trim(),
        r#"{"visibility":"public"}"#
    );
    let recorded = host.registry()["identities"]["github.com/sample-owner/openwidget"].clone();
    assert_eq!(recorded["visibility"], "public");
    assert_eq!(recorded["observation"], "host");

    // Both of the host's allowances are spent: the recorded public is never answered in
    // place of a fresh one, and nothing is recorded over it.
    host.world
        .host_visibility("sample-owner/openwidget", "rate-limited:1792285566");
    host.world
        .host_graphql_visibility("sample-owner/openwidget", "rate-limited");
    let answer = host.refresh("openwidget");
    assert_eq!(answer.code, 0, "{}", answer.stderr);
    assert_eq!(answer.stdout.trim(), r#"{"visibility":"unknown"}"#);
    assert_eq!(graphql_visibility_reads(&host), 1);
    assert_eq!(
        host.registry()["identities"]["github.com/sample-owner/openwidget"],
        recorded,
        "the record moved"
    );
}

#[test]
fn inspect_takes_a_rest_refusal_as_the_answer_and_asks_graphql_nothing() {
    let host = Boundary::new("{publication: local-direct, approvals: none}");
    assert_eq!(
        host.refresh("github.com/sample-owner/openwidget")
            .stdout
            .trim(),
        r#"{"visibility":"public"}"#
    );
    // GraphQL would say public, and is not asked: a 404 is the host's answer.
    host.world
        .host_graphql_visibility("sample-owner/openwidget", "PUBLIC");
    for refusal in ["refuse", "forbidden"] {
        host.world
            .host_visibility("sample-owner/openwidget", refusal);
        let answer = host.refresh("openwidget");
        assert_eq!(answer.code, 0, "{refusal}: {}", answer.stderr);
        assert_eq!(
            answer.stdout.trim(),
            r#"{"visibility":"unknown"}"#,
            "{refusal}"
        );
        let recorded = &host.registry()["identities"]["github.com/sample-owner/openwidget"];
        assert_eq!(recorded.get("visibility"), None, "{refusal}: {recorded}");
        assert_eq!(recorded.get("observed_at"), None, "{refusal}: {recorded}");
    }
    assert_eq!(graphql_visibility_reads(&host), 0, "GraphQL was asked");
}

#[test]
fn check_takes_its_destination_from_the_flag_and_refuses_one_that_disagrees() {
    let host = Boundary::new("{publication: local-direct, approvals: none}");
    host.private("hiddenco/quietharbor", &[]);
    // A destination that is not public is never checked.
    for destination in ["private", "unknown"] {
        assert!(host
            .check(destination, &json!({"text": ["hiddenco/quietharbor"]}))
            .passed());
    }
    // The input may say it too, and must agree.
    assert!(host
        .check(
            "public",
            &json!({"destination": "public", "text": ["hiddenco/quietharbor"]})
        )
        .refused());
    let disagreeing = host.check(
        "public",
        &json!({"destination": "private", "text": ["hiddenco/quietharbor"]}),
    );
    assert_eq!(disagreeing.code, 2);
    // An unknown key is refused rather than read as nothing.
    assert_eq!(
        host.check("public", &json!({"texts": ["hiddenco/quietharbor"]}))
            .code,
        2
    );
    // A file works as stdin does.
    let input = host.world.path("input.json");
    std::fs::write(
        &input,
        json!({"text": ["hiddenco/quietharbor"]}).to_string(),
    )
    .expect("an input file");
    host.world
        .onevcs()
        .args([
            "boundary",
            "check",
            "--destination",
            "public",
            "--input",
            &input.to_string_lossy(),
        ])
        .assert()
        .code(1);
}

#[test]
fn the_schema_command_prints_the_checked_in_versioned_schemas() {
    let world = World::new();
    let output = world
        .onevcs()
        .args(["boundary", "schema", "--json"])
        .output()
        .expect("the binary runs");
    assert!(output.status.success());
    let printed: Value = serde_json::from_slice(&output.stdout).expect("JSON schemas");
    let golden: Value = serde_json::from_str(include_str!("../golden/boundary-schema-v4.json"))
        .expect("the golden is JSON");
    assert_eq!(
        printed, golden,
        "re-make crates/onevcs/tests/golden/boundary-schema-v4.json — and move \
         BOUNDARY_SCHEMA_VERSION if the shape moved"
    );
    assert_eq!(printed["schema_version"], 4);
    for path in [
        "/inspect/input",
        "/inspect/output",
        "/check/input",
        "/check/output",
        "/sanitize/input",
        "/sanitize/output",
        "/terms/input",
        "/terms/output",
    ] {
        assert!(printed.pointer(path).is_some(), "{path}");
    }
}

/// A workspace declaration in either supported manifest family.
fn workspace_files(family: usize, member: &str, exclude: Option<&str>) -> Vec<(String, String)> {
    if family == 0 {
        let exclusion = exclude
            .map(|value| format!("exclude = [{value:?}]\n"))
            .unwrap_or_default();
        vec![
            ("Cargo.toml".into(), format!("[package]\nname = \"root-secret-kit\"\n[workspace]\nmembers = [{member:?}, \"nested\"]\n{exclusion}")),
            ("nested/Cargo.toml".into(), "[package]\nname = \"nested-secret-kit\"\n".into()),
        ]
    } else {
        let packages = json!([member, "nested"]);
        let workspaces = if family == 1 {
            packages
        } else {
            json!({"packages": packages})
        };
        vec![
            (
                "package.json".into(),
                json!({"name": "@secret/root-secret-kit", "workspaces": workspaces}).to_string(),
            ),
            (
                "nested/package.json".into(),
                json!({"name": "@secret/nested-secret-kit"}).to_string(),
            ),
        ]
    }
}

#[test]
fn root_workspace_members_read_committed_terms_despite_dirty_files_and_symlinks() {
    for family in 0..3 {
        for member in [".", "./", "././"] {
            let host = Boundary::new("{publication: local-direct, approvals: none}");
            let files = workspace_files(family, member, None);
            let borrowed: Vec<_> = files
                .iter()
                .map(|(path, text)| (path.as_str(), text.as_str()))
                .collect();
            let checkout = host.private("hiddenco/meadowlark", &borrowed);
            let verify = || {
                assert!(host.text("a generic example", None).passed());
                for term in ["root-secret-kit", "nested-secret-kit"] {
                    assert!(
                        host.text(term, None).refused(),
                        "{family}: {member}: {term}"
                    );
                }
                assert!(host.text("replacement-only-kit", None).passed());
            };
            verify();
            for (path, _) in &files {
                std::fs::write(
                    checkout.join(path),
                    if family == 0 {
                        "[package]\nname = \"replacement-only-kit\"\n"
                    } else {
                        r#"{"name": "replacement-only-kit"}"#
                    },
                )
                .expect("a dirty manifest");
            }
            verify();
            let outside = host.repository(
                "otherhold/thirdkeep",
                &[
                    ("Cargo.toml", "[package]\nname = \"replacement-only-kit\"\n"),
                    ("package.json", r#"{"name": "replacement-only-kit"}"#),
                ],
            );
            std::fs::remove_dir_all(checkout.join("nested")).expect("remove worktree member");
            std::os::unix::fs::symlink(&outside, checkout.join("nested"))
                .expect("a worktree symlink");
            std::fs::remove_file(checkout.join(&files[0].0)).expect("remove root manifest");
            std::os::unix::fs::symlink(outside.join(&files[0].0), checkout.join(&files[0].0))
                .expect("a root manifest symlink");
            verify();
        }
    }
}

#[test]
fn unsafe_workspace_members_never_alias_the_committed_root() {
    for family in 0..3 {
        for member in ["", "..", "../outside", "outside", "/"] {
            let host = Boundary::new("{publication: local-direct, approvals: none}");
            let outside = host.repository(
                "otherhold/thirdkeep",
                &[
                    ("Cargo.toml", "[package]\nname = \"outside-secret-kit\"\n"),
                    ("package.json", r#"{"name": "outside-secret-kit"}"#),
                ],
            );
            let pattern = if member == "/" {
                outside.to_str().expect("a UTF-8 path")
            } else {
                member
            };
            let files = workspace_files(family, pattern, None);
            let borrowed: Vec<_> = files
                .iter()
                .map(|(path, text)| (path.as_str(), text.as_str()))
                .collect();
            let checkout = host.private("hiddenco/meadowlark", &borrowed);
            if member == "outside" {
                std::os::unix::fs::symlink(&outside, checkout.join("outside"))
                    .expect("an outside member");
                host.world.git(&checkout, &["add", "-A"]);
                host.world.git(
                    &checkout,
                    &["commit", "-q", "-m", "chore: declare symlink member"],
                );
            }
            assert!(
                host.text("a generic example", None).unavailable(),
                "{family}: {pattern}"
            );
        }
    }
}

#[test]
fn cargo_root_exclusion_uses_equivalent_current_directory_spelling() {
    let host = Boundary::new("{publication: local-direct, approvals: none}");
    let files = workspace_files(0, "././", Some("."));
    let borrowed: Vec<_> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    host.private("hiddenco/meadowlark", &borrowed);
    assert!(host.text("a generic example", None).passed());
    assert!(host.text("nested-secret-kit", None).refused());
    // Cargo's root package is derived independently of workspace membership.
    assert!(host.text("root-secret-kit", None).refused());
}

#[test]
fn python_root_names_remain_committed_without_uv_member_discovery() {
    let host = Boundary::new("{publication: local-direct, approvals: none}");
    let checkout = host.private("hiddenco/meadowlark", &[
        ("pyproject.toml", "[project]\nname = \"python-secret-kit\"\n[tool.poetry]\nname = \"poetry-secret-kit\"\n[tool.uv.workspace]\nmembers = [\"nested\"]\n"),
        ("nested/pyproject.toml", "[project]\nname = \"uv-undiscovered-kit\"\n"),
    ]);
    std::fs::write(checkout.join("pyproject.toml"), "[project]\nname = \"replacement-only-kit\"\n[tool.poetry]\nname = \"replacement-poetry-kit\"\n").expect("a dirty Python manifest");
    for term in ["python-secret-kit", "poetry-secret-kit"] {
        assert!(host.text(term, None).refused());
    }
    for term in [
        "replacement-only-kit",
        "replacement-poetry-kit",
        "uv-undiscovered-kit",
    ] {
        assert!(host.text(term, None).passed());
    }
}

#[test]
fn invalid_cargo_exclusions_make_the_boundary_unavailable() {
    for exclude in ["", "..", "../outside", "/outside"] {
        let host = Boundary::new("{publication: local-direct, approvals: none}");
        let files = workspace_files(0, ".", Some(exclude));
        let borrowed: Vec<_> = files
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str()))
            .collect();
        host.private("hiddenco/meadowlark", &borrowed);
        assert!(
            host.text("a generic example", None).unavailable(),
            "{exclude:?}"
        );
    }
}

#[test]
fn submodule_workspace_members_are_read_at_the_commit_their_gitlink_records() {
    let host = Boundary::new("{publication: local-direct, approvals: none}");
    let widgets = host.upstream(
        "driftmoss",
        &[("package.json", r#"{"name": "driftmoss-widgets"}"#)],
    );
    let kit = host.upstream(
        "cinderpath",
        &[("package.json", r#"{"name": "@cinderpath/cinderpath-kit"}"#)],
    );
    let engine = host.upstream(
        "lanternwheel",
        &[("Cargo.toml", "[package]\nname = \"lanternwheel-engine\"\n")],
    );
    // A submodule carrying members of its own and a submodule of its own.
    let inner = host.upstream(
        "inner",
        &[("package.json", r#"{"name": "cinderpath-inner"}"#)],
    );
    let outer = host.superproject(
        "upstream/outer",
        &[(
            "packages/tools/package.json",
            r#"{"name": "lanternwheel-tools"}"#,
        )],
        &[("inner", &inner)],
    );
    // A literal entry naming one submodule, a glob matching an ordinary directory and
    // another submodule, a glob inside a submodule, a literal submodule nested in
    // another, and a Cargo member naming a submodule.
    let checkout = host.superproject(
        "hiddenco/quietharbor",
        &[
            (
                "package.json",
                &json!({
                    "name": "harborlight-root",
                    "workspaces": [
                        "vendor/widgets",
                        "packages/*",
                        "vendor/outer/packages/*",
                        "vendor/outer/inner",
                    ],
                })
                .to_string(),
            ),
            (
                "packages/plain/package.json",
                r#"{"name": "harborlight-plain"}"#,
            ),
            ("Cargo.toml", "[workspace]\nmembers = [\"engine\"]\n"),
        ],
        &[
            ("vendor/widgets", &widgets),
            ("packages/linked", &kit),
            ("engine", &engine),
            ("vendor/outer", &outer),
        ],
    );
    host.register_private("hiddenco/quietharbor", &checkout);

    assert!(host.text("a generic example", None).passed());
    for refused in [
        "driftmoss-widgets",
        "@cinderpath/cinderpath-kit",
        "cinderpath-kit",
        "lanternwheel-engine",
        "harborlight-plain",
        "lanternwheel-tools",
        "cinderpath-inner",
    ] {
        assert!(
            host.text(&format!("built on {refused}"), None).refused(),
            "{refused:?} must refuse"
        );
    }
    let (code, stdout) = host.terms(&["github.com/hiddenco/quietharbor"]);
    assert_eq!(code, 0, "{stdout}");
    for term in ["driftmoss-widgets", "cinderpath-kit", "lanternwheel-engine"] {
        assert!(stdout.contains(term), "{term} in {stdout}");
    }

    // The submodule's worktree moved on to a commit renaming its package, which the
    // superproject never recorded: the recorded name is still the one read.
    let worktree = checkout.join("vendor/widgets");
    std::fs::write(
        worktree.join("package.json"),
        r#"{"name": "renamedmoss-widgets"}"#,
    )
    .expect("a renamed package");
    host.world
        .git(&worktree, &["commit", "-q", "-am", "chore: rename"]);
    assert!(host.text("built on driftmoss-widgets", None).refused());
    assert!(host.text("built on renamedmoss-widgets", None).passed());
}

#[test]
fn a_submodule_workspace_whose_recorded_commit_is_not_local_makes_the_check_unavailable() {
    let shapes = [
        (r#"["vendor/widgets"]"#, "vendor/widgets"),
        (r#"["packages/*"]"#, "packages/linked"),
    ];
    for (workspaces, path) in shapes {
        for uninitialized in [true, false] {
            let why = format!("{workspaces}, uninitialized: {uninitialized}");
            let host = Boundary::new("{publication: local-direct, approvals: none}");
            let widgets = host.upstream(
                "driftmoss",
                &[("package.json", r#"{"name": "driftmoss-widgets"}"#)],
            );
            let manifest = format!(r#"{{"name": "harborlight-root", "workspaces": {workspaces}}}"#);
            let checkout = host.superproject(
                "hiddenco/quietharbor",
                &[
                    ("package.json", &manifest),
                    (
                        "packages/plain/package.json",
                        r#"{"name": "harborlight-plain"}"#,
                    ),
                ],
                &[(path, &widgets)],
            );
            let registered = if uninitialized {
                host.uninitialized_clone(&checkout, "quietharbor")
            } else {
                host.record_unfetched_commit(&checkout, path, &widgets);
                checkout
            };
            host.register_private("hiddenco/quietharbor", &registered);

            let scope: &[&str] = &["github.com/hiddenco/quietharbor"];
            let checked = host.text("a generic example", Some(scope));
            assert!(checked.unavailable(), "{why}: {}", checked.stdout);
            assert!(
                checked
                    .stderr
                    .contains("the public boundary check is unavailable"),
                "{why}: {}",
                checked.stderr
            );
            let (code, stdout) = host.terms(scope);
            assert_eq!(code, 2, "{why}: {stdout}");
            assert_neutral(&stdout);
        }
    }

    // An excluded submodule is no member, so one that was never initialized — named
    // literally or matched by a glob — is never opened, and the rest is still read.
    let host = Boundary::new("{publication: local-direct, approvals: none}");
    let engine = host.upstream(
        "lanternwheel",
        &[("Cargo.toml", "[package]\nname = \"lanternwheel-engine\"\n")],
    );
    let checkout = host.superproject(
        "hiddenco/quietharbor",
        &[
            (
                "Cargo.toml",
                "[workspace]\nmembers = [\"engine\", \"engines/*\"]\n\
                 exclude = [\"engine\", \"engines/linked\"]\n",
            ),
            (
                "engines/plain/Cargo.toml",
                "[package]\nname = \"harborlight-plain\"\n",
            ),
        ],
        &[("engine", &engine), ("engines/linked", &engine)],
    );
    let clone = host.uninitialized_clone(&checkout, "quietharbor");
    host.register_private("hiddenco/quietharbor", &clone);
    assert!(host.text("a generic example", None).passed());
    assert!(host.text("built on harborlight-plain", None).refused());
}
