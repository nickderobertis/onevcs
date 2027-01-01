//! What the host says about repositories, asked once and kept for a day:
//! `onevcs::inspect_repositories`, `onevcs boundary inspect`, and what one process answers
//! from what another was told.
//!
//! A program linking this library is a process of its own, and what is kept is kept between
//! processes, so a journey here asks from this same test binary run again
//! ([`Host::ask_elsewhere`]) as readily as from the compiled `onevcs`.
//!
//! One journey writes the record the `boundary-question-github-requests` budget reads, at
//! `target/budget-records/boundary-question.json`. The threshold lives in the budget file
//! alone.

// llmlint: ignore-file[e2e_not_mocked] GitHub's answers — whether a repository is public,
// what a merge into it requires, and the ways it declines to say — are the one boundary an
// offline, credential-free gate cannot drive, and `world.rs`'s program answers them as `gh`.
// Its answers to the one question are held to GitHub's own recorded ones below. Everything
// else is real: the repositories, the registry, and every process asking.

#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;

use onevcs::host_query::RepositorySlug;
use onevcs::{
    InspectManyRequest, Providers, RepositoryInspection, RequiredChecksAnswer, Visibility,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use time::{Duration, OffsetDateTime};

use crate::library::stderr_of;
use crate::released_binary;
use crate::world::{configure_rules, inhabit, World};

const LOCAL: &str =
    "version: 4\nrules: []\ndefault: {publication: local-direct, approvals: none}\n";
const DAY: Duration = Duration::DAY;

/// What another process of this binary is asked, and where it writes what it was told.
const ASKS_ENV: &str = "ONEVCS_TEST_ASKS";
const TOLD_ENV: &str = "ONEVCS_TEST_TOLD";

/// What `inspect_repositories` answered about one repository, as another process hands it
/// over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Told {
    repository: String,
    visibility: Visibility,
    kept: bool,
    required: Option<String>,
}

impl From<RepositoryInspection> for Told {
    fn from(answer: RepositoryInspection) -> Told {
        Told {
            repository: answer.repository,
            visibility: answer.visibility,
            kept: answer.kept,
            required: answer.required_checks.map(|checks| spelled(&checks)),
        }
    }
}

/// What a merge requires, without the words a refusal is put in: the REST reads and the
/// question report one refusal differently, and nothing reads them.
fn spelled(answer: &RequiredChecksAnswer) -> String {
    match answer {
        RequiredChecksAnswer::NotHosted => "not hosted".to_owned(),
        RequiredChecksAnswer::Unreadable { .. } => "unreadable".to_owned(),
        RequiredChecksAnswer::Answered { base, checks } => format!(
            "{base}: {:?} without {:?}",
            checks.checks,
            checks.unconsulted.keys().collect::<Vec<_>>()
        ),
    }
}

fn identity(slug: &str) -> String {
    format!("github.com/{slug}")
}

/// A host with repositories registered and nothing known of any.
struct Host {
    world: World,
    origin: PathBuf,
}

impl Host {
    fn new() -> Host {
        let world = World::new();
        let origin = world.bare_origin("shared");
        world.install_fake_host(&origin);
        configure_rules(&world, LOCAL);
        Host { world, origin }
    }

    /// Register a clone as `slug`, while the host will not say anything about it, and then
    /// have the host say it is `visibility`.
    fn holds(&self, slug: &str, visibility: &str) {
        let checkout = self
            .world
            .clone_of(&self.origin, slug.rsplit('/').next().expect("a name"));
        crate::boundary::register(&self.world, &checkout, slug);
        self.world.host_visibility(slug, visibility);
    }

    /// Everything the host was asked, past the first `seen` calls.
    fn asked_since(&self, seen: usize) -> Vec<String> {
        self.world.host_calls().split_off(seen)
    }

    /// `onevcs boundary inspect` of `slug`: what it answered, and how many requests it took.
    fn inspect(&self, slug: &str, extra: &[&str]) -> (String, usize) {
        let seen = self.world.host_calls().len();
        let output = self
            .world
            .onevcs()
            .args(["boundary", "inspect", "--input", "-", "--json"])
            .args(extra)
            .write_stdin(json!({"repository": identity(slug)}).to_string())
            .output()
            .expect("the binary runs");
        assert!(output.status.success(), "{output:?}");
        let answer: Value = serde_json::from_slice(&output.stdout).expect("JSON");
        let visibility = answer["visibility"].as_str().expect("a visibility");
        (visibility.to_owned(), self.asked_since(seen).len())
    }

