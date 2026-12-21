//! Read-only questions about a GitHub repository's releases, changes and workflow
//! runs, answered as versioned JSON: `onevcs host`.
//!
//! These are the questions a CI/CD time budget asks — which merged pull requests a
//! release carries, which checks a pull request finally ran, which runs GitHub
//! recorded at a commit, and which jobs a run's latest attempt ran — and the point of
//! answering them here is that **the selection rules live in one place**: re-run
//! attempts, duplicate runs at one head, post-merge `closed` runs and annotated tags
//! each produced a plausible wrong figure wherever a consumer re-derived them.
//!
//! Three things are deliberate and easy to undo.
//!
//! - **Nothing here opens the state root.** No registry, rules file, lock, session or
//!   event store is read or written, so a query runs from any directory and leaves a
//!   `$ONEVCS_HOME` — absent, or holding a registry another verb would migrate —
//!   exactly as it was. The repository is the `OWNER/NAME` the caller names, never an
//!   identity resolved through the registry, and the host is `gh`, never `Hosting`.
//! - **Every request is counted where it is made.** `Reader` owns every call
//!   that reaches GitHub, and it appends the request to the answer's `cost` before
//!   asking, so a request a query makes and does not report cannot exist — a failed
//!   query's included: `Reader::answer` attaches what it spent to the error.
//! - **A read that failed is never an empty list.** Every list in an answer is `[]`
//!   only where GitHub answered and recorded none; anything else is a
//!   [`HostQueryError`], exit 1.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

use crate::gh;

/// The `schema_version` every host query answer carries.
pub const HOST_QUERY_SCHEMA_VERSION: u32 = 1;

const PER_PAGE: u32 = 100;

const TOKEN_VARIABLES: [&str; 2] = ["GITHUB_TOKEN", "GH_TOKEN"];

/// Where every request goes, and the only origin a `Link` may send a next page to: a
/// URL anywhere else would be handed to `gh` with the caller's token.
const API_ORIGIN: &str = "https://api.github.com/";

/// Why a query has no answer, and what it spent finding that out: exit 1, with
/// `reason` as the one line on stderr and both on stdout.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct HostQueryError {
    /// What went wrong, naming the API path where one was asked.
    pub reason: String,
    /// Every request the query made, the failing one included: `QueryCost::default()`
    /// for a query refused before its first request.
    pub cost: QueryCost,
}

impl fmt::Display for HostQueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.reason)
    }
}

impl std::error::Error for HostQueryError {}

/// What a host query answers with, or why it could not.
pub type HostQueryResult<T> = std::result::Result<T, HostQueryError>;

fn failed(reason: impl Into<String>) -> HostQueryError {
    // One line, whatever `gh` or GitHub wrote: a caller reads stderr as one reason.
    let reason: String = reason.into();
    HostQueryError {
        reason: reason.split_whitespace().collect::<Vec<_>>().join(" "),
        cost: QueryCost::default(),
    }
}

/// The three validated strings below are written and read as plain JSON strings; this
/// is their shared rendering, and the schema says what each one is.
macro_rules! string_newtype {
    ($name:ident, $schema:expr) => {
        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.as_str())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                String::deserialize(deserializer)?
                    .parse()
                    .map_err(serde::de::Error::custom)
            }
        }

        impl JsonSchema for $name {
            fn schema_name() -> Cow<'static, str> {
                stringify!($name).into()
            }

            fn inline_schema() -> bool {
                true
            }

            fn json_schema(_: &mut SchemaGenerator) -> Schema {
                $schema
            }
        }
    };
}

/// A GitHub repository as `OWNER/NAME`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RepositorySlug(String);

impl RepositorySlug {
    /// The slug as written.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for RepositorySlug {
    type Err = String;

    fn from_str(text: &str) -> std::result::Result<Self, Self::Err> {
        let usable = |part: &str| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        };
        match text.split_once('/') {
            Some((owner, name)) if usable(owner) && usable(name) => Ok(Self(text.to_owned())),
            _ => Err(format!(
                "{text:?} is not a repository: expected OWNER/NAME, each of letters, digits, \
                 '-', '_' or '.'"
            )),
        }
    }
}

// No pattern: `FromStr` is the one statement of what a slug is, and a regex beside it
// would be a second.
string_newtype!(RepositorySlug, schemars::json_schema!({"type": "string"}));

/// A full commit id: 40 hexadecimal characters, kept in lower case.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CommitSha(String);

impl CommitSha {
    /// The id, in lower case.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for CommitSha {
    type Err = String;

    fn from_str(text: &str) -> std::result::Result<Self, Self::Err> {
        if text.len() == 40 && text.chars().all(|c| c.is_ascii_hexdigit()) {
            Ok(Self(text.to_ascii_lowercase()))
        } else {
            Err(format!(
                "{text:?} is not a commit: expected 40 hexadecimal characters"
            ))
        }
    }
}

string_newtype!(
    CommitSha,
    schemars::json_schema!({"type": "string", "pattern": "^[0-9a-f]{40}$"})
);

/// A positive integer naming a change request or a workflow run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PositiveId(u64);

impl PositiveId {
    /// The number.
    pub fn get(self) -> u64 {
        self.0
    }
}

impl FromStr for PositiveId {
    type Err = String;

    fn from_str(text: &str) -> std::result::Result<Self, Self::Err> {
        match text.parse::<u64>() {
            Ok(value) if value > 0 && text.chars().all(|c| c.is_ascii_digit()) => Ok(Self(value)),
            _ => Err(format!("{text:?} is not a positive integer")),
        }
    }
}

/// An RFC 3339 timestamp, kept as written beside the instant it names, so an answer
/// passes GitHub's own string through unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timestamp {
    written: String,
    instant: OffsetDateTime,
}

impl Timestamp {
    /// The timestamp as written.
    pub fn as_str(&self) -> &str {
        &self.written
    }

    /// The instant it names.
    pub fn instant(&self) -> OffsetDateTime {
        self.instant
    }
}

impl FromStr for Timestamp {
    type Err = String;

    fn from_str(text: &str) -> std::result::Result<Self, Self::Err> {
        OffsetDateTime::parse(text, &Rfc3339)
            .map(|instant| Self {
                written: text.to_owned(),
                instant,
            })
            .map_err(|e| format!("{text:?} is not an RFC 3339 timestamp: {e}"))
    }
}

string_newtype!(
    Timestamp,
    schemars::json_schema!({"type": "string", "format": "date-time"})
);

/// What `onevcs host release-changes` asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseChangesRequest {
    /// The repository.
    pub repository: RepositorySlug,
    /// The release's tag.
    pub tag: String,
    /// The tag the release is measured from; derived from the releases listing when
    /// `None`.
    pub previous_tag: Option<String>,
}

/// What `onevcs host change-checks` asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeChecksRequest {
    /// The repository.
    pub repository: RepositorySlug,
    /// The change request's number, which labels the answer and is not looked up.
    pub change: PositiveId,
    /// Its last head commit.
    pub head: CommitSha,
    /// When it merged; runs created after it are left out.
    pub merged_at: Option<Timestamp>,
}

/// The commit `onevcs host commit-runs` asks about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommitSelector {
    /// A commit, named directly.
    Commit(CommitSha),
    /// A tag, resolved through its ref with an annotated tag dereferenced.
    Tag(String),
}

/// What `onevcs host commit-runs` asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitRunsRequest {
    /// The repository.
    pub repository: RepositorySlug,
    /// The commit.
    pub commit: CommitSelector,
    /// The events to keep; every event when empty.
    pub events: Vec<String>,
}

/// What `onevcs host run-jobs` asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunJobsRequest {
    /// The repository.
    pub repository: RepositorySlug,
    /// The workflow run.
    pub run: PositiveId,
}

/// A bounded listing of completed workflow runs.
// llmlint: ignore-block[invalid_states_unrepresentable] The authoritative additive host-query contract fixes these primitive field types, including string-serialized identities. Inputs are validated at the query boundary and host responses while decoding; replacing them with newtypes would break the consumer surface this task must preserve.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunsRequest {
    /// The repository.
    pub repo: RepositorySlug,
    /// The exact branch.
    pub branch: String,
    /// The workflow id.
    pub workflow: PositiveId,
    /// The triggering event.
    pub event: String,
    /// The response page size, from 1 through 100.
    pub limit: u32,
}
// llmlint: ignore-end[invalid_states_unrepresentable]

