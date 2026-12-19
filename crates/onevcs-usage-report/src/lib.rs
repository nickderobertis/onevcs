//! Where a window of GitHub quota went: `onevcs usage report`.
//!
//! Every figure comes from records the callers already wrote: this machine's store and,
//! only where a caller asks, the artifacts CI jobs kept. Three rules shape the module.
//!
//! - **A total is a reading, never a sum or an estimate.** It is the highest `used` a
//!   charged response carried; spend is what the records add up to; and what separates
//!   the two is one remainder attributed to nobody.
//! - **An owner is proved, never inferred.** Two accounts can share a limit and a reset
//!   second, so only GitHub naming one account for two tokens joins them, and a token
//!   whose account is unknown turns every remainder it could change into a range.
//! - **The report is itself a caller.** Every request goes through `requests`,
//!   which counts it and stops at its `REQUEST_CEILING`.
//!
//! The crate answers; the program it runs in, a [`Host`], sends the requests and takes the
//! locks.

#![warn(missing_docs)]
#![forbid(unsafe_code)]

use std::fmt;
use std::path::Path;
use std::str::FromStr;

use time::format_description::well_known::Rfc3339;
use time::macros::format_description;
use time::OffsetDateTime;

mod answer;
mod ci;
mod group;
mod host;
mod owner;
mod render;
mod requests;
mod select;
mod window;

pub use answer::Report;
pub use host::{Host, Response, Unanswered};

/// One hour in seconds: the length of every window GitHub meters.
const HOUR: i64 = 3600;

/// How far apart two `reset` values may be and still name one window.
const SAME_RESET: i64 = 60;

/// A question for [`report`], naming repositories as its [`Host`] does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportRequest<Repository> {
    /// Which window or windows to answer.
    pub window: WindowChoice,
    /// Only this rate-limit resource, such as `core`; every resource where `None`.
    pub resource: Option<ResourceName>,
    /// What to group calls by; [`Dimension::DEFAULTS`] where empty.
    pub by: Vec<Dimension>,
    /// The CI jobs whose records to fetch; none where `None`.
    pub ci: Option<CiRequest<Repository>>,
}

/// Which CI jobs' records a report fetches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CiRequest<Repository> {
    /// The repositories whose jobs are asked about.
    pub scope: CiScope<Repository>,
    /// Whether each repository is listed again, or a kept listing may answer.
    pub listings: Listings,
}

/// Whether a repository's kept artifact listing may answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listings {
    /// A listing that already covers the hours asked about is not taken again.
    Kept,
    /// Every repository is listed again.
    Refreshed,
}

/// The repositories a report fetches CI records from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CiScope<Repository> {
    /// Every GitHub repository registered on this machine.
    Registered,
    /// These repositories.
    Repositories(Vec<Repository>),
}

impl<Repository: FromStr> FromStr for CiScope<Repository> {
    type Err = Repository::Err;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text == "registered" {
            return Ok(Self::Registered);
        }
        text.split(',')
            .map(str::parse)
            .collect::<Result<_, _>>()
            .map(Self::Repositories)
    }
}

/// A rate-limit resource's name, such as `core` or `graphql`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceName(String);

impl ResourceName {
    /// The name as GitHub writes it.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for ResourceName {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let named = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_';
        if (1..=32).contains(&text.len()) && text.bytes().all(named) {
            Ok(Self(text.to_owned()))
        } else {
            Err(format!(
                "{text:?} is not a rate-limit resource: expected a name such as core or graphql"
            ))
        }
    }
}

/// Which window or windows a report answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowChoice {
    /// Each owner's live window.
    Current,
    /// The latest window this machine recorded running out.
    LastExhausted,
    /// The window resetting at this epoch second.
    Reset(u32),
    /// Every window overlapping this range, each whole.
    Range(WindowRange),
}

/// A range of time that ends after it begins, to the second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowRange {
    from: u32,
    to: u32,
}

impl WindowRange {
    /// The range from `from` up to `to`, both epoch seconds, or `None` where it is empty.
    pub fn new(from: u32, to: u32) -> Option<Self> {
        (from < to).then_some(Self { from, to })
    }
}

impl FromStr for WindowChoice {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let wrong = || {
            format!(
                "{text:?} is not a window: expected current, last-exhausted, the epoch second it \
                 resets at, or <from>..<to>, each an epoch second or an RFC 3339 time, <from> \
                 before <to>"
            )
        };
        match text {
            "current" => return Ok(Self::Current),
            "last-exhausted" => return Ok(Self::LastExhausted),
            _ => {}
        }
        match text.split_once("..") {
            None => text.parse().map(Self::Reset).map_err(|_| wrong()),
            Some((from, to)) => moment(from)
                .zip(moment(to))
                .and_then(|(from, to)| WindowRange::new(from, to))
                .map(Self::Range)
                .ok_or_else(wrong),
        }
    }
}

fn moment(text: &str) -> Option<u32> {
    text.parse().ok().or_else(|| {
        let at = OffsetDateTime::parse(text, &Rfc3339).ok()?;
        u32::try_from(at.unix_timestamp()).ok()
    })
}

