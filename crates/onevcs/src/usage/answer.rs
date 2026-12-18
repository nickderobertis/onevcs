//! What a report answers with. Its two renderings — this shape as JSON and
//! [`render`](super::render)'s text — are its surface, so its fields are nobody's to name.

use std::collections::{BTreeMap, BTreeSet};

use onevcs_usage::{CostUnit, Outcome, RateLimitKind, Record};
use serde::Serialize;

use super::ci::CiSources;
use super::group::{JobInstance, Split};
use super::owner::{Accounts, Owner};
use super::requests::Sent;
use super::window::{self, Ledger, Reading, Window};
use super::{Dimension, HOUR, SAME_RESET};
use crate::ids;

/// What a remainder is, said wherever one is printed.
pub(super) const NOT_READ_HERE: &str =
    "spend not read here: other machines, CI jobs not fetched, callers nothing instruments and \
     tools bypassing gh; attributed to no tool, job or caller";

/// Where the windows a [`ReportRequest`](super::ReportRequest) named went, by owner.
///
/// Serialises as the versioned object `onevcs usage report --json` prints; its
/// [`Display`](std::fmt::Display) is the same answer for a person.
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub(super) schema_version: u32,
    pub(super) asked: String,
    pub(super) sources: Sources,
    pub(super) windows: Vec<WindowAnswer>,
    /// What the figures above cannot say for themselves.
    pub(super) statements: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct Sources {
    pub machine: String,
    pub ci: Option<CiSources>,
    pub requests: Sent,
    /// Lines and files of either source that could not be read as records.
    pub unreadable: u64,
}

/// One window of time: each owner whose quota window it is, and who else called in it.
#[derive(Debug, Clone, Serialize)]
pub(super) struct WindowAnswer {
    /// Null where each section's own window is the answer, as for the live ones.
    pub reset: Option<i64>,
    pub from: String,
    pub to: String,
    pub exhausted_at: Option<String>,
    pub sections: Vec<Section>,
    pub other_windows: Vec<OtherWindow>,
    /// Why there is no figure, where no record read falls in the window.
    pub nothing_recorded: Option<NothingRecorded>,
}