/// Artifacts attached to one run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunArtifactsRequest {
    /// The repository.
    pub repo: RepositorySlug,
    /// The run id.
    pub run_id: PositiveId,
}

/// Download one artifact archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactRequest {
    /// The repository.
    pub repo: RepositorySlug,
    /// The artifact id.
    pub artifact_id: PositiveId,
    /// The destination for the ZIP archive.
    pub output: PathBuf,
}

/// One response page of matching completed runs.
// llmlint: ignore-block[invalid_states_unrepresentable] The authoritative additive host-query contract fixes these primitive field types, including string-serialized identities. Inputs are validated at the query boundary and host responses while decoding; replacing them with newtypes would break the consumer surface this task must preserve.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HostRuns {
    /// The schema version.
    pub schema_version: u32,
    /// The repository.
    pub repository: String,
    /// The exact requested branch.
    pub branch: String,
    /// The matching runs, newest first, retaining their latest attempts.
    pub runs: Vec<Run>,
    /// The requests made.
    pub cost: QueryCost,
}
// llmlint: ignore-end[invalid_states_unrepresentable]

/// One artifact as reported by the host.
// llmlint: ignore-block[invalid_states_unrepresentable] The authoritative additive host-query contract fixes these primitive field types, including string-serialized identities. Inputs are validated at the query boundary and host responses while decoding; replacing them with newtypes would break the consumer surface this task must preserve.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HostArtifact {
    /// The artifact id.
    pub id: String,
    /// The artifact name.
    pub name: String,
    /// The archive size in bytes.
    pub size_bytes: u64,
    /// Whether the archive has expired.
    pub expired: bool,
}
// llmlint: ignore-end[invalid_states_unrepresentable]

/// Artifacts attached to a run.
// llmlint: ignore-block[invalid_states_unrepresentable] The authoritative additive host-query contract fixes these primitive field types, including string-serialized identities. Inputs are validated at the query boundary and host responses while decoding; replacing them with newtypes would break the consumer surface this task must preserve.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HostArtifacts {
    /// The schema version.
    pub schema_version: u32,
    /// The repository.
    pub repository: String,
    /// The run id.
    pub run_id: String,
    /// The artifacts reported by the host, including expired artifacts.
    pub artifacts: Vec<HostArtifact>,
    /// The requests made.
    pub cost: QueryCost,
}
// llmlint: ignore-end[invalid_states_unrepresentable]

/// A downloaded artifact ZIP archive.
// llmlint: ignore-block[invalid_states_unrepresentable] The authoritative additive host-query contract fixes these primitive field types, including string-serialized identities. Inputs are validated at the query boundary and host responses while decoding; replacing them with newtypes would break the consumer surface this task must preserve.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ArtifactDownload {
    /// The schema version.
    pub schema_version: u32,
    /// The repository.
    pub repository: String,
    /// The artifact id.
    pub artifact_id: String,
    /// The written archive path.
    pub path: String,
    /// The GitHub REST requests; redirected object-store bytes are not REST requests.
    pub cost: QueryCost,
}
// llmlint: ignore-end[invalid_states_unrepresentable]

/// The requests a query made, in the shape of the review read's cost plus the list.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct QueryCost {
    /// GraphQL points spent: always 0, since these queries make no GraphQL request.
    pub graphql_points: u32,
    /// REST requests made: the length of `requests`.
    pub rest_requests: u32,
    /// Every REST request made, in order, as the path and query string asked for.
    pub requests: Vec<String>,
}

// llmlint: ignore-block[invalid_states_unrepresentable] an event, a status, a conclusion
// and a pull request's state are GitHub's open vocabularies, passed through unchanged:
// GitHub has added values to each (`startup_failure`, `stale`, `merge_group`), and a
// closed enum here would turn the next one into a failed read of a run that exists.
/// A workflow run, as GitHub recorded it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Run {
    /// The run's id.
    pub id: u64,
    /// The workflow's id.
    pub workflow_id: u64,
    /// The workflow's name.
    pub workflow_name: String,
    /// The event that triggered it.
    pub event: String,
    /// The commit it ran at.
    pub head_sha: CommitSha,
    /// The branch it ran on, where GitHub reports one.
    pub head_branch: Option<String>,
    /// Its latest attempt.
    pub run_attempt: u64,
    /// Its status.
    pub status: String,
    /// Its conclusion, once it has one.
    pub conclusion: Option<String>,
    /// When it was created.
    pub created_at: Timestamp,
    /// When its latest attempt started, where GitHub reports it.
    pub run_started_at: Option<Timestamp>,
    /// When it was last updated.
    pub updated_at: Timestamp,
}

/// The operating system a job's labels name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum RunnerOs {
    /// A label beginning `ubuntu` or `linux`.
    Linux,
    /// A label beginning `windows`.
    Windows,
    /// A label beginning `macos`.
    #[serde(rename = "macOS")]
    MacOs,
}

/// A job of a workflow run's attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Job {
    /// The job's id.
    pub id: u64,
    /// Its run's id.
    pub run_id: u64,
    /// The attempt it belongs to.
    pub run_attempt: u64,
    /// Its name.
    pub name: String,
    /// Its workflow's name.
    pub workflow_name: String,
    /// Its status.
    pub status: String,
    /// Its conclusion, once it has one.
    pub conclusion: Option<String>,
    /// The runner that took it; `null` where GitHub reports none or an empty name.
    pub runner_name: Option<String>,
    /// The operating system its first OS-naming label names.
    pub runner_os: Option<RunnerOs>,
    /// Its labels.
    pub labels: Vec<String>,
    /// When it was created.
    pub created_at: Timestamp,
    /// When it started.
    pub started_at: Option<Timestamp>,
    /// When it completed.
    pub completed_at: Option<Timestamp>,
}

/// A pull request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Change {
    /// Its number.
    pub number: u64,
    /// Its title.
    pub title: String,
    /// Its state.
    pub state: String,
    /// The branch it targets.
    pub base_ref: String,
    /// Its last head commit, as GitHub reports it.
    pub head_sha: CommitSha,
    /// When it was opened.
    pub created_at: Timestamp,
    /// When it merged.
    pub merged_at: Option<Timestamp>,
    /// The commit its merge made.
    pub merge_commit_sha: Option<CommitSha>,
}
// llmlint: ignore-end[invalid_states_unrepresentable]

/// One commit of a release's range.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReleaseCommit {
    /// The commit.
    pub sha: CommitSha,
    /// The merged pull request whose merge commit it is, or `null`.
    pub change: Option<u64>,
}

/// What `onevcs host release-changes` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReleaseChanges {
    /// Always 1.
    pub schema_version: u32,
    /// `OWNER/NAME`.
    pub repository: RepositorySlug,
    /// The release's tag.
    pub tag: String,
    /// The commit the tag names.
    pub commit: CommitSha,
    /// The tag the range starts after.
    pub previous_tag: String,
    /// The commit the previous tag names.
    pub previous_commit: CommitSha,
    /// Every commit of the range, oldest first.
    pub commits: Vec<ReleaseCommit>,
    /// Each distinct mapped pull request, in commit order.
    pub changes: Vec<Change>,
    /// The requests this answer cost.
    pub cost: QueryCost,
}

/// The change request a `change-checks` answer is about, as given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChangeLabel {
    /// Its number.
    pub number: u64,
    /// Its head commit.
    pub head_sha: CommitSha,
    /// When it merged, or `null` when not given.
    pub merged_at: Option<Timestamp>,
}

/// A selected run with its latest attempt's jobs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CheckedRun {
    /// The run.
    #[serde(flatten)]
    pub run: Run,
    /// Its latest attempt's jobs.
    pub jobs: Vec<Job>,
}