impl fmt::Display for WindowChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Current => f.write_str("current"),
            Self::LastExhausted => f.write_str("last-exhausted"),
            Self::Reset(reset) => write!(f, "{reset}"),
            Self::Range(range) => write!(f, "{}..{}", range.from, range.to),
        }
    }
}

/// What a report groups calls by.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Dimension {
    /// The machine the call was made from; a CI job's runner is its machine.
    Machine,
    /// The manager session, split into its own calls and those of each run it launched.
    ManagerSession,
    /// The CI job instance.
    Ci,
    /// The tool that made the call.
    Tool,
    /// The program that asked the tool.
    Caller,
    /// REST or GraphQL.
    Kind,
    /// The normalised request path.
    Route,
    /// The repository the path addresses.
    Repository,
    /// What became of the call.
    Outcome,
    /// The value of one label.
    Label(LabelKey),
}

impl Dimension {
    /// What a report groups by where nothing else is asked for.
    pub const DEFAULTS: [Self; 5] = [
        Self::Machine,
        Self::Ci,
        Self::Tool,
        Self::Caller,
        Self::Kind,
    ];

    const NAMED: [(&'static str, Self); 9] = [
        ("machine", Self::Machine),
        ("manager-session", Self::ManagerSession),
        ("ci", Self::Ci),
        ("tool", Self::Tool),
        ("caller", Self::Caller),
        ("kind", Self::Kind),
        ("route", Self::Route),
        ("repository", Self::Repository),
        ("outcome", Self::Outcome),
    ];
}

impl fmt::Display for Dimension {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Self::Label(key) = self {
            return write!(f, "label:{}", key.0);
        }
        let name = Self::NAMED.iter().find(|(_, named)| named == self);
        f.write_str(name.map_or("", |(name, _)| name))
    }
}

impl FromStr for Dimension {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        if let Some(key) = text.strip_prefix("label:") {
            return key.parse().map(Self::Label);
        }
        Self::NAMED
            .into_iter()
            .find(|(name, _)| *name == text)
            .map(|(_, dimension)| dimension)
            .ok_or_else(|| {
                let names: Vec<&str> = Self::NAMED.iter().map(|(name, _)| *name).collect();
                format!(
                    "{text:?} is not a dimension: expected one of {} or label:<key>",
                    names.join(", ")
                )
            })
    }
}

/// The key of a label a record carries: the shape [`onevcs_usage::LABELS_ENV`] states, which
/// the suite holds this parser to against the one that decides what a record keeps.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct LabelKey(String);

impl LabelKey {
    /// The key as a record spells it.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for LabelKey {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let first = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
        if text.len() <= 64
            && text.bytes().next().is_some_and(first)
            && text.bytes().all(|b| first(b) || b"._-".contains(&b))
        {
            Ok(Self(text.to_owned()))
        } else {
            Err(format!(
                "{text:?} is not a label key: expected at most 64 of a-z, 0-9, '.', '_' and '-', \
                 beginning with a letter or digit"
            ))
        }
    }
}

/// Answers where the windows `request` names went.
///
/// Sends GitHub nothing but a token's account lookup that is due and, where
/// [`ReportRequest::ci`] asks, the artifact listings and downloads those windows need:
/// 60 requests at most. A request GitHub refuses, or one past that stop, leaves its spend
/// in the remainder and is named in the report rather than failing it.
pub fn report<H: Host>(
    host: &H,
    request: &ReportRequest<H::Repository>,
) -> Result<Report, H::Error> {
    let root = onevcs_usage::root().ok_or_else(|| {
        H::refusal(format!(
            "this machine has no usage store to read: {} or ONEVCS_HOME is set but empty, or no \
             home directory is known; set {} to a directory",
            onevcs_usage::DIR_ENV,
            onevcs_usage::DIR_ENV,
        ))
    })?;
    select::answer(host, &root, request, OffsetDateTime::now_utc())
}

/// Epoch seconds as a time; every value a report holds is a `u32` or a clock's, which all
/// name one.
fn at_epoch(seconds: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(seconds).unwrap_or(OffsetDateTime::UNIX_EPOCH)
}

/// One moment as every record spells one: RFC 3339 in UTC, to the millisecond.
fn stamp(at: OffsetDateTime) -> String {
    let spelled =
        format_description!("[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:3]Z");
    at.to_offset(time::UtcOffset::UTC)
        .format(spelled)
        .unwrap_or_else(|_| "1970-01-01T00:00:00.000Z".to_owned())
}

/// Every record under `root` from `from` up to `to`, and how many lines or files there
/// could not be read.
fn records(root: &Path, from: i64, to: i64) -> (Vec<onevcs_usage::Record>, Unreadable) {
    let mut unreadable = Unreadable::default();
    let records = onevcs_usage::read(root, at_epoch(from), at_epoch(to))
        .filter_map(|record| record.map_err(|error| unreadable.note(&error)).ok())
        .collect();
    (records, unreadable)
}

/// What a read of records passed over.
#[derive(Debug, Clone, Default)]
struct Unreadable {
    count: u64,
    first: Option<String>,
}

impl Unreadable {
    fn note(&mut self, error: &onevcs_usage::Error) {
        self.count += 1;
        self.first.get_or_insert_with(|| error.to_string());
    }

    fn add(&mut self, other: Self) {
        self.count += other.count;
        self.first = self.first.take().or(other.first);
    }
}