    /// `inspect_repositories`, called by another process: this test binary, running the one
    /// test that answers [`ASKS_ENV`]. The requests it took beside what it was told.
    fn ask_elsewhere(&self, repositories: &[String], flags: &str) -> (Vec<Told>, Vec<String>) {
        let seen = self.world.host_calls().len();
        let told = self.world.path("told.json");
        let mut process = Command::new(std::env::current_exe().expect("this test binary"));
        for (name, value) in self.world.onevcs_std().get_envs() {
            if let Some(value) = value {
                process.env(name, value);
            }
        }
        let output = process
            .args(["--exact", ASKING, "--nocapture"])
            .env(
                ASKS_ENV,
                json!({"repositories": repositories, "flags": flags}).to_string(),
            )
            .env(TOLD_ENV, &told)
            .output()
            .expect("another process");
        assert!(output.status.success(), "{output:?}");
        let text = std::fs::read(&told).expect("what it was told");
        std::fs::remove_file(&told).expect("one answer a process");
        (
            serde_json::from_slice(&text).expect("JSON"),
            self.asked_since(seen),
        )
    }

    /// What the registry holds of `slug`.
    fn recorded(&self, slug: &str) -> Value {
        let text = std::fs::read(self.world.home().join("registry.json")).expect("a registry");
        let registry: Value = serde_json::from_slice(&text).expect("JSON");
        registry["identities"][identity(slug)].clone()
    }

    // llmlint: ignore-block[tests_mirror_real_usage] an answer is kept for a day and the
    // binary has no clock to hand it, so only the moment in the record it wrote itself is
    // moved; the journeys hold it to writing that moment.
    /// Move the moment the host's answer about `slug` was recorded to `age` ago.
    fn answered_ago(&self, slug: &str, age: Duration) {
        let path = self.world.home().join("registry.json");
        let mut registry: Value =
            serde_json::from_slice(&std::fs::read(&path).expect("a registry")).expect("JSON");
        let at = OffsetDateTime::now_utc() - age;
        let recorded = &mut registry["identities"][identity(slug)]["observed_at"];
        assert!(recorded.is_string(), "nothing of {slug} is recorded");
        *recorded = json!(format!(
            "{}T{:02}:{:02}:{:02}.000Z",
            at.date(),
            at.hour(),
            at.minute(),
            at.second()
        ));
        std::fs::write(&path, registry.to_string()).expect("the registry");
    }
    // llmlint: ignore-end[tests_mirror_real_usage]
}

/// The test below that another process runs to ask.
const ASKING: &str =
    "boundary_questions::another_process_gives_the_same_visibility_for_a_day_and_asks_past_it";

/// Ask as the process that started this one says, where one did.
fn asked_by_another_process() -> bool {
    let Ok(asks) = std::env::var(ASKS_ENV) else {
        return false;
    };
    let asks: Value = serde_json::from_str(&asks).expect("JSON");
    let flags = asks["flags"].as_str().expect("flags");
    let told: Vec<Told> = ask(
        &Providers::real(),
        &serde_json::from_value::<Vec<String>>(asks["repositories"].clone()).expect("names"),
        flags,
    );
    let path = std::env::var(TOLD_ENV).expect("where to write it");
    std::fs::write(path, serde_json::to_vec(&told).expect("JSON")).expect("written");
    true
}

/// `inspect_repositories`, with the request's flags named in `flags`.
fn ask(providers: &Providers<'_>, repositories: &[String], flags: &str) -> Vec<Told> {
    onevcs::inspect_repositories(
        providers,
        &InspectManyRequest {
            repositories: repositories.to_vec(),
            required_checks: flags.contains("required"),
            refresh: flags.contains("refresh"),
        },
    )
    .expect("the repositories are answered")
    .into_iter()
    .map(Told::from)
    .collect()
}

fn told(slug: &str, visibility: Visibility, kept: bool) -> Told {
    Told {
        repository: identity(slug),
        visibility,
        kept,
        required: None,
    }
}