/// What `onevcs host change-checks` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChangeChecks {
    /// Always 1.
    pub schema_version: u32,
    /// `OWNER/NAME`.
    pub repository: RepositorySlug,
    /// The change request, as given.
    pub change: ChangeLabel,
    /// The latest `pull_request` run per workflow at the head, by workflow name.
    pub runs: Vec<CheckedRun>,
    /// The requests this answer cost.
    pub cost: QueryCost,
}

/// What `onevcs host commit-runs` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CommitRuns {
    /// Always 1.
    pub schema_version: u32,
    /// `OWNER/NAME`.
    pub repository: RepositorySlug,
    /// The commit.
    pub commit: CommitSha,
    /// The `--event` values given; `[]` for every event.
    pub events: Vec<String>,
    /// Every run at the commit of those events, by creation.
    pub runs: Vec<Run>,
    /// The requests this answer cost.
    pub cost: QueryCost,
}

/// What `onevcs host run-jobs` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RunJobs {
    /// Always 1.
    pub schema_version: u32,
    /// `OWNER/NAME`.
    pub repository: RepositorySlug,
    /// The run.
    pub run_id: u64,
    /// Its latest attempt's jobs, in GitHub's order.
    pub jobs: Vec<Job>,
    /// The requests this answer cost.
    pub cost: QueryCost,
}

/// Every artifact of one name in a repository: `onevcs host artifacts`.
// llmlint: ignore-block[invalid_states_unrepresentable] The plan's shared contract fixes these request fields: an artifact name is any name a workflow uploaded under and is matched by GitHub, and the revision is the opaque `ETag` an earlier answer gave. Both are validated before any request (non-empty; a sendable `ETag`), and a newtype would break the surface other tasks of the plan are written against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedArtifactsRequest {
    /// The repository.
    pub repo: RepositorySlug,
    /// The artifact name, matched exactly.
    pub name: String,
    /// The newest artifact id an earlier answer held: the listing stops at the page
    /// holding it and leaves out it and everything older.
    pub after: Option<PositiveId>,
    /// The `revision` an earlier answer to the same question gave: the newest page is
    /// asked conditionally, so where it is unchanged the answer is
    /// `newest_page_unchanged` and is not charged. Older pages are not asked again.
    pub if_changed_from: Option<String>,
    /// The most pages read; at least 1.
    pub max_pages: u32,
}
// llmlint: ignore-end[invalid_states_unrepresentable]

/// One artifact of a [`NamedArtifacts`] listing, with the run that uploaded it.
// llmlint: ignore-block[invalid_states_unrepresentable] The plan's shared contract fixes these primitive answer fields, ids written as strings as `HostArtifact`'s are, and `same_repository` as a fact GitHub's ids decide. Each is decoded and checked from the host's response; a newtype would break the surface other tasks of the plan are written against.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct NamedArtifact {
    /// The artifact id.
    pub id: String,
    /// The archive size in bytes.
    pub size_bytes: u64,
    /// Whether the archive has expired; an expired artifact is still listed.
    pub expired: bool,
    /// When it was uploaded.
    pub created_at: Timestamp,
    /// When it expires, where GitHub says.
    pub expires_at: Option<Timestamp>,
    /// The workflow run that uploaded it.
    pub run_id: String,
    /// That run's attempt, where the listing says; GitHub's listing does not.
    pub run_attempt: Option<u64>,
    /// The branch the run ran on, where GitHub reports one.
    pub head_branch: Option<String>,
    /// The commit the run ran at.
    pub head_sha: CommitSha,
    /// Whether the run's head is this repository's own: `false` for a fork's, whatever
    /// its branch is called.
    pub same_repository: bool,
}

/// What `onevcs host artifacts` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct NamedArtifacts {
    /// Always 1.
    pub schema_version: u32,
    /// `OWNER/NAME`.
    pub repository: String,
    /// The artifact name asked about.
    pub name: String,
    /// The artifacts, newest first; `[]` when `newest_page_unchanged`.
    pub artifacts: Vec<NamedArtifact>,
    /// `false` only when `max_pages` ended the walk before the listing did.
    pub complete: bool,
    /// The mark to hand back as `if_changed_from`, opaque; `null` where the host gave
    /// none.
    pub revision: Option<String>,
    /// Whether the host answered the newest page unchanged since `if_changed_from`
    /// (304): no artifact was added to or removed from that page. Older pages are not
    /// asked, so a change only there (one expiring, say) goes unseen; a caller that
    /// needs those lists again without the revision.
    pub newest_page_unchanged: bool,
    /// The requests the host's allowance was charged for: a conditional request the
    /// host answered unchanged is not.
    pub charged: u32,
    /// Every request sent, charged or not.
    pub cost: QueryCost,
}

// llmlint: ignore-end[invalid_states_unrepresentable]

/// A branch's commits on the host: `onevcs host commits`.
// llmlint: ignore-block[invalid_states_unrepresentable] The plan's shared contract fixes these fields. A branch is any ref GitHub holds, percent-encoded into the query and refused empty before any request; one GitHub does not hold is the host's answer. A commit's summary and author are display text read from git or the host, with no closed vocabulary a newtype could check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitsRequest {
    /// The repository.
    pub repo: RepositorySlug,
    /// The branch, or any ref GitHub resolves.
    pub branch: String,
    /// The newest commit an earlier answer held: the listing stops at the page holding
    /// it and leaves out it and everything older.
    pub after: Option<CommitSha>,
    /// Only commits GitHub dates at or after this.
    pub since: Option<Timestamp>,
    /// The most pages read; at least 1.
    pub max_pages: u32,
}

/// One commit, as the host or a checkout holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct CommitFacts {
    /// The commit.
    pub sha: CommitSha,
    /// Its parents, in order.
    pub parents: Vec<CommitSha>,
    /// Its subject line, as git's `%s` spells it.
    pub summary: String,
    /// Its author's display name — never an e-mail address.
    pub author: String,
    /// When it was committed.
    pub committed_at: Timestamp,
    /// Its page on the host, where there is one.
    pub url: Option<String>,
}
// llmlint: ignore-end[invalid_states_unrepresentable]

/// What `onevcs host commits` answers.
// llmlint: ignore-block[invalid_states_unrepresentable] The plan's shared contract fixes these primitive answer fields, the repository and branch echoed as the caller wrote them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct HostCommits {
    /// Always 1.
    pub schema_version: u32,
    /// `OWNER/NAME`.
    pub repository: String,
    /// The branch asked about.
    pub branch: String,
    /// Its commits, newest first.
    pub commits: Vec<CommitFacts>,
    /// `false` only when `max_pages` ended the walk before the listing did.
    pub complete: bool,
    /// Every request sent.
    pub cost: QueryCost,
}

/// The change request whose merge made a commit: `onevcs host merged-change`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergedChangeRequest {
    /// The repository.
    pub repo: RepositorySlug,
    /// The commit.
    pub commit: CommitSha,
}

/// What `onevcs host merged-change` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct MergedChange {
    /// Always 1.
    pub schema_version: u32,
    /// `OWNER/NAME`.
    pub repository: String,
    /// The commit asked about.
    pub commit: CommitSha,
    /// The merged change request whose merge commit it is; `null` where there is none,
    /// and for one that merely contains it.
    pub change: Option<Change>,
    /// Every request sent.
    pub cost: QueryCost,
}
// llmlint: ignore-end[invalid_states_unrepresentable]

/// Version 3 of the query and standing-comment schema bundle, generated from their types.
pub fn host_schema() -> Value {
    serde_json::json!({
        "schema_version": 3,
        "release-changes": schemars::schema_for!(ReleaseChanges),
        "change-checks": schemars::schema_for!(ChangeChecks),
        "commit-runs": schemars::schema_for!(CommitRuns),
        "run-jobs": schemars::schema_for!(RunJobs),
        "runs": schemars::schema_for!(HostRuns),
        "run-artifacts": schemars::schema_for!(HostArtifacts),
        "artifact": schemars::schema_for!(ArtifactDownload),
        "artifacts": schemars::schema_for!(NamedArtifacts),
        "commits": schemars::schema_for!(HostCommits),
        "merged-change": schemars::schema_for!(MergedChange),
        "standing-comment-request": schemars::schema_for!(crate::StandingCommentRequest),
        "standing-comment": schemars::schema_for!(crate::StandingComment),
        "standing-comment-outcome": schemars::schema_for!(crate::StandingCommentOutcome),
    })
}