/// The answer for a window no record falls in: no reading, so no figure.
#[derive(Debug, Clone, Serialize)]
pub(super) struct NothingRecorded {
    /// Null, as `remainder` is: what is not known is said to be, never left out.
    pub total: (),
    pub remainder: (),
    pub because: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub(super) enum OwnerName {
    Account {
        login: String,
        id: u64,
    },
    Credential {
        fingerprint: String,
        #[serde(rename = "type")]
        token_type: String,
        /// Whether it belongs to an account nobody has named.
        account_unknown: bool,
    },
    Unidentified,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub(super) struct Token {
    pub fingerprint: String,
    #[serde(rename = "type")]
    pub token_type: String,
}

/// One owner's window of one resource.
#[derive(Debug, Clone, Serialize)]
pub(super) struct Section {
    pub owner: OwnerName,
    /// Every token whose calls or readings the section holds.
    pub tokens: Vec<Token>,
    pub resource: String,
    pub unit: CostUnit,
    pub from: String,
    pub reset: Option<i64>,
    pub exhausted_at: Option<String>,
    #[serde(flatten)]
    pub figures: Figures,
    pub recorded_spend: Amount,
    pub may_be_one_account_with: Vec<OwnerName>,
    /// What `GET /rate_limit` said beside the window, which sets nothing.
    pub rate_limit_endpoint: Option<EndpointReading>,
    pub labels_truncated: usize,
    pub fields_truncated: usize,
    pub answered: Split,
    pub after_exhaustion: AfterExhaustion,
}

/// A total and the remainder it leaves, or why there is neither. Each form writes all
/// three keys, the ones it has nothing for as null.
#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub(super) enum Figures {
    Known {
        total: Total,
        total_unknown_because: (),
        remainder: RemainderAnswer,
    },
    Unknown {
        total: (),
        total_unknown_because: &'static str,
        remainder: (),
    },
}

impl Figures {
    fn unknown(because: &'static str) -> Self {
        Self::Unknown {
            total: (),
            total_unknown_because: because,
            remainder: (),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct Total {
    pub used: u32,
    pub limit: u32,
    pub read_at: String,
    /// Whether the window's readings disagree about when it resets.
    pub uncertain: bool,
    pub sequences: Vec<Sequence>,
}

/// The readings that share one `reset`.
#[derive(Debug, Clone, Serialize)]
pub(super) struct Sequence {
    pub reset: u32,
    pub highest_used: u32,
    pub read_at: String,
    pub fingerprints: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub(super) struct Amount {
    pub amount: u64,
    pub at_least: bool,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct RemainderAnswer {
    pub low: u64,
    pub high: u64,
    pub at_most: bool,
    pub is: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct EndpointReading {
    pub label: &'static str,
    pub used: u32,
    pub limit: u32,
    pub reset: u32,
    pub read_at: String,
    pub readings: usize,
}

/// The calls GitHub refused for a rate limit, by which limit refused them.
#[derive(Debug, Clone, Serialize)]
pub(super) struct AfterExhaustion {
    pub calls: usize,
    pub primary: Split,
    pub secondary: Split,
    /// Refusals whose record names neither limit.
    pub unspecified: Split,
}

/// Another window that calls in the same hour were charged to.
#[derive(Debug, Clone, Serialize)]
pub(super) struct OtherWindow {
    pub owner: OwnerName,
    pub resource: String,
    /// What to ask `--window` for.
    pub reset: i64,
    pub calls: usize,
    pub highest_used: Option<u32>,
    pub limit: Option<u32>,
    pub read_at: Option<String>,
}

/// Turns a ledger's windows into sections, under one request's grouping.
pub(super) struct Sections<'l, 'a> {
    pub ledger: &'l Ledger<'a>,
    pub accounts: &'l Accounts,
    pub by: Vec<Dimension>,
}

impl<'a> Sections<'_, 'a> {
    fn name(&self, owner: &Owner) -> OwnerName {
        match owner {
            Owner::Account(id) => OwnerName::Account {
                login: self.accounts.login(*id).to_owned(),
                id: *id,
            },
            Owner::Credential {
                fingerprint,
                token_type,
            } => OwnerName::Credential {
                fingerprint: fingerprint.clone(),
                token_type: token_type.clone(),
                account_unknown: owner.account_is_unknown(),
            },
            Owner::Unidentified => OwnerName::Unidentified,
        }
    }

    pub fn window(&self, window: &Window<'a>) -> Section {
        let others = window::may_share(window, &self.ledger.windows);
        let mut section = self.unread(&window.owner, &window.resource, &window.calls, {
            let (starts, last) = (window.resets.starts(), window.resets.last);
            (starts, last + SAME_RESET)
        });
        for reading in &window.readings {
            section.tokens.extend(self.token(window, reading));
        }
        section.tokens.sort();
        section.tokens.dedup();
        section.reset = Some(window.resets.last);
        section.exhausted_at = window.exhausted_at().map(ids::stamp);
        section.figures = match (window.highest(), window::remainder(window, &others)) {
            (Some(highest), Some(remainder)) => Figures::Known {
                total: total(window, highest),
                total_unknown_because: (),
                remainder: RemainderAnswer {
                    low: remainder.low,
                    high: remainder.high,
                    at_most: remainder.at_most,
                    is: NOT_READ_HERE,
                },
            },
            _ => Figures::unknown(
                "every reading in it may belong to another request of the same burst",
            ),
        };
        section.may_be_one_account_with = others.iter().map(|o| self.name(&o.owner)).collect();
        section
    }

    /// The token a reading was taken under. Every one of them is in the window's own
    /// calls but for a call that straddled the reset.
    fn token(&self, window: &Window<'_>, reading: &Reading) -> Option<Token> {
        let fingerprint = reading.fingerprint.clone()?;
        let token_type = window
            .calls
            .iter()
            .filter_map(|call| call.credential.as_ref())
            .find(|credential| credential.fingerprint.as_str() == fingerprint)?
            .token_type
            .clone();
        Some(Token {
            fingerprint,
            token_type,
        })
    }

    /// An owner's calls in `span` that no charged reading gives a total for.
    pub fn unread(
        &self,
        owner: &Owner,
        resource: &str,
        calls: &[&Record],
        span: (i64, i64),
    ) -> Section {
        let counted: Vec<&Record> = calls
            .iter()
            .filter(|call| call.outcome != Outcome::Cached)
            .copied()
            .collect();
        let (refused, answered): (Vec<&Record>, Vec<&Record>) = counted
            .iter()
            .partition(|call| call.outcome == Outcome::RateLimited);
        let refused_by = |kind: Option<RateLimitKind>| {
            let calls: Vec<&Record> = refused
                .iter()
                .filter(|call| call.rate_limit_kind == kind)
                .copied()
                .collect();
            Split::new(&calls, &self.by)
        };
        let spend = window::spend(answered.iter().copied());
        let tokens: BTreeSet<Token> = calls
            .iter()
            .filter_map(|call| call.credential.as_ref())
            .map(|credential| Token {
                fingerprint: credential.fingerprint.as_str().to_owned(),
                token_type: credential.token_type.clone(),
            })
            .collect();
        Section {
            owner: self.name(owner),
            tokens: tokens.into_iter().collect(),
            resource: resource.to_owned(),
            unit: if resource == "graphql" {
                CostUnit::Points
            } else {
                CostUnit::Requests
            },
            from: ids::stamp(super::at_epoch(span.0)),
            reset: None,
            exhausted_at: None,
            figures: Figures::unknown(
                "none of its recorded calls carried a charged rate-limit reading",
            ),
            recorded_spend: Amount {
                amount: spend.amount,
                at_least: spend.at_least,
            },
            may_be_one_account_with: Vec::new(),
            rate_limit_endpoint: self.endpoint(owner, resource, span),
            labels_truncated: calls.iter().filter(|call| call.labels_truncated).count(),
            fields_truncated: calls.iter().filter(|call| call.fields_truncated).count(),
            answered: Split::new(&answered, &self.by),
            after_exhaustion: AfterExhaustion {
                calls: refused.len(),
                primary: refused_by(Some(RateLimitKind::Primary)),
                secondary: refused_by(Some(RateLimitKind::Secondary)),
                unspecified: refused_by(None),
            },
        }
    }

    fn endpoint(
        &self,
        owner: &Owner,
        resource: &str,
        (from, to): (i64, i64),
    ) -> Option<EndpointReading> {
        let beside: Vec<&Reading> = self
            .ledger
            .endpoint
            .iter()
            .filter(|loose| loose.owner == *owner && loose.resource == resource)
            .map(|loose| &loose.item)
            .filter(|reading| i64::from(reading.reset) > from && i64::from(reading.reset) <= to)
            .collect();
        let highest = window::highest(beside.iter().copied())?;
        Some(EndpointReading {
            label: "GET /rate_limit",
            used: highest.used,
            limit: highest.limit,
            reset: highest.reset,
            read_at: ids::stamp(highest.at),
            readings: beside.len(),
        })
    }

    pub fn other(&self, window: &Window<'_>, calls: usize) -> OtherWindow {
        let highest = window.highest();
        OtherWindow {
            owner: self.name(&window.owner),
            resource: window.resource.clone(),
            reset: window.resets.last,
            calls,
            highest_used: highest.map(|reading| reading.used),
            limit: highest.map(|reading| reading.limit),
            read_at: highest.map(|reading| ids::stamp(reading.at)),
        }
    }
}

fn total(window: &Window<'_>, highest: &Reading) -> Total {
    let mut by_reset: BTreeMap<u32, Vec<&Reading>> = BTreeMap::new();
    for reading in window.readings.iter().filter(|reading| !reading.ambiguous) {
        by_reset.entry(reading.reset).or_default().push(reading);
    }
    let sequences: Vec<Sequence> = by_reset
        .into_iter()
        .filter_map(|(reset, readings)| {
            let highest = window::highest(readings.iter().copied())?;
            let fingerprints: BTreeSet<String> = readings
                .iter()
                .filter_map(|reading| reading.fingerprint.clone())
                .collect();
            Some(Sequence {
                reset,
                highest_used: highest.used,
                read_at: ids::stamp(highest.at),
                fingerprints: fingerprints.into_iter().collect(),
            })
        })
        .collect();
    Total {
        used: highest.used,
        limit: highest.limit,
        read_at: ids::stamp(highest.at),
        uncertain: sequences.len() > 1,
        sequences,
    }
}

/// The window of time `from` to `to`, before anything is said to have happened in it.
pub(super) fn empty_window(reset: Option<i64>, from: i64, to: i64) -> WindowAnswer {
    let stamp = |seconds| ids::stamp(super::at_epoch(seconds));
    WindowAnswer {
        reset,
        from: stamp(from),
        to: stamp(to),
        exhausted_at: None,
        sections: Vec::new(),
        other_windows: Vec::new(),
        nothing_recorded: None,
    }
}

/// The hour that ends at `reset`.
pub(super) fn hour_before(reset: i64) -> std::ops::Range<i64> {
    reset - HOUR..reset
}

/// The CI job a set of one artifact's records was made in.
pub(super) fn job_of(records: &[Record]) -> Option<JobInstance> {
    records
        .iter()
        .find_map(|record| record.ci.as_ref())
        .map(JobInstance::from)
}

/// When the first of `sections` ran out, where any did.
pub(super) fn earliest(sections: &[Section]) -> Option<String> {
    sections
        .iter()
        .filter_map(|section| section.exhausted_at.clone())
        .min()
}

impl Report {
    /// How this build's answer is shaped.
    pub(super) const SCHEMA_VERSION: u32 = 1;
}