#[test]
fn another_process_gives_the_same_visibility_for_a_day_and_asks_past_it() {
    if asked_by_another_process() {
        return;
    }
    let host = Host::new();
    let (first, second) = ("sample-owner/first", "sample-owner/second");
    host.holds(first, "public");
    host.holds(second, "private");
    let both = [identity(first), identity(second)];

    // One process asks about both at once, and what GitHub said is recorded with when.
    let (answers, asked) = host.ask_elsewhere(&both, "");
    assert_eq!(
        answers,
        [
            told(first, Visibility::Public, false),
            told(second, Visibility::Private, false)
        ]
    );
    assert_eq!(asked.len(), 1, "{asked:?}");
    for (slug, visibility) in [(first, "public"), (second, "private")] {
        let recorded = host.recorded(slug);
        assert_eq!(recorded["visibility"], visibility);
        assert_eq!(recorded["observation"], "host");
        assert!(recorded["observed_at"].is_string(), "{recorded}");
    }

    // Both change on the host. Until the day ends every process says what it said, the
    // command's and a linking program's alike, in both directions.
    host.world.host_visibility(first, "private");
    host.world.host_visibility(second, "public");
    for age in [Duration::ZERO, DAY - Duration::minutes(5)] {
        host.answered_ago(first, age);
        host.answered_ago(second, age);
        let (answers, asked) = host.ask_elsewhere(&both, "");
        assert_eq!(
            answers,
            [
                told(first, Visibility::Public, true),
                told(second, Visibility::Private, true)
            ],
            "{age}"
        );
        assert!(asked.is_empty(), "{age}: {asked:?}");
        assert_eq!(host.inspect(first, &[]), ("public".to_owned(), 0), "{age}");
    }

    // Past it, GitHub is asked again — about the one that lapsed alone — and answered from.
    host.answered_ago(first, DAY + Duration::minutes(5));
    let (answers, asked) = host.ask_elsewhere(&both, "");
    assert_eq!(
        answers,
        [
            told(first, Visibility::Private, false),
            told(second, Visibility::Private, true)
        ]
    );
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(!asked[0].contains("\"second\""), "{asked:?}");
    host.answered_ago(second, DAY + Duration::minutes(5));
    assert_eq!(host.inspect(second, &[]), ("public".to_owned(), 1));
    assert_eq!(host.inspect(second, &[]), ("public".to_owned(), 0));
}

#[test]
fn only_an_answer_the_host_gave_is_used_again() {
    let host = Host::new();
    inhabit(&host.world);
    let slug = "sample-owner/widget";
    host.holds(slug, "public");
    let one = [identity(slug)];
    let asks = || {
        let seen = host.world.host_calls().len();
        let answer = ask(&Providers::real(), &one, "").remove(0);
        (answer, host.asked_since(seen).len())
    };
    let heard = |visibility, kept| told(slug, visibility, kept);

    // An unknown nobody has asked about; a refusal, by either name GitHub gives one; an
    // answer that does not say; and a part of the question GitHub failed to answer. Each is
    // private to its caller, and each is asked about again.
    for (word, recorded) in [
        ("refuse", true),
        ("forbidden", true),
        ("fieldless", true),
        ("server-error", false),
    ] {
        host.world.host_visibility(slug, "public");
        assert_eq!(asks(), (heard(Visibility::Public, false), 1), "{word}");
        host.world.host_visibility(slug, word);
        host.answered_ago(slug, DAY + Duration::minutes(5));
        assert_eq!(asks(), (heard(Visibility::Unknown, false), 1), "{word}");
        // A refusal is recorded as unknown; a request nobody answered records nothing.
        let held = host.recorded(slug);
        assert_eq!(held.get("visibility").is_none(), recorded, "{word}: {held}");
        assert_eq!(asks(), (heard(Visibility::Unknown, false), 1), "{word}");
        assert_eq!(host.inspect(slug, &[]).0, "unknown", "{word}");
        host.world.host_visibility(slug, "public");
        assert_eq!(asks(), (heard(Visibility::Public, false), 1), "{word}");
        host.answered_ago(slug, DAY + Duration::minutes(5));
    }

    // The whole question unanswered.
    host.world
        .host_does_not_answer("api graphql", "unreachable:1");
    assert_eq!(asks(), (heard(Visibility::Unknown, false), 1));
    assert_eq!(asks(), (heard(Visibility::Public, false), 1));

    // An answer dated after now is one whose age nobody can say.
    host.answered_ago(slug, -Duration::HOUR);
    assert_eq!(asks(), (heard(Visibility::Public, false), 1));

    // What a rule said is recorded, and is no answer of the host's once the rule is gone.
    host.world.host_visibility(slug, "private");
    configure_rules(&host.world, declaring("public"));
    assert_eq!(asks(), (heard(Visibility::Public, false), 0));
    assert_eq!(host.recorded(slug)["observation"], "override");
    configure_rules(&host.world, LOCAL);
    assert_eq!(asks(), (heard(Visibility::Private, false), 1));
}

/// Rules declaring every repository of `sample-owner` `visibility`.
fn declaring(visibility: &str) -> String {
    format!(
        "version: 4\nrules:\n  - match: {{host: github.com, owner: sample-owner}}\n    \
         visibility: {visibility}\ndefault: {{publication: local-direct, approvals: none}}\n"
    )
}

/// What the host holds of one repository.
struct Stated {
    slug: &'static str,
    visibility: &'static str,
    /// The checks its rulesets and its classic protection require.
    rulesets: &'static [&'static str],
    classic: &'static [&'static str],
    /// What this credential is not told.
    how: &'static str,
}