/// The merged pull requests a release tag carries.
pub fn release_changes(request: &ReleaseChangesRequest) -> HostQueryResult<ReleaseChanges> {
    let _running = crate::usage::running("host release-changes");
    Reader::answer(&request.repository, |reader| {
        let repo = request.repository.as_str();
        let previous_tag = match &request.previous_tag {
            Some(tag) => tag.clone(),
            None => previous_release(reader, &request.tag)?,
        };

        let range = format!("{}...{}", encode(&previous_tag), encode(&request.tag));
        let what = format!("the comparison {previous_tag}...{}", request.tag);
        let mut shas: Vec<CommitSha> = Vec::new();
        let mut previous: Option<(CommitSha, Timestamp)> = None;
        reader.walk(
            format!("repos/{repo}/compare/{range}?per_page={PER_PAGE}"),
            &what,
            |body, path| {
                if previous.is_none() {
                    let base = field(body, "base_commit", path)?;
                    let committer = field(field(base, "commit", path)?, "committer", path)?;
                    previous = Some((sha(base, "sha", path)?, timestamp(committer, "date", path)?));
                }
                for commit in array(body, "commits", path)? {
                    shas.push(sha(commit, "sha", path)?);
                }
                Ok(Paging::More)
            },
        )?;
        let (previous_commit, previous_time) =
            previous.ok_or_else(|| failed(format!("{what} was never read")))?;
        let commit = shas.last().cloned().ok_or_else(|| {
            failed(format!(
                "{what} lists no commit, so {} names no commit after {previous_tag}",
                request.tag
            ))
        })?;

        // The closed pull requests, most recently updated first, until every commit is
        // mapped or the listing has passed the previous tag's commit.
        let mut wanted: BTreeSet<&CommitSha> = shas.iter().collect();
        let mut merged: BTreeMap<CommitSha, Change> = BTreeMap::new();
        reader.walk(
            format!(
                "repos/{repo}/pulls?state=closed&sort=updated&direction=desc&per_page={PER_PAGE}"
            ),
            "the closed pull requests",
            |body, path| {
                let pulls = top_array(body, path)?;
                for pull in pulls {
                    let change = change(pull, path)?;
                    let Some(commit) = change.merge_commit_sha.clone() else {
                        continue;
                    };
                    if change.merged_at.is_some() && wanted.remove(&commit) {
                        merged.insert(commit, change);
                    }
                }
                let passed = match pulls.last() {
                    Some(last) => {
                        timestamp(last, "updated_at", path)?.instant < previous_time.instant
                    }
                    None => true,
                };
                Ok(if wanted.is_empty() || passed {
                    Paging::Done
                } else {
                    Paging::More
                })
            },
        )?;

        let mut commits = Vec::with_capacity(shas.len());
        let mut changes: Vec<Change> = Vec::new();
        for sha in &shas {
            let found = merged.get(sha);
            if let Some(found) = found {
                if !changes.iter().any(|c| c.number == found.number) {
                    changes.push(found.clone());
                }
            }
            commits.push(ReleaseCommit {
                sha: sha.clone(),
                change: found.map(|c| c.number),
            });
        }
        Ok(ReleaseChanges {
            schema_version: HOST_QUERY_SCHEMA_VERSION,
            repository: request.repository.clone(),
            tag: request.tag.clone(),
            commit,
            previous_tag,
            previous_commit,
            commits,
            changes,
            cost: reader.cost(),
        })
    })
}

/// The first release after `tag` in the listing's own order that is published, not a
/// draft, and of the same form with a lower version.
fn previous_release(reader: &mut Reader, tag: &str) -> HostQueryResult<String> {
    let Some(version) = Version::of(tag) else {
        return Err(failed(format!(
            "{tag:?} is not of the form <prefix>MAJOR.MINOR.PATCH, so no previous release \
             can be derived; name one with --previous-tag"
        )));
    };
    let listing = format!("repos/{}/releases", reader.repository);
    let mut found = false;
    let mut previous = None;
    reader.walk(
        format!("{listing}?per_page={PER_PAGE}"),
        "the releases",
        |body, path| {
            for release in top_array(body, path)? {
                let name = string(release, "tag_name", path)?;
                if !found {
                    found = name == tag;
                    continue;
                }
                // llmlint: ignore-block[changed_behavior_has_e2e] a draft, an unpublished
                // release and a lower one listed after a higher are each skipped here, and no
                // public listing this suite can record carries one: GitHub shows a draft only
                // to collaborators, so recording one would publish notes nobody released, and
                // the criteria forbid a hand-written response. A release of another form is
                // skipped in `a_release_with_no_earlier_release_of_its_form_needs_...`.
                let draft = field(release, "draft", path)?
                    .as_bool()
                    .ok_or_else(|| missing("draft boolean", path))?;
                let published = nullable_timestamp(release, "published_at", path)?.is_some();
                let lower = Version::of(&name).is_some_and(|other| {
                    other.prefix == version.prefix && other.number < version.number
                });
                // llmlint: ignore-end[changed_behavior_has_e2e]
                if published && !draft && lower {
                    previous = Some(name);
                    return Ok(Paging::Done);
                }
            }
            Ok(Paging::More)
        },
    )?;
    previous.ok_or_else(|| {
        failed(if found {
            format!(
                "no published release before {tag} of its form was found in {listing}; name \
                 the previous tag with --previous-tag"
            )
        } else {
            format!("the release tag {tag} was not found in {listing}")
        })
    })
}

/// A tag's `<prefix>MAJOR.MINOR.PATCH`.
struct Version {
    prefix: String,
    number: (u64, u64, u64),
}

