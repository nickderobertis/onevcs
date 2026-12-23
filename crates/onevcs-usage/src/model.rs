//! The record's types, and nothing else.
//!
//! `tests/record.rs` compiles this file a second time with the `JsonSchema` derives
//! `cfg(test)` switches on, which is how the committed schema is generated from these
//! types without a schema crate in a consumer's graph. So this module names nothing
//! outside itself.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

/// One GitHub request, as the tool that made it recorded it.
///
/// Serialised as one JSON object holding exactly these keys. It never holds an
/// argument, a query value, a body, a token or a credential.
///
/// A free-form field is text another program chose, so it is any string here and
/// `record()` cuts it to its bound. The bound counts the bytes of the serialised string,
/// escapes included and quotes excluded; a schema's `maxLength` can only count characters,
/// so it is the looser of the two and `read()` holds a line to the bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Record {
    /// The record shape: 1.
    #[cfg_attr(test, schemars(range(min = 1, max = 1)))]
    pub schema_version: u32,
    /// When the request was sent: RFC 3339 in UTC, to the millisecond.
    #[serde(with = "utc_millis")]
    #[cfg_attr(test, schemars(with = "String", extend("format" = "date-time")))]
    pub at: OffsetDateTime,
    /// The machine the request was made from.
    #[cfg_attr(test, schemars(length(max = 64)))]
    pub machine: String,
    /// The writer, such as `onevcs`.
    #[cfg_attr(test, schemars(length(max = 24)))]
    pub tool: String,
    /// The writer's version.
    #[cfg_attr(test, schemars(length(max = 24)))]
    pub tool_version: String,
    /// The executable file name of the process that asked, `unknown` where unreadable.
    #[cfg_attr(test, schemars(length(max = 64)))]
    pub caller: String,
    /// Which of GitHub's APIs was asked.
    pub kind: Kind,
    /// The HTTP method.
    // llmlint: ignore[invalid_states_unrepresentable] the contract makes this free-form and bounded by `record()`: a type that refused a method would drop the record of a request that was made.
    #[cfg_attr(test, schemars(length(max = 10)))]
    pub method: String,
    /// The request path with its repository as `{owner}/{repo}`, each all-digit segment as
    /// `{n}`, and its query reduced to sorted keys; `/graphql` for GraphQL.
    // llmlint: ignore[invalid_states_unrepresentable] the contract makes normalising a path the writer's and bounding it `record()`'s, whose cut routes are themselves no path a normaliser would admit.
    #[cfg_attr(test, schemars(length(max = 128)))]
    pub route: String,
    /// The GraphQL operation name, where the request names one.
    #[cfg_attr(test, schemars(length(max = 64)))]
    #[serde(deserialize_with = "present")]
    pub operation: Option<String>,
    /// The `owner/name` the path addresses.
    #[cfg_attr(test, schemars(length(max = 100)))]
    #[serde(deserialize_with = "present")]
    pub repository: Option<String>,
    /// The HTTP status, where there was a response.
    #[serde(deserialize_with = "present")]
    pub status: Option<u16>,
    /// What became of the request.
    pub outcome: Outcome,
    /// Whether the request was one of several in flight at once, so its `status`,
    /// `rate_limit` and `duration_ms` may belong to another of that burst.
    pub ambiguous: bool,
    /// Which limit refused the request; null for any outcome but `rate-limited`.
    #[serde(deserialize_with = "present")]
    pub rate_limit_kind: Option<RateLimitKind>,
    /// What the request cost.
    pub cost: Cost,
    /// The token the request used, as a fingerprint; null where none could be read.
    #[serde(deserialize_with = "present")]
    pub credential: Option<Credential>,
    /// What the response's `X-Ratelimit-*` headers said.
    #[serde(deserialize_with = "present")]
    pub rate_limit: Option<RateLimit>,
    /// How long the request took.
    #[serde(deserialize_with = "present")]
    pub duration_ms: Option<u64>,
    /// The GitHub Actions job the request was made in; null outside one.
    #[serde(deserialize_with = "present")]
    pub ci: Option<Ci>,
    /// The top-level agent-harness session the request was made from. `record()` writes
    /// its own answer here, whatever the record given holds.
    #[cfg_attr(test, schemars(length(max = 64)))]
    #[serde(deserialize_with = "present")]
    pub manager_session: Option<String>,
    /// The effective labels. `record()` writes its own answer here, as above.
    // llmlint: ignore[invalid_states_unrepresentable] the contract hands labels around as this map, as `labels()` answers it; `record()` replaces whatever is here with labels it has checked, and `read()` refuses a line whose labels are not of that shape.
    #[cfg_attr(test, schemars(extend(
        "propertyNames" = { "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$" },
        "additionalProperties" = { "type": "string", "maxLength": 256 },
    )))]
    pub labels: BTreeMap<String, String>,
    /// Whether `record()` shortened or removed labels to fit the size bound.
    pub labels_truncated: bool,
    /// How many labels `record()` removed whole to fit it.
    pub labels_removed: u16,
    /// Whether `record()` cut a field longer than its bound.
    pub fields_truncated: bool,
}