/// The eight repositories the one question is held to the separate reads over. One cannot
/// be read, and one is not there.
const EIGHT: [Stated; 8] = [
    Stated {
        slug: "sample-owner/plain",
        visibility: "public",
        rulesets: &[],
        classic: &[],
        how: "",
    },
    Stated {
        slug: "sample-owner/ruled",
        visibility: "private",
        rulesets: &["gate", "check (ubuntu-latest)"],
        classic: &[],
        how: "",
    },
    Stated {
        slug: "sample-owner/classic",
        visibility: "internal",
        rulesets: &[],
        classic: &["lint", "test"],
        how: "",
    },
    Stated {
        slug: "sample-owner/layered",
        visibility: "public",
        rulesets: &["gate"],
        classic: &["gate", "deny"],
        how: "",
    },
    Stated {
        slug: "sample-owner/hidden",
        visibility: "public",
        rulesets: &["gate"],
        classic: &["deny"],
        how: "classic-hidden",
    },
    Stated {
        slug: "sample-owner/withheld",
        visibility: "private",
        rulesets: &[],
        classic: &["deny"],
        how: "classic-forbidden",
    },
    Stated {
        slug: "sample-owner/unreadable",
        visibility: "forbidden",
        rulesets: &["gate"],
        classic: &[],
        how: "rulesets-refused",
    },
    Stated {
        slug: "sample-owner/gone",
        visibility: "missing",
        rulesets: &[],
        classic: &[],
        how: "missing",
    },
];

fn eight(host: &Host) -> Vec<String> {
    for Stated {
        slug,
        visibility,
        rulesets,
        classic,
        how,
    } in EIGHT
    {
        host.holds(slug, visibility);
        host.world.host_merge_requires(slug, rulesets, classic, how);
    }
    EIGHT.iter().map(|one| identity(one.slug)).collect()
}

#[test]
fn eight_repositories_asked_at_once_are_answered_as_the_separate_reads_answer_them() {
    let host = Host::new();
    inhabit(&host.world);
    let names = eight(&host);

    let seen = host.world.host_calls().len();
    let answers = ask(&Providers::real(), &names, "required");
    assert_eq!(host.asked_since(seen).len(), 1);
    assert_eq!(host.recorded(EIGHT[0].slug)["observation"], "host");

    // The separate reads: `boundary inspect` of each, and the gate audit's required checks.
    let audited = onevcs::repositories(&Providers::real(), onevcs::GateAudit::Asked)
        .expect("the audited listing");
    for (Stated { slug, .. }, answer) in EIGHT.iter().zip(&answers) {
        let (visibility, _) = host.inspect(slug, &["--refresh"]);
        assert_eq!(json!(answer.visibility), json!(visibility), "{slug}");
        assert!(!answer.kept, "{slug}");
        let separate = audited
            .iter()
            .find(|repository| repository.identity == identity(slug))
            .and_then(|repository| repository.required_checks.as_ref())
            .map(spelled);
        assert_eq!(answer.required, separate, "{slug}");
    }
    // …and the separate reads are not all one answer, so the agreement says something.
    let spelled: Vec<_> = answers
        .iter()
        .map(|answer| {
            (
                answer.visibility,
                answer.required.as_deref().expect("asked"),
            )
        })
        .collect();
    assert_eq!(
        spelled,
        [
            (Visibility::Public, "main: {} without []"),
            (
                Visibility::Private,
                "main: {\"check (ubuntu-latest)\", \"gate\"} without []"
            ),
            (Visibility::Private, "main: {\"lint\", \"test\"} without []"),
            (Visibility::Public, "main: {\"deny\", \"gate\"} without []"),
            (
                Visibility::Public,
                "main: {\"gate\"} without [BranchProtection]"
            ),
            (Visibility::Private, "main: {} without [BranchProtection]"),
            (Visibility::Unknown, "unreadable"),
            (Visibility::Unknown, "unreadable"),
        ]
    );

    // What a merge requires is asked at every ask, its visibility kept all the while.
    let (plain, _) = names.split_at(1);
    for required in ["added-since", "moved-again"] {
        host.world
            .host_merge_requires(EIGHT[0].slug, &[required], &[], "");
        let seen = host.world.host_calls().len();
        let answer = ask(&Providers::real(), plain, "required").remove(0);
        let asked = host.asked_since(seen);
        assert!(answer.kept && answer.visibility == Visibility::Public);
        assert_eq!(
            answer.required,
            Some(format!("main: {{{required:?}}} without []"))
        );
        assert_eq!(asked.len(), 1, "{asked:?}");
        assert!(!asked[0].contains("{ visibility }"), "{asked:?}");
    }
}