impl Version {
    fn of(tag: &str) -> Option<Self> {
        let numbers = |rest: &str| -> Option<(u64, u64, u64)> {
            let mut parts = rest.split('.');
            let mut next = || {
                parts
                    .next()
                    .filter(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
                    .and_then(|p| p.parse().ok())
            };
            let number = (next()?, next()?, next()?);
            parts.next().is_none().then_some(number)
        };
        tag.char_indices().find_map(|(start, _)| {
            numbers(&tag[start..]).map(|number| Self {
                prefix: tag[..start].to_owned(),
                number,
            })
        })
    }
}

/// A pull request's final checks: the latest `pull_request` run per workflow at its
/// head, created at or before its merge, each with its latest attempt's jobs.
pub fn change_checks(request: &ChangeChecksRequest) -> HostQueryResult<ChangeChecks> {
    let _running = crate::usage::running("host change-checks");
    Reader::answer(&request.repository, |reader| {
        let mut latest: BTreeMap<u64, Run> = BTreeMap::new();
        for run in runs_at(reader, &request.head, Some("pull_request"))? {
            if run.event != "pull_request" {
                continue;
            }
            let created = run.created_at.instant;
            if request
                .merged_at
                .as_ref()
                .is_some_and(|merged| created > merged.instant)
            {
                continue;
            }
            // llmlint: ignore[changed_behavior_has_e2e] GitHub stamps `created_at` to the
            // second, so two runs of one workflow created in one second tie, and the run id —
            // GitHub's own creation order — breaks it. No recording carries such a pair, and
            // the criteria forbid a hand-written one.
            let newer = latest
                .get(&run.workflow_id)
                .is_none_or(|kept| (created, run.id) > (kept.created_at.instant, kept.id));
            if newer {
                latest.insert(run.workflow_id, run);
            }
        }
        let mut selected: Vec<Run> = latest.into_values().collect();
        selected.sort_by(|a, b| {
            (a.workflow_name.as_str(), a.workflow_id)
                .cmp(&(b.workflow_name.as_str(), b.workflow_id))
        });
        let mut runs = Vec::with_capacity(selected.len());
        for run in selected {
            let jobs = latest_jobs(reader, run.id)?;
            runs.push(CheckedRun { run, jobs });
        }
        Ok(ChangeChecks {
            schema_version: HOST_QUERY_SCHEMA_VERSION,
            repository: request.repository.clone(),
            change: ChangeLabel {
                number: request.change.get(),
                head_sha: request.head.clone(),
                merged_at: request.merged_at.clone(),
            },
            runs,
            cost: reader.cost(),
        })
    })
}

/// The runs GitHub recorded at a commit, of the given events, by creation.
pub fn commit_runs(request: &CommitRunsRequest) -> HostQueryResult<CommitRuns> {
    let _running = crate::usage::running("host commit-runs");
    Reader::answer(&request.repository, |reader| {
        let commit = match &request.commit {
            CommitSelector::Commit(sha) => sha.clone(),
            CommitSelector::Tag(tag) => tagged_commit(reader, tag)?,
        };
        let mut runs: Vec<Run> = runs_at(reader, &commit, None)?
            .into_iter()
            .filter(|run| request.events.is_empty() || request.events.contains(&run.event))
            .collect();
        runs.sort_by_key(|run| (run.created_at.instant, run.id));
        Ok(CommitRuns {
            schema_version: HOST_QUERY_SCHEMA_VERSION,
            repository: request.repository.clone(),
            commit,
            events: request.events.clone(),
            runs,
            cost: reader.cost(),
        })
    })
}

/// The jobs of a run's latest attempt, in GitHub's order.
pub fn run_jobs(request: &RunJobsRequest) -> HostQueryResult<RunJobs> {
    let _running = crate::usage::running("host run-jobs");
    Reader::answer(&request.repository, |reader| {
        let jobs = latest_jobs(reader, request.run.get())?;
        Ok(RunJobs {
            schema_version: HOST_QUERY_SCHEMA_VERSION,
            repository: request.repository.clone(),
            run_id: request.run.get(),
            jobs,
            cost: reader.cost(),
        })
    })
}

/// The commit a tag names, through its ref, every annotated tag dereferenced.
fn tagged_commit(reader: &mut Reader, tag: &str) -> HostQueryResult<CommitSha> {
    let repo = reader.repository.clone();
    let mut at = format!("repos/{repo}/git/ref/tags/{}", encode(tag));
    let mut object = reader.get(&at, &format!("the tag {tag}"))?;
    loop {
        let target = field(&object.body, "object", &at)?;
        let kind = string(target, "type", &at)?;
        let sha = sha(target, "sha", &at)?;
        match kind.as_str() {
            "commit" => return Ok(sha),
            "tag" => {
                at = format!("repos/{repo}/git/tags/{}", sha.as_str());
                object = reader.get(&at, &format!("the annotated tag {tag}"))?;
            }
            other => {
                return Err(failed(format!(
                    "the tag {tag} names a {other}, not a commit ({at})"
                )))
            }
        }
    }
}

/// Read one page of completed runs for the exact branch, workflow and event.
/// No older page or historical commit is queried when this page has no match.
pub fn runs(request: &RunsRequest) -> HostQueryResult<HostRuns> {
    let _running = crate::usage::running("host runs");
    if !(1..=PER_PAGE).contains(&request.limit) {
        return Err(failed("limit must be between 1 and 100"));
    }
    if request.branch.trim().is_empty() || request.event.trim().is_empty() {
        return Err(failed("branch and event must not be empty"));
    }
    Reader::answer(&request.repo, |reader| {
        let path = format!(
            "repos/{}/actions/workflows/{}/runs?branch={}&event={}&status=completed&per_page={}",
            request.repo.as_str(),
            request.workflow.get(),
            encode(&request.branch),
            encode(&request.event),
            request.limit
        );
        let page = reader.get(&path, "completed workflow runs")?;
        let mut runs = array(&page.body, "workflow_runs", &path)?
            .iter()
            .map(|value| run(value, &path))
            .collect::<HostQueryResult<Vec<_>>>()?;
        runs.retain(|run| {
            run.workflow_id == request.workflow.get()
                && run.head_branch.as_deref() == Some(request.branch.as_str())
                && run.event == request.event
                && run.status == "completed"
        });
        runs.sort_by(|a, b| {
            b.created_at
                .instant
                .cmp(&a.created_at.instant)
                .then(b.id.cmp(&a.id))
        });
        runs.truncate(request.limit as usize);
        Ok(HostRuns {
            schema_version: HOST_QUERY_SCHEMA_VERSION,
            repository: request.repo.as_str().to_owned(),
            branch: request.branch.clone(),
            runs,
            cost: reader.cost(),
        })
    })
}

/// List a run's artifacts, preserving expiration facts for the caller's selection.
pub fn run_artifacts(request: &RunArtifactsRequest) -> HostQueryResult<HostArtifacts> {
    let _running = crate::usage::running("host run-artifacts");
    Reader::answer(&request.repo, |reader| {
        let mut artifacts = Vec::new();
        reader.walk(
            format!(
                "repos/{}/actions/runs/{}/artifacts?per_page={PER_PAGE}",
                request.repo.as_str(),
                request.run_id.get()
            ),
            "run artifacts",
            |body, path| {
                for value in array(body, "artifacts", path)? {
                    artifacts.push(HostArtifact {
                        id: integer(value, "id", path)?
                            .to_string()
                            .parse::<PositiveId>()
                            .map_err(|reason| failed(format!("{path} id: {reason}")))?
                            .get()
                            .to_string(),
                        name: string(value, "name", path)?.to_owned(),
                        size_bytes: integer(value, "size_in_bytes", path)?,
                        expired: field(value, "expired", path)?
                            .as_bool()
                            .ok_or_else(|| failed(format!("expired is not a boolean in {path}")))?,
                    });
                }
                Ok(Paging::More)
            },
        )?;
        Ok(HostArtifacts {
            schema_version: HOST_QUERY_SCHEMA_VERSION,
            repository: request.repo.as_str().to_owned(),
            run_id: request.run_id.get().to_string(),
            artifacts,
            cost: reader.cost(),
        })
    })
}

/// Download an artifact's ZIP bytes, without decoding or extracting its contents.
/// GitHub's archive route redirects to object storage: that transfer is not another
/// GitHub REST request. Missing and expired archives are errors, never empty files.
pub fn artifact(request: &ArtifactRequest) -> HostQueryResult<ArtifactDownload> {
    let _running = crate::usage::running("host artifact");
    Reader::answer(&request.repo, |reader| {
        let path = format!(
            "repos/{}/actions/artifacts/{}/zip",
            request.repo.as_str(),
            request.artifact_id.get()
        );
        let bytes = reader.download(&path)?;
        let parent = request
            .output
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        let mut file = tempfile::NamedTempFile::new_in(parent)
            .map_err(|e| failed(format!("cannot write {}: {e}", request.output.display())))?;
        std::io::Write::write_all(&mut file, &bytes)
            .map_err(|e| failed(format!("cannot write {}: {e}", request.output.display())))?;
        file.persist(&request.output)
            .map_err(|e| failed(format!("cannot save {}: {e}", request.output.display())))?;
        Ok(ArtifactDownload {
            schema_version: HOST_QUERY_SCHEMA_VERSION,
            repository: request.repo.as_str().to_owned(),
            artifact_id: request.artifact_id.get().to_string(),
            path: request.output.to_string_lossy().into_owned(),
            cost: reader.cost(),
        })
    })
}

/// Every artifact of one name in a repository, newest first, each with the run that
/// uploaded it — asked conditionally where the caller hands back a revision.
pub fn named_artifacts(request: &NamedArtifactsRequest) -> HostQueryResult<NamedArtifacts> {
    let _running = crate::usage::running("host artifacts");
    if request.name.trim().is_empty() {
        return Err(failed("the artifact name must not be empty"));
    }
    bounded(request.max_pages)?;
    let condition = match &request.if_changed_from {
        Some(revision) => Some(Etag::parse(revision).ok_or_else(|| {
            failed(format!(
                "{revision:?} is not a revision an answer gives: expected the `revision` of \
                 an earlier answer to the same question"
            ))
        })?),
        None => None,
    };
    Reader::answer(&request.repo, |reader| {
        let first = format!(
            "repos/{}/actions/artifacts?name={}&per_page={PER_PAGE}",
            request.repo.as_str(),
            encode(&request.name)
        );
        let what = format!("the artifacts named {}", request.name);
        let answer = |reader: &Reader,
                      artifacts: Vec<NamedArtifact>,
                      complete: bool,
                      revision: Option<String>,
                      newest_page_unchanged: bool| NamedArtifacts {
            schema_version: HOST_QUERY_SCHEMA_VERSION,
            repository: request.repo.as_str().to_owned(),
            name: request.name.clone(),
            artifacts,
            complete,
            revision,
            newest_page_unchanged,
            charged: reader.charged,
            cost: reader.cost(),
        };
        let page = match reader.send(&first, &what, condition.as_ref())? {
            // The revision the caller handed back is the answer's: GitHub's 304 names the
            // same `ETag` in another spelling (its strong form of a weak one), and a caller
            // comparing revisions must see no change where there was none.
            Answered::NotModified => {
                let revision = condition.map(Etag::into_string);
                return Ok(answer(reader, Vec::new(), true, revision, true));
            }
            Answered::Page(page) => page,
        };
        let revision = page.revision.clone().map(Etag::into_string);
        let after = request.after.map(PositiveId::get);
        let mut artifacts = Vec::new();
        let complete = reader.walk_from(page, &first, &what, request.max_pages, |body, path| {
            for value in array(body, "artifacts", path)? {
                if Some(integer(value, "id", path)?) == after {
                    return Ok(Paging::Done);
                }
                // GitHub matches the name; every artifact is checked again.
                if string(value, "name", path)? == request.name {
                    artifacts.push(named_artifact(value, path)?);
                }
            }
            Ok(Paging::More)
        })?;
        Ok(answer(reader, artifacts, complete, revision, false))
    })
}

/// A branch's commits on the host, newest first, each with its parents, subject, author
/// name, commit time and page.
pub fn commits(request: &CommitsRequest) -> HostQueryResult<HostCommits> {
    let _running = crate::usage::running("host commits");
    if request.branch.trim().is_empty() {
        return Err(failed("the branch must not be empty"));
    }
    bounded(request.max_pages)?;
    Reader::answer(&request.repo, |reader| {
        let since = request.since.as_ref().map_or_else(String::new, |since| {
            format!("&since={}", encode(since.as_str()))
        });
        let first = format!(
            "repos/{}/commits?sha={}&per_page={PER_PAGE}{since}",
            request.repo.as_str(),
            encode(&request.branch)
        );
        let what = format!("the commits of {}", request.branch);
        let page = reader.get(&first, &what)?;
        let mut commits = Vec::new();
        let complete = reader.walk_from(page, &first, &what, request.max_pages, |body, path| {
            for value in top_array(body, path)? {
                let facts = host_commit(value, path)?;
                if request.after.as_ref() == Some(&facts.sha) {
                    return Ok(Paging::Done);
                }
                commits.push(facts);
            }
            Ok(Paging::More)
        })?;
        Ok(HostCommits {
            schema_version: HOST_QUERY_SCHEMA_VERSION,
            repository: request.repo.as_str().to_owned(),
            branch: request.branch.clone(),
            commits,
            complete,
            cost: reader.cost(),
        })
    })
}

/// The merged change request whose merge commit `commit` is. One that merely contains
/// it — its head, or a commit squashed or rebased away — is not it.
pub fn merged_change(request: &MergedChangeRequest) -> HostQueryResult<MergedChange> {
    let _running = crate::usage::running("host merged-change");
    Reader::answer(&request.repo, |reader| {
        let mut found = None;
        reader.walk(
            format!(
                "repos/{}/commits/{}/pulls?per_page={PER_PAGE}",
                request.repo.as_str(),
                request.commit.as_str()
            ),
            &format!("the commit {}", request.commit.as_str()),
            |body, path| {
                for pull in top_array(body, path)? {
                    let change = change(pull, path)?;
                    if change.merged_at.is_some()
                        && change.merge_commit_sha.as_ref() == Some(&request.commit)
                    {
                        found = Some(change);
                        return Ok(Paging::Done);
                    }
                }
                Ok(Paging::More)
            },
        )?;
        Ok(MergedChange {
            schema_version: HOST_QUERY_SCHEMA_VERSION,
            repository: request.repo.as_str().to_owned(),
            commit: request.commit.clone(),
            change: found,
            cost: reader.cost(),
        })
    })
}

/// Refuse a page bound that would read nothing.
fn bounded(max_pages: u32) -> HostQueryResult<()> {
    if max_pages == 0 {
        Err(failed("max_pages must be at least 1"))
    } else {
        Ok(())
    }
}

/// Every run at a commit, whole — of one event where `event` names it, which GitHub
/// filters before paging and the caller still checks on every run it keeps.
fn runs_at(reader: &mut Reader, sha: &CommitSha, event: Option<&str>) -> HostQueryResult<Vec<Run>> {
    let repo = reader.repository.clone();
    let sha = sha.as_str();
    let narrowed = event.map_or_else(String::new, |event| format!("&event={event}"));
    let mut runs = Vec::new();
    reader.walk(
        format!("repos/{repo}/actions/runs?per_page={PER_PAGE}&head_sha={sha}{narrowed}"),
        &format!("the workflow runs at {sha}"),
        |body, path| {
            for entry in array(body, "workflow_runs", path)? {
                runs.push(run(entry, path)?);
            }
            Ok(Paging::More)
        },
    )?;
    Ok(runs)
}

/// A run's latest attempt's jobs, whole, in GitHub's order.
fn latest_jobs(reader: &mut Reader, run: u64) -> HostQueryResult<Vec<Job>> {
    let repo = reader.repository.clone();
    let mut jobs = Vec::new();
    reader.walk(
        format!("repos/{repo}/actions/runs/{run}/jobs?per_page={PER_PAGE}&filter=latest"),
        &format!("the workflow run {run}"),
        |body, path| {
            for entry in array(body, "jobs", path)? {
                jobs.push(job(entry, path)?);
            }
            Ok(Paging::More)
        },
    )?;
    Ok(jobs)
}

// A field this contract reads that a response lacks is a failure naming it, never a
// default: a defaulted field is how a plausible wrong figure starts.
//
// llmlint: ignore-block[changed_behavior_has_e2e] each helper below also refuses a field
// that is present with the wrong type — a non-string, a non-integer id, a non-list, a
// commit id or timestamp that does not parse, a non-string label. GitHub's REST schema
// never sends one, no recording carries one, and the criteria forbid a hand-written
// response; the same helpers' refusals of an absent field and of a non-list response are
// proven by `a_response_missing_a_field_the_answer_reads_exits_1_naming_it`.

fn missing(name: &str, path: &str) -> HostQueryError {
    failed(format!("the response to {path} has no {name}"))
}

fn field<'a>(value: &'a Value, name: &str, path: &str) -> HostQueryResult<&'a Value> {
    value.get(name).ok_or_else(|| missing(name, path))
}