/// Which of GitHub's APIs a request asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// The REST API.
    Rest,
    /// The GraphQL API.
    Graphql,
}

/// What became of a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    /// A 1xx to 3xx response that was not a GraphQL rate-limit refusal.
    Answered,
    /// Any other status that was not a rate limit.
    Refused,
    /// A 403 or 429 sent because a window was exhausted, or a GraphQL response, HTTP 200
    /// included, whose `errors` hold an entry of type `RATE_LIMITED`.
    RateLimited,
    /// No response.
    Unanswered,
    /// Served from gh's own disk cache, which GitHub did not charge.
    Cached,
}

/// Which of GitHub's limits refused a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum RateLimitKind {
    /// An exhausted hourly window.
    Primary,
    /// A secondary (abuse) limit.
    Secondary,
}

/// What a request cost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Cost {
    /// What the amount counts.
    pub unit: CostUnit,
    /// How many of them.
    pub amount: u32,
    /// How the amount is known.
    pub basis: CostBasis,
}

/// What a cost counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum CostUnit {
    /// REST requests.
    Requests,
    /// GraphQL points.
    Points,
}

/// How a cost is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum CostBasis {
    /// A REST request: 1.
    Counted,
    /// `GET /rate_limit`, or an authenticated REST request answered 304 Not Modified, both of
    /// which GitHub documents as not counting against the primary rate limit: 0.
    Uncharged,
    /// The `rateLimit.cost` a GraphQL response carried.
    Reported,
    /// A GraphQL request whose cost GitHub did not report: 1, its documented minimum.
    LowerBound,
    /// A rate-limited refusal or a cached answer: 0.
    NotRun,
}

/// The token a request used, told apart without revealing it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Credential {
    /// Which token.
    pub fingerprint: Fingerprint,
    /// The token's kind, read from its prefix: `classic-pat` (`ghp_`), `fine-grained-pat`
    /// (`github_pat_`), `oauth` (`gho_`), `user-to-server` (`ghu_`), `installation`
    /// (`ghs_`), else `unknown`.
    // llmlint: ignore[invalid_states_unrepresentable] the contract makes this free-form with a bound of its own, so that a kind GitHub adds later is recorded without a new schema version.
    #[serde(rename = "type")]
    #[cfg_attr(test, schemars(length(max = 24)))]
    pub token_type: String,
}