#[test]
fn each_repository_is_answered_as_it_was_asked_and_none_fails_another() {
    let host = Host::new();
    inhabit(&host.world);
    let slug = "sample-owner/widget";
    host.holds(slug, "public");
    host.world.host_merge_requires(slug, &["gate"], &[], "");
    let local = host.world.clone_of(&host.origin, "unhosted");
    onevcs::register_checkout(&local, None).expect("a repository with no host");

    // A name registration takes and GitHub could not hold.
    let unusable = host.world.clone_of(&host.origin, "unusable");
    crate::boundary::register(&host.world, &unusable, "sample-owner/wid+get");

    // The same repository by key, alias, URL and path; one with no host; one never
    // registered; the unusable name.
    let asked: Vec<String> = [
        identity(slug),
        "widget".to_owned(),
        "https://github.com/sample-owner/widget.git".to_owned(),
        host.world.path("widget").to_string_lossy().into_owned(),
        "unhosted".to_owned(),
        "never-registered".to_owned(),
        identity("sample-owner/wid+get"),
    ]
    .to_vec();
    let seen = host.world.host_calls().len();
    let answers = ask(&Providers::real(), &asked, "required");
    assert_eq!(
        host.asked_since(seen).len(),
        1,
        "one repository, asked once"
    );
    assert_eq!(
        answers
            .iter()
            .map(|one| &one.repository)
            .collect::<Vec<_>>(),
        asked.iter().collect::<Vec<_>>()
    );
    for answer in &answers[..4] {
        assert_eq!(answer.visibility, Visibility::Public);
        assert_eq!(
            answer.required.as_deref(),
            Some("main: {\"gate\"} without []")
        );
    }
    for (answer, required) in answers[4..]
        .iter()
        .zip(["not hosted", "unreadable", "unreadable"])
    {
        assert_eq!(answer.visibility, Visibility::Unknown);
        assert_eq!(answer.required.as_deref(), Some(required));
        assert!(!answer.kept);
    }

    // No repository the host could say anything about, or none at all: nothing is asked.
    let seen = host.world.host_calls().len();
    assert!(ask(&Providers::real(), &[], "required refresh").is_empty());
    ask(&Providers::real(), &asked[4..], "required refresh");
    assert!(host.asked_since(seen).is_empty());

    // What GitHub says that this build cannot read as what a merge requires is unreadable,
    // never nothing required.
    for how in [
        "rulesets-unnamed",
        "more-rules",
        "no-default-branch",
        "nameless-branch",
        "ruleless-branch",
    ] {
        host.world.host_merge_requires(slug, &["gate"], &[], how);
        let answer = ask(&Providers::real(), &asked[..1], "required").remove(0);
        assert_eq!(answer.visibility, Visibility::Public, "{how}");
        assert_eq!(answer.required.as_deref(), Some("unreadable"), "{how}");
    }
    // So is a question that got no answer, which leaves a kept visibility standing.
    host.world
        .host_does_not_answer("api graphql", "rate-limited:4102444800");
    let answer = ask(&Providers::real(), &asked[..1], "required").remove(0);
    assert!(answer.kept && answer.visibility == Visibility::Public);
    assert_eq!(answer.required.as_deref(), Some("unreadable"));
}

#[test]
fn a_rule_wins_and_a_refresh_changes_what_the_next_process_answers() {
    let host = Host::new();
    let slug = "sample-owner/widget";
    host.holds(slug, "public");
    let one = [identity(slug)];
    assert_eq!(host.inspect(slug, &[]), ("public".to_owned(), 1));

    // A person makes it private and says so to this host, by the command…
    host.world.host_visibility(slug, "private");
    assert_eq!(host.inspect(slug, &[]), ("public".to_owned(), 0));
    assert_eq!(
        host.inspect(slug, &["--refresh"]),
        ("private".to_owned(), 1)
    );
    let (answers, asked) = host.ask_elsewhere(&one, "");
    assert_eq!(answers, [told(slug, Visibility::Private, true)]);
    assert!(asked.is_empty(), "{asked:?}");

    // …and public again, by the library.
    host.world.host_visibility(slug, "public");
    let (answers, asked) = host.ask_elsewhere(&one, "refresh");
    assert_eq!(answers, [told(slug, Visibility::Public, false)]);
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(host.inspect(slug, &[]), ("public".to_owned(), 0));

    // A refresh nobody answers says unknown, and the answer kept before it stands.
    host.world
        .host_does_not_answer("api graphql", "server-error:1");
    let (answers, _) = host.ask_elsewhere(&one, "refresh");
    assert_eq!(answers, [told(slug, Visibility::Unknown, false)]);
    assert_eq!(host.inspect(slug, &[]), ("public".to_owned(), 0));

    // A rule's visibility is the answer whatever is kept and however it is asked, is
    // recorded as an override, and is no kept answer: nobody need ask about it again.
    configure_rules(&host.world, declaring("private"));
    for flags in ["", "refresh"] {
        let (answers, asked) = host.ask_elsewhere(&one, flags);
        assert_eq!(answers, [told(slug, Visibility::Private, false)], "{flags}");
        assert!(asked.is_empty(), "{asked:?}");
    }
    assert_eq!(host.recorded(slug)["observation"], "override");
    assert_eq!(
        host.inspect(slug, &["--refresh"]),
        ("private".to_owned(), 0)
    );
}