fn string(value: &Value, name: &str, path: &str) -> HostQueryResult<String> {
    field(value, name, path)?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| missing(&format!("{name} string"), path))
}

fn nullable(value: &Value, name: &str, path: &str) -> HostQueryResult<Option<String>> {
    match field(value, name, path)? {
        Value::Null => Ok(None),
        Value::String(text) => Ok(Some(text.clone())),
        _ => Err(missing(&format!("{name} string"), path)),
    }
}

fn parsed<T: FromStr>(value: &Value, name: &str, what: &str, path: &str) -> HostQueryResult<T> {
    string(value, name, path)?
        .parse()
        .map_err(|_| missing(&format!("{name} {what}"), path))
}

fn nullable_parsed<T: FromStr>(
    value: &Value,
    name: &str,
    what: &str,
    path: &str,
) -> HostQueryResult<Option<T>> {
    nullable(value, name, path)?
        .map(|text| {
            text.parse()
                .map_err(|_| missing(&format!("{name} {what}"), path))
        })
        .transpose()
}

fn sha(value: &Value, name: &str, path: &str) -> HostQueryResult<CommitSha> {
    parsed(value, name, "commit", path)
}

fn timestamp(value: &Value, name: &str, path: &str) -> HostQueryResult<Timestamp> {
    parsed(value, name, "timestamp", path)
}