/// The first 8 hex digits of the SHA-256 of a token, and no other text: a token handed
/// here by mistake is refused rather than written.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema), schemars(extend("pattern" = "^[0-9a-f]{8}$")))]
#[serde(try_from = "String", into = "String")]
pub struct Fingerprint(#[cfg_attr(test, schemars(regex(pattern = "^[0-9a-f]{8}$")))] String);

impl Fingerprint {
    /// The 8 digits.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Fingerprint {
    type Error = InvalidFingerprint;

    fn try_from(digits: String) -> Result<Self, InvalidFingerprint> {
        let lowercase_hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
        if digits.len() == 8 && digits.bytes().all(lowercase_hex) {
            Ok(Self(digits))
        } else {
            Err(InvalidFingerprint)
        }
    }
}

impl From<Fingerprint> for String {
    fn from(fingerprint: Fingerprint) -> Self {
        fingerprint.0
    }
}

/// The text is not 8 lowercase hex digits. It is not repeated here, because it may be a
/// token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidFingerprint;

impl std::fmt::Display for InvalidFingerprint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a credential fingerprint is 8 lowercase hex digits")
    }
}

impl std::error::Error for InvalidFingerprint {}

/// A response's `X-Ratelimit-*` headers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RateLimit {
    /// The window, such as `core` or `graphql`.
    #[cfg_attr(test, schemars(length(max = 32)))]
    pub resource: String,
    /// What the window allows.
    pub limit: u32,
    /// What is left of it.
    pub remaining: u32,
    /// What has been spent of it.
    pub used: u32,
    /// When it resets, in epoch seconds.
    pub reset: u32,
    /// Which counter these are, as `rate_limit_source` answers.
    pub source: RateLimitSource,
}

/// Which counter a rate-limit reading came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum RateLimitSource {
    /// A response to `GET /rate_limit`, whose counter is not trusted as the account total.
    RateLimitEndpoint,
    /// Every other response, refusals included.
    Charged,
}

/// The GitHub Actions job a request was made in. One job instance is identified by every
/// field but `runner_os` together, never by fewer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Ci {
    /// `GITHUB_REPOSITORY`.
    #[cfg_attr(test, schemars(length(max = 100)))]
    pub repository: String,
    /// `GITHUB_WORKFLOW`.
    #[cfg_attr(test, schemars(length(max = 64)))]
    pub workflow: String,
    /// `GITHUB_JOB`.
    #[cfg_attr(test, schemars(length(max = 64)))]
    pub job: String,
    /// `GITHUB_RUN_ID`.
    #[cfg_attr(test, schemars(length(max = 20)))]
    pub run_id: String,
    /// `GITHUB_RUN_ATTEMPT`.
    #[cfg_attr(test, schemars(length(max = 10)))]
    pub run_attempt: String,
    /// `ONEVCS_USAGE_CI_INSTANCE`, the empty string where it is unset.
    #[cfg_attr(test, schemars(length(max = 32)))]
    pub instance: String,
    /// `RUNNER_OS`.
    #[cfg_attr(test, schemars(length(max = 16)))]
    pub runner_os: String,
}

/// Reads a nullable key that must still be there: `serde` takes an absent `Option` for a
/// null one unless a function is named.
fn present<'de, D, T>(from: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::deserialize(from)
}

/// RFC 3339 in UTC with exactly three subsecond digits, which `time`'s own RFC 3339
/// format does not promise.
mod utc_millis {
    use serde::{de, ser, Deserialize, Deserializer, Serializer};
    use time::format_description::{well_known::Rfc3339, BorrowedFormatItem};
    use time::macros::format_description;
    use time::{OffsetDateTime, UtcOffset};

    const FORMAT: &[BorrowedFormatItem<'_>] =
        format_description!("[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:3]Z");

    pub fn serialize<S: Serializer>(at: &OffsetDateTime, to: S) -> Result<S::Ok, S::Error> {
        let utc = at
            .checked_to_offset(UtcOffset::UTC)
            .ok_or_else(|| ser::Error::custom("the time has no UTC form"))?;
        to.serialize_str(&utc.format(FORMAT).map_err(ser::Error::custom)?)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<OffsetDateTime, D::Error> {
        let text = String::deserialize(from)?;
        OffsetDateTime::parse(&text, &Rfc3339).map_err(de::Error::custom)
    }
}