#[test]
fn a_publication_asks_the_host_over_a_fresh_kept_answer() {
    let host = crate::boundary::Boundary::with_private(&[]);
    let slug = "sample-owner/openwidget";
    // The kept answer says private, less than a day old; the repository is public by now.
    host.world.host_visibility(slug, "private");
    let inspect = |extra: &[&str]| {
        let output = host
            .world
            .onevcs()
            .args(["boundary", "inspect", "--input", "-"])
            .args(extra)
            .write_stdin(json!({"repository": identity(slug)}).to_string())
            .output()
            .expect("the binary runs");
        String::from_utf8(output.stdout).expect("UTF-8")
    };
    assert!(inspect(&["--refresh"]).contains("private"));
    host.world.host_visibility(slug, "public");
    assert!(inspect(&[]).contains("private"), "the kept answer is fresh");

    let (token, worktree) = host.session("leaks");
    host.world.commit_file(
        &worktree,
        "notes.md",
        "ported from quietharbor-core\n",
        "docs: add the notes",
    );
    let before = host.origin_refs();
    let output = host.publish(&token, &[]);
    host.refused(&output, "an added line", &before, "the host says public");
    // What the publication heard is what the next command says.
    assert!(inspect(&[]).contains("public"));
}

/// A host whose implementer wrapped another and forwarded only the one repository's host.
struct Unforwarding<'a>(&'a dyn onevcs::Hosting);

impl onevcs::Hosting for Unforwarding<'_> {
    fn for_repo(&self, slug: &str) -> onevcs::Result<Box<dyn onevcs::RemoteHost>> {
        self.0.for_repo(slug)
    }
}

/// A host that answers about fewer repositories than it was asked about.
struct Miscounting<'a>(&'a dyn onevcs::Hosting);

impl onevcs::Hosting for Miscounting<'_> {
    fn for_repo(&self, slug: &str) -> onevcs::Result<Box<dyn onevcs::RemoteHost>> {
        self.0.for_repo(slug)
    }

    fn ask_together(
        &self,
        visibility_of: &[RepositorySlug],
        required_checks_of: &[RepositorySlug],
    ) -> onevcs::Result<(Vec<onevcs::Result<Visibility>>, Vec<RequiredChecksAnswer>)> {
        self.0.ask_together(&visibility_of[1..], required_checks_of)
    }
}

#[test]
fn a_host_that_cannot_be_asked_at_once_is_asked_in_turn_and_says_so() {
    let host = Host::new();
    inhabit(&host.world);
    let names = eight(&host);
    let real = Providers::real();

    let mut answers = Vec::new();
    let warned = stderr_of(|| answers = ask(&real, &names, "required refresh"));
    assert!(!warned.contains("one at a time"), "{warned}");

    let unforwarding = Unforwarding(real.hosting);
    let wrapped = Providers {
        vcs: real.vcs,
        hosting: &unforwarding,
    };
    let seen = host.world.host_calls().len();
    let mut in_turn = Vec::new();
    let warned = stderr_of(|| in_turn = ask(&wrapped, &names, "required refresh"));
    assert_eq!(in_turn, answers);
    assert!(
        host.asked_since(seen).len() > names.len(),
        "each was asked about on its own"
    );
    assert!(
        warned.contains("asked about 8 repositories one at a time")
            && warned.contains("must forward it"),
        "{warned}"
    );
    // What it was told is kept all the same, and nothing is said where nothing is asked.
    let warned = stderr_of(|| {
        let kept = ask(&wrapped, &names[..1], "");
        assert!(kept[0].kept);
    });
    assert_eq!(warned, "");

    // An answer that does not say which repository it is about is nobody's answer.
    let miscounting = Miscounting(real.hosting);
    let wrapped = Providers {
        vcs: real.vcs,
        hosting: &miscounting,
    };
    for answer in ask(&wrapped, &names, "required refresh") {
        assert_eq!(answer.visibility, Visibility::Unknown);
        assert_eq!(answer.required.as_deref(), Some("unreadable"));
    }
}