fn nullable_timestamp(value: &Value, name: &str, path: &str) -> HostQueryResult<Option<Timestamp>> {
    nullable_parsed(value, name, "timestamp", path)
}

fn integer(value: &Value, name: &str, path: &str) -> HostQueryResult<u64> {
    field(value, name, path)?
        .as_u64()
        .ok_or_else(|| missing(&format!("{name} integer"), path))
}

fn array<'a>(value: &'a Value, name: &str, path: &str) -> HostQueryResult<&'a Vec<Value>> {
    field(value, name, path)?
        .as_array()
        .ok_or_else(|| missing(&format!("{name} list"), path))
}

fn top_array<'a>(value: &'a Value, path: &str) -> HostQueryResult<&'a Vec<Value>> {
    value
        .as_array()
        .ok_or_else(|| failed(format!("the response to {path} is not a list")))
}

fn run(value: &Value, path: &str) -> HostQueryResult<Run> {
    Ok(Run {
        id: integer(value, "id", path)?,
        workflow_id: integer(value, "workflow_id", path)?,
        workflow_name: string(value, "name", path)?,
        event: string(value, "event", path)?,
        head_sha: sha(value, "head_sha", path)?,
        head_branch: nullable(value, "head_branch", path)?,
        run_attempt: integer(value, "run_attempt", path)?,
        status: string(value, "status", path)?,
        conclusion: nullable(value, "conclusion", path)?,
        created_at: timestamp(value, "created_at", path)?,
        run_started_at: nullable_timestamp(value, "run_started_at", path)?,
        updated_at: timestamp(value, "updated_at", path)?,
    })
}

fn job(value: &Value, path: &str) -> HostQueryResult<Job> {
    let labels = array(value, "labels", path)?
        .iter()
        .map(|label| {
            label
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| missing("labels string", path))
        })
        .collect::<HostQueryResult<Vec<_>>>()?;
    Ok(Job {
        id: integer(value, "id", path)?,
        run_id: integer(value, "run_id", path)?,
        run_attempt: integer(value, "run_attempt", path)?,
        name: string(value, "name", path)?,
        workflow_name: string(value, "workflow_name", path)?,
        status: string(value, "status", path)?,
        conclusion: nullable(value, "conclusion", path)?,
        runner_name: nullable(value, "runner_name", path)?.filter(|name| !name.is_empty()),
        runner_os: runner_os(&labels),
        labels,
        created_at: timestamp(value, "created_at", path)?,
        started_at: nullable_timestamp(value, "started_at", path)?,
        completed_at: nullable_timestamp(value, "completed_at", path)?,
    })
}

fn named_artifact(value: &Value, path: &str) -> HostQueryResult<NamedArtifact> {
    let run = field(value, "workflow_run", path)?;
    // GitHub names a run's repository and its head's by id: a fork's head repository is
    // another id, whatever its branch is called.
    let same_repository =
        integer(run, "repository_id", path)? == integer(run, "head_repository_id", path)?;
    let run_attempt = match run.get("run_attempt") {
        None | Some(Value::Null) => None,
        Some(_) => Some(integer(run, "run_attempt", path)?),
    };
    Ok(NamedArtifact {
        id: integer(value, "id", path)?.to_string(),
        size_bytes: integer(value, "size_in_bytes", path)?,
        expired: field(value, "expired", path)?
            .as_bool()
            .ok_or_else(|| missing("expired boolean", path))?,
        created_at: timestamp(value, "created_at", path)?,
        expires_at: nullable_timestamp(value, "expires_at", path)?,
        run_id: integer(run, "id", path)?.to_string(),
        run_attempt,
        head_branch: nullable(run, "head_branch", path)?,
        head_sha: sha(run, "head_sha", path)?,
        same_repository,
    })
}

fn host_commit(value: &Value, path: &str) -> HostQueryResult<CommitFacts> {
    let commit = field(value, "commit", path)?;
    Ok(CommitFacts {
        sha: sha(value, "sha", path)?,
        parents: array(value, "parents", path)?
            .iter()
            .map(|parent| sha(parent, "sha", path))
            .collect::<HostQueryResult<_>>()?,
        summary: crate::history::subject(&string(commit, "message", path)?),
        // The git author's name, never the address beside it, nor the GitHub account.
        author: string(field(commit, "author", path)?, "name", path)?,
        committed_at: timestamp(field(commit, "committer", path)?, "date", path)?,
        url: nullable(value, "html_url", path)?,
    })
}

// llmlint: ignore-end[changed_behavior_has_e2e]

/// The operating system the first label naming one names.
fn runner_os(labels: &[String]) -> Option<RunnerOs> {
    labels.iter().find_map(|label| {
        let label = label.to_ascii_lowercase();
        if label.starts_with("ubuntu") || label.starts_with("linux") {
            Some(RunnerOs::Linux)
        } else if label.starts_with("windows") {
            Some(RunnerOs::Windows)
        } else if label.starts_with("macos") {
            Some(RunnerOs::MacOs)
        } else {
            None
        }
    })
}

fn change(value: &Value, path: &str) -> HostQueryResult<Change> {
    Ok(Change {
        number: integer(value, "number", path)?,
        title: string(value, "title", path)?,
        state: string(value, "state", path)?,
        base_ref: string(field(value, "base", path)?, "ref", path)?,
        head_sha: sha(field(value, "head", path)?, "sha", path)?,
        created_at: timestamp(value, "created_at", path)?,
        merged_at: nullable_timestamp(value, "merged_at", path)?,
        merge_commit_sha: nullable_parsed(value, "merge_commit_sha", "commit", path)?,
    })
}