// llmlint: ignore[expensive_tests_stay_behind_their_own_edge,external_service_suite_stays_out_of_the_affected_tier] what it holds is that this build and the release other processes on a host are running share one registry, which any change to the crate can break, so it runs for each; it takes about a second, and its one download is a pinned public wheel kept in `target/`, asked of no account or credential.
#[test]
fn the_oldest_running_release_reads_and_writes_the_registry_answers_are_kept_in() {
    let host = crate::boundary::Boundary::with_private(&[]);
    let released = released_binary::oldest_running();
    let (public, private) = ("sample-owner/openwidget", "hiddenco/quietharbor");
    let run = |older: bool, args: &[&str], input: Value| {
        let mut command = host.world.onevcs_std();
        if older {
            let current = command;
            command = Command::new(&released);
            command
                .env_clear()
                .envs(current.get_envs().filter_map(|(k, v)| Some((k, v?))))
                .current_dir(host.world.path(""));
        }
        let output = assert_cmd::Command::from_std(command)
            .args(args)
            .write_stdin(input.to_string())
            .output()
            .expect("onevcs runs");
        let stdout = String::from_utf8(output.stdout).expect("UTF-8");
        (stdout.trim().to_owned(), output.status.code())
    };
    let inspect = |older, slug| {
        let asked = json!({"repository": identity(slug)});
        run(older, &["boundary", "inspect", "--input", "-"], asked).0
    };
    // Whether a check of `text` refuses, which the recorded visibility of the repository
    // whose name it is decides with nobody asked.
    let refuses = |older, text: &str| {
        let seen = host.world.host_calls().len();
        let (_, code) = run(
            older,
            &[
                "boundary",
                "check",
                "--destination",
                "public",
                "--input",
                "-",
            ],
            json!({"text": [text]}),
        );
        assert_eq!(host.world.host_calls().len(), seen, "the host was asked");
        code == Some(1)
    };
    assert_eq!(
        run(true, &["--version"], json!(null)).0,
        format!("onevcs {}", released_binary::OLDEST_RUNNING)
    );

    // This build keeps an answer about each, and the release reads them: a private
    // repository's name refuses, and a public one's does not.
    assert!(inspect(false, public).contains("public"));
    assert!(inspect(false, private).contains("private"));
    for older in [false, true] {
        assert!(refuses(older, "see quietharbor"), "older: {older}");
        assert!(!refuses(older, "see openwidget"), "older: {older}");
    }

    // The release asks the host and records what it says; this build answers from that.
    host.world.host_visibility(private, "public");
    host.world.host_visibility(public, "private");
    assert!(inspect(true, private).contains("public"));
    assert!(inspect(true, public).contains("private"));
    let seen = host.world.host_calls().len();
    assert!(inspect(false, private).contains("public"));
    assert!(inspect(false, public).contains("private"));
    assert_eq!(host.world.host_calls().len(), seen, "the host was asked");
    for older in [false, true] {
        assert!(!refuses(older, "see quietharbor"), "older: {older}");
        assert!(refuses(older, "see openwidget"), "older: {older}");
    }
}

/// The recorded question about several repositories and GitHub's answer to it (see
/// `tests/fixtures/graphql-recordings/README.md`).
const RECORDED: &str = "several-repositories";

#[test]
fn the_one_question_is_the_recorded_one_and_the_substituted_host_answers_it_as_github_does() {
    let host = Host::new();
    inhabit(&host.world);
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/graphql-recordings");
    let read = |name: String| std::fs::read_to_string(directory.join(name)).expect("a recording");

    // GitHub's own answer, served to the question this build sends, byte for byte.
    let slugs = [
        "cli/cli",
        "nickderobertis/no-such-repository",
        "nickderobertis/onevcs",
        "pydantic/pydantic",
    ];
    for slug in slugs {
        host.holds(slug, "missing");
    }
    std::fs::write(
        host.world.path("bin/replay"),
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$0.asked\"\ncat \"$RECORDING\"\nexit 1\n",
    )
    .expect("a program");
    let replay = host.world.path("bin/replay");
    std::fs::set_permissions(&replay, std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .expect("executable");
    std::env::set_var("RECORDING", directory.join(format!("{RECORDED}.json")));
    std::env::set_var("ONEVCS_GH", &replay);
    let names = slugs.map(identity);
    let answers = ask(&Providers::real(), &names, "required");
    let asked = std::fs::read_to_string(host.world.path("bin/replay.asked")).expect("asked");
    assert_eq!(asked, read(format!("{RECORDED}.args")));
    assert_eq!(
        answers.iter().map(|one| one.visibility).collect::<Vec<_>>(),
        [
            Visibility::Public,
            Visibility::Unknown,
            Visibility::Public,
            Visibility::Public
        ]
    );
    assert_eq!(
        answers[0].required.as_deref(),
        Some("trunk: {} without [BranchProtection]"),
        "GitHub hides another owner's classic protection without saying so"
    );
    assert_eq!(answers[1].required.as_deref(), Some("unreadable"));
    let required = answers[2].required.as_deref().expect("asked");
    assert!(
        required.contains("\"gate\"") && required.ends_with("without []"),
        "{required}"
    );
    assert_eq!(
        answers[3].required.as_deref(),
        Some("main: {\"check\"} without [BranchProtection]")
    );

    // The substituted host answers the same question in the same shape.
    for (slug, visibility, how) in [
        (slugs[0], "public", "classic-hidden"),
        (slugs[2], "public", ""),
        (slugs[3], "public", "classic-hidden"),
    ] {
        host.world.host_visibility(slug, visibility);
        host.world
            .host_merge_requires(slug, &["gate"], &["deny"], how);
    }
    let served = Command::new(host.world.path("bin/gh"))
        .args(read(format!("{RECORDED}.args")).lines())
        .env("ONEVCS_FAKE_GH_STATE", host.world.path("gh-state"))
        .output()
        .expect("the substituted host runs");
    assert!(!served.status.success(), "one of the four is not there");
    let served: Value = serde_json::from_slice(&served.stdout).expect("JSON");
    crate::recorded_shape::conforms(&served).expect("GitHub's shape");
}

/// The repositories and processes the budget's day is counted over.
const REPOSITORIES: usize = 8;
const PROCESSES: usize = 4;

/// The record `crates/onevcs/scripts/boundary-question-requests-budget.mjs` reads, and
/// nothing else writes.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u32,
    build: Build,
    /// Repositories each process asked about.
    repositories: u64,
    /// The requests GitHub was sent by each process, in the order they ran.
    requests_by_process: Vec<u64>,
}