/// Percent-encode a caller's name for a URL path segment, `/` kept.
fn encode(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~' | b'/') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// One page of a response: its JSON, the next page's URL where `Link` names one, and
/// the `ETag` it was sent with, where it carried one this build can send back.
struct Page {
    body: Value,
    next: Option<String>,
    revision: Option<Etag>,
}

/// An `ETag` this build can send back as `If-None-Match`: only ever built by
/// [`Etag::parse`], so an empty, control-carrying or oversized one cannot be held.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Etag(String);

impl Etag {
    /// `value` as an `ETag`, where it is one `gh` can carry on its argument vector.
    fn parse(value: &str) -> Option<Self> {
        gh::sendable_etag(value).then(|| Self(value.to_owned()))
    }

    fn as_str(&self) -> &str {
        &self.0
    }

    /// The opaque revision an answer hands its caller.
    fn into_string(self) -> String {
        self.0
    }
}

/// What a request that may have been conditional was answered with.
enum Answered {
    /// Nothing changed since the revision it named; GitHub does not charge for it.
    NotModified,
    Page(Page),
}

/// Whether a listing's reader wants the next page.
enum Paging {
    More,
    Done,
}

/// `gh api` under the caller's token, counting every request it makes.
struct Reader {
    repository: String,
    token: String,
    requests: Vec<String>,
    /// The responses the host's allowance was charged for: every one but a 304.
    charged: u32,
}

impl Reader {
    /// A reader for `repository`, refusing before any request when no token is set.
    fn new(repository: &RepositorySlug) -> HostQueryResult<Self> {
        let token = TOKEN_VARIABLES
            .iter()
            .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()))
            .ok_or_else(|| {
                failed(
                    "no GitHub token: set GITHUB_TOKEN or GH_TOKEN to a token with actions: \
                     read, contents: read and pull-requests: read",
                )
            })?;
        Ok(Self {
            repository: repository.as_str().to_owned(),
            token,
            requests: Vec::new(),
            charged: 0,
        })
    }

    /// One archive GET. gh follows the REST redirect to the object-store bytes.
    fn download(&mut self, path: &str) -> HostQueryResult<Vec<u8>> {
        self.requests.push(path.to_owned());
        let answer = gh::output_with_env(
            &["api", "--method", "GET", path],
            &[("GH_TOKEN", &self.token)],
        )
        .map_err(|e| failed(format!("could not download {path}: {e}")))?;
        if !answer.status.success() {
            return Err(failed(format!(
                "artifact download failed for {path}: {}",
                String::from_utf8_lossy(&answer.stderr)
            )));
        }
        Ok(answer.stdout)
    }

    /// Run `query` against a reader for `repository`, attaching what it spent to any
    /// failure: a reader that could not be made spent nothing.
    fn answer<T>(
        repository: &RepositorySlug,
        query: impl FnOnce(&mut Self) -> HostQueryResult<T>,
    ) -> HostQueryResult<T> {
        let mut reader = Self::new(repository)?;
        let identity = format!("{}/{}", gh::HOST, repository.as_str());
        let _about = crate::usage::about(&identity, None);
        query(&mut reader).map_err(|error| HostQueryError {
            cost: reader.cost(),
            ..error
        })
    }

    fn cost(&self) -> QueryCost {
        QueryCost {
            graphql_points: 0,
            rest_requests: u32::try_from(self.requests.len()).unwrap_or(u32::MAX),
            requests: self.requests.clone(),
        }
    }

    /// Read a listing from `first`, handing each page to `visit` and following its
    /// `Link` to the next until there is none or `visit` has what it needs.
    fn walk(
        &mut self,
        first: String,
        what: &str,
        mut visit: impl FnMut(&Value, &str) -> HostQueryResult<Paging>,
    ) -> HostQueryResult<()> {
        let mut next = Some(first);
        while let Some(request) = next {
            let page = self.get(&request, what)?;
            next = match visit(&page.body, &path_of(&request)?)? {
                Paging::More => page.next,
                Paging::Done => None,
            };
        }
        Ok(())
    }

    /// [`Reader::walk`], from a `first` page already read for `request`, reading at
    /// most `max_pages` pages in all: whether the listing ended, or `visit` had what it
    /// needed, before the bound did.
    fn walk_from(
        &mut self,
        first: Page,
        request: &str,
        what: &str,
        max_pages: u32,
        mut visit: impl FnMut(&Value, &str) -> HostQueryResult<Paging>,
    ) -> HostQueryResult<bool> {
        let (mut page, mut path, mut read) = (first, path_of(request)?, 1);
        loop {
            let next = match visit(&page.body, &path)? {
                Paging::More => page.next,
                Paging::Done => None,
            };
            let Some(next) = next else {
                return Ok(true);
            };
            if read >= max_pages {
                return Ok(false);
            }
            page = self.get(&next, what)?;
            path = path_of(&next)?;
            read += 1;
        }
    }

    /// Ask GitHub for one page: `request` is an API path, or a `Link` URL.
    /// `what` names the thing asked about, for a refusal.
    fn get(&mut self, request: &str, what: &str) -> HostQueryResult<Page> {
        match self.send(request, what, None)? {
            Answered::Page(page) => Ok(page),
            // Only a conditional request is answered 304; one that was not is refused.
            Answered::NotModified => Err(failed(format!(
                "GitHub answered 304 for {} to a request that named no revision",
                path_of(request)?
            ))),
        }
    }

    /// Ask GitHub for one page, conditionally where `revision` names the `ETag` of an
    /// earlier answer. A followed `Link` is handed to `gh` as its path and query, which
    /// `gh` sends to the host it addresses every other request to.
    fn send(
        &mut self,
        request: &str,
        what: &str,
        revision: Option<&Etag>,
    ) -> HostQueryResult<Answered> {
        let path = path_of(request)?;
        self.requests.push(path.clone());
        let condition = revision.map(|revision| format!("If-None-Match: {}", revision.as_str()));
        let mut args = vec!["api", "--include", "--method", "GET"];
        if let Some(condition) = &condition {
            args.extend(["-H", condition]);
        }
        args.push(&path);
        let answer = gh::attempt_with_env(&args, &[("GH_TOKEN", self.token.as_str())])
            .map_err(|e| failed(format!("could not run gh for {path}: {e}")))?;
        let Some((status, headers, body)) = split_response(&answer.stdout) else {
            let detail = answer.detail();
            return Err(failed(format!(
                "gh failed for {path}: {}",
                if detail.is_empty() {
                    "it wrote nothing"
                } else {
                    &detail
                }
            )));
        };
        if status != gh::NOT_MODIFIED {
            self.charged += 1;
        }
        let sent_back = headers.get("etag").and_then(|etag| Etag::parse(etag));
        if status == gh::NOT_MODIFIED && revision.is_some() {
            return Ok(Answered::NotModified);
        }
        if status == 404 {
            return Err(failed(format!(
                "not found: {what} (GitHub answered 404 for {path})"
            )));
        }
        if !(200..300).contains(&status) {
            let message = serde_json::from_str::<Value>(body)
                .ok()
                .and_then(|v| v.get("message").and_then(Value::as_str).map(str::to_owned))
                .unwrap_or_else(|| answer.detail());
            return Err(failed(format!(
                "GitHub answered {status} for {path}: {message}"
            )));
        }
        // llmlint: ignore-block[changed_behavior_has_e2e] a `gh` that exits non-zero after
        // printing a success, a success that is not JSON, and a `Link` that is malformed or
        // leaves the API are refusals no recorded GitHub response or real `gh` reaches —
        // every endpoint read here answers JSON and links back to the API — and the
        // criteria forbid a hand-written response. Each is refused rather than read as an
        // answer or a shorter listing, which is what accepting it would report.
        if answer.code != Some(0) {
            return Err(failed(format!("gh failed for {path}: {}", answer.detail())));
        }
        let body: Value = serde_json::from_str(body)
            .map_err(|e| failed(format!("the response to {path} is not JSON: {e}")))?;
        let next = match headers.get("link") {
            Some(link) => next_link(link)
                .map_err(|reason| failed(format!("the Link header of {path} {reason}: {link}")))?
                .map(str::to_owned),
            None => None,
        };
        // llmlint: ignore-end[changed_behavior_has_e2e]
        Ok(Answered::Page(Page {
            body,
            next,
            revision: sent_back,
        }))
    }
}

/// The path and query string a request asks for: itself for an API path, and the
/// URL's own for a followed `Link`, which must point back at the API.
fn path_of(request: &str) -> HostQueryResult<String> {
    if !request.contains("://") {
        return Ok(request.to_owned());
    }
    request
        .strip_prefix(API_ORIGIN)
        .map(str::to_owned)
        .ok_or_else(|| {
            failed(format!(
                "GitHub named a next page outside {API_ORIGIN}, which is not followed: {request}"
            ))
        })
}

/// `gh api --include`'s output: the status line, the headers (names in lower case),
/// and the body.
fn split_response(stdout: &str) -> Option<(u16, BTreeMap<String, String>, &str)> {
    let (head, body) = stdout
        .split_once("\r\n\r\n")
        .or_else(|| stdout.split_once("\n\n"))
        .or_else(|| stdout.split_once("\n\r\n"))?;
    let mut lines = head.lines().map(|line| line.trim_end_matches('\r'));
    let status = lines.next()?;
    if !status.starts_with("HTTP/") {
        return None;
    }
    let status: u16 = status.split_whitespace().nth(1)?.parse().ok()?;
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        .collect();
    Some((status, headers, body))
}

/// The `rel="next"` URL of a `Link` header, where it names one; a header that is not
/// `<url>; rel="..."` entries, or a next page off the API, is a reason instead.
fn next_link(link: &str) -> std::result::Result<Option<&str>, String> {
    let mut next = None;
    for entry in link.split(',') {
        let (target, params) = entry
            .trim()
            .strip_prefix('<')
            .and_then(|rest| rest.split_once('>'))
            .ok_or("is malformed")?;
        let rel = params
            .split(';')
            .map(str::trim)
            .filter(|param| !param.is_empty())
            .map(|param| param.strip_prefix("rel=").ok_or("is malformed"))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        if rel.contains(&"\"next\"") {
            if !target.starts_with(API_ORIGIN) {
                return Err(format!("names a next page outside {API_ORIGIN}"));
            }
            next = Some(target);
        }
    }
    Ok(next)
}