/// What the record was produced from: a digest of every input that decides it.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Build {
    source_sha256: String,
}

/// The inputs whose content decides the record, as the reader lists them too.
const SOURCE_INPUTS: [&str; 3] = [
    "crates/onevcs/src",
    "crates/onevcs/tests/fixtures/gh",
    "crates/onevcs/tests/e2e/boundary_questions.rs",
];

#[test]
fn the_boundary_question_record_schema_is_the_one_its_reader_validates_against() {
    let mut schema = serde_json::to_value(schemars::schema_for!(Record)).expect("a schema");
    schema["x-workload"] = json!({
        "repositories": REPOSITORIES,
        "processes": PROCESSES,
        "source_inputs": SOURCE_INPUTS,
    });
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("scripts/boundary-question-requests-budget.schema.json");
    let checked: Value =
        serde_json::from_slice(&std::fs::read(&path).expect("the checked schema")).expect("JSON");
    assert_eq!(
        schema, checked,
        "the producer and its reader share one schema; regenerate \
         crates/onevcs/scripts/boundary-question-requests-budget.schema.json from this type"
    );
}

#[test]
fn a_day_of_processes_asking_about_eight_repositories_is_counted_for_its_budget() {
    let host = Host::new();
    let names: Vec<String> = (1..=REPOSITORIES)
        .map(|at| {
            let slug = format!("sample-owner/widget-{at}");
            host.holds(&slug, if at % 2 == 0 { "private" } else { "public" });
            host.world.host_merge_requires(&slug, &["gate"], &[], "");
            assert!(host.recorded(&slug).get("visibility").is_none());
            identity(&slug)
        })
        .collect();

    let requests_by_process: Vec<u64> = (0..PROCESSES)
        .map(|at| {
            let (answers, asked) =
                host.ask_elsewhere(&names, if at == 0 { "required" } else { "" });
            assert!(answers.iter().all(|one| !one.visibility.is_unknown()));
            assert!(answers
                .iter()
                .all(|one| one.required.is_some() == (at == 0)));
            asked.len() as u64
        })
        .collect();

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let record = Record {
        version: 1,
        build: Build {
            source_sha256: source_fingerprint(&root),
        },
        repositories: REPOSITORIES as u64,
        requests_by_process,
    };
    let directory = root.join("target/budget-records");
    std::fs::create_dir_all(&directory).expect("a telemetry directory");
    std::fs::write(
        directory.join("boundary-question.json"),
        serde_json::to_vec_pretty(&record).expect("a record"),
    )
    .expect("the record is written");
}

/// The digest of `[[path, sha256], …]` over every file under the inputs, sorted by path —
/// what the reader computes from the tree it reads the record in.
fn source_fingerprint(root: &Path) -> String {
    fn walk(root: &Path, relative: &str, files: &mut Vec<String>) {
        let path = root.join(relative);
        if path.is_dir() {
            for entry in std::fs::read_dir(&path).expect("an input directory") {
                let name = entry.expect("an entry").file_name();
                walk(
                    root,
                    &format!("{relative}/{}", name.to_string_lossy()),
                    files,
                );
            }
        } else {
            files.push(relative.to_owned());
        }
    }
    let sha256 = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes));
    let mut files = Vec::new();
    for input in SOURCE_INPUTS {
        walk(root, input, &mut files);
    }
    files.sort();
    let pairs: Vec<(String, String)> = files
        .into_iter()
        .map(|file| {
            let digest = sha256(&std::fs::read(root.join(&file)).expect("an input"));
            (file, digest)
        })
        .collect();
    sha256(&serde_json::to_vec(&pairs).expect("a list"))
}
