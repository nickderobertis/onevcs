//! Which window each record belongs to, and what one owner's window adds up to.

use std::collections::{BTreeMap, BTreeSet};

use onevcs_usage::{CostBasis, Kind, Outcome, RateLimitKind, RateLimitSource, Record};
use time::OffsetDateTime;

use super::owner::{Accounts, Owner};
use super::{HOUR, SAME_RESET};

/// What one response's headers said, and the call that carried it.
#[derive(Debug, Clone)]
pub(super) struct Reading {
    pub at: OffsetDateTime,
    pub used: u32,
    pub limit: u32,
    pub remaining: u32,
    pub reset: u32,
    pub fingerprint: Option<String>,
    /// Whether it may belong to another request of the same burst.
    pub ambiguous: bool,
}

impl Reading {
    fn of(record: &Record) -> Option<(&str, RateLimitSource, Self)> {
        let limit = record.rate_limit.as_ref()?;
        let reading = Self {
            at: record.at,
            used: limit.used,
            limit: limit.limit,
            remaining: limit.remaining,
            reset: limit.reset,
            fingerprint: record
                .credential
                .as_ref()
                .map(|credential| credential.fingerprint.as_str().to_owned()),
            ambiguous: record.ambiguous,
        };
        Some((&limit.resource, limit.source, reading))
    }
}

/// The resource a call is charged against. Its reading's, except where that contradicts
/// which API was asked, as a burst's borrowed reading can.
fn resource_of(record: &Record) -> &str {
    match (record.kind, &record.rate_limit) {
        (Kind::Graphql, _) => "graphql",
        (Kind::Rest, Some(reading)) if reading.resource != "graphql" => &reading.resource,
        (Kind::Rest, _) => "core",
    }
}

/// The reset values of one window's readings, the first and the last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Resets {
    pub first: i64,
    pub last: i64,
}

impl Resets {
    pub fn starts(self) -> i64 {
        self.first - HOUR
    }

    /// Whether a call made at `at` falls in the window.
    fn holds(self, at: i64) -> bool {
        (self.starts()..self.last).contains(&at)
    }

    /// How far `reset` is from the window's own resets.
    pub fn distance(self, reset: i64) -> i64 {
        (self.first - reset).max(reset - self.last).max(0)
    }
}

/// One owner's window of one resource: the calls in it and the readings that define it.
#[derive(Debug, Clone)]
pub(super) struct Window<'a> {
    pub owner: Owner,
    pub resource: String,
    pub resets: Resets,
    /// The window's charged readings, in the order they were taken.
    pub readings: Vec<Reading>,
    pub calls: Vec<&'a Record>,
}

impl Window<'_> {
    /// The reading with the highest `used`, and the earliest call that carried it.
    pub fn highest(&self) -> Option<&Reading> {
        highest(self.readings.iter().filter(|reading| !reading.ambiguous))
    }

    pub fn exhausted_at(&self) -> Option<OffsetDateTime> {
        let readings = self
            .readings
            .iter()
            .filter(|reading| reading.remaining == 0);
        let refusals = self
            .calls
            .iter()
            .filter(|call| call.rate_limit_kind == Some(RateLimitKind::Primary));
        readings
            .map(|reading| reading.at)
            .chain(refusals.map(|call| call.at))
            .min()
    }
}

pub(super) fn highest<'r>(readings: impl Iterator<Item = &'r Reading>) -> Option<&'r Reading> {
    readings.reduce(|best, next| {
        let ahead = (next.used, best.at) > (best.used, next.at);
        if ahead {
            next
        } else {
            best
        }
    })
}

/// A call or reading no window of its owner holds.
pub(super) struct Loose<'a, T> {
    pub owner: Owner,
    pub resource: &'a str,
    pub item: T,
}

/// Every record a report read, sorted into its owners' windows.
pub(super) struct Ledger<'a> {
    pub windows: Vec<Window<'a>>,
    /// Calls at a time no charged reading of their owner's covers.
    pub loose: Vec<Loose<'a, &'a Record>>,
    /// What `GET /rate_limit` answered, which defines no window.
    pub endpoint: Vec<Loose<'a, Reading>>,
}

impl<'a> Ledger<'a> {
    pub fn new(records: &'a [Record], accounts: &Accounts) -> Self {
        type Readings<'a> = BTreeMap<(Owner, &'a str), Vec<Reading>>;
        let mut charged = Readings::new();
        let mut endpoint = Vec::new();
        for record in records {
            let Some((resource, source, reading)) = Reading::of(record) else {
                continue;
            };
            let owner = accounts.owner_of(record.credential.as_ref());
            match source {
                RateLimitSource::Charged if record.outcome != Outcome::Cached => {
                    charged.entry((owner, resource)).or_default().push(reading)
                }
                RateLimitSource::Charged => {}
                RateLimitSource::RateLimitEndpoint => endpoint.push(Loose {
                    owner,
                    resource,
                    item: reading,
                }),
            }
        }

        let mut windows: BTreeMap<(Owner, &str), Vec<Window<'a>>> = BTreeMap::new();
        for ((owner, resource), mut readings) in charged {
            readings.sort_by_key(|reading| (reading.reset, reading.at));
            let mut owned: Vec<Window<'a>> = Vec::new();
            for reading in readings {
                let reset = i64::from(reading.reset);
                match owned.last_mut() {
                    Some(window) if reset - window.resets.first <= SAME_RESET => {
                        window.resets.last = reset;
                        window.readings.push(reading);
                    }
                    _ => owned.push(Window {
                        owner: owner.clone(),
                        resource: resource.to_owned(),
                        resets: Resets {
                            first: reset,
                            last: reset,
                        },
                        readings: vec![reading],
                        calls: Vec::new(),
                    }),
                }
            }
            windows.insert((owner, resource), owned);
        }

        let mut loose = Vec::new();
        for record in records {
            let resource = resource_of(record);
            let key = (accounts.owner_of(record.credential.as_ref()), resource);
            let place = windows
                .get(&key)
                .and_then(|owned| place(owned, record, resource));
            match (place, windows.get_mut(&key)) {
                (Some(place), Some(owned)) => owned[place].calls.push(record),
                _ => loose.push(Loose {
                    owner: key.0,
                    resource,
                    item: record,
                }),
            }
        }
        Self {
            windows: windows.into_values().flatten().collect(),
            loose,
            endpoint,
        }
    }
}

/// Which of its owner's windows a call counts in: the one its own time falls in, its
/// reading deciding only where two overlap or none holds that time.
fn place(owned: &[Window<'_>], record: &Record, resource: &str) -> Option<usize> {
    let at = record.at.unix_timestamp();
    let named = record
        .rate_limit
        .as_ref()
        .filter(|reading| {
            reading.source == RateLimitSource::Charged && reading.resource == resource
        })
        .and_then(|reading| {
            let reset = i64::from(reading.reset);
            owned
                .iter()
                .position(|window| window.resets.distance(reset) == 0)
        });
    named
        .filter(|named| owned[*named].resets.holds(at))
        .or_else(|| owned.iter().position(|window| window.resets.holds(at)))
        .or(named)
}

/// What recorded calls cost, in their resource's own unit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Spend {
    pub amount: u64,
    /// Whether GitHub left a call's cost unreported, so the amount is a floor.
    pub at_least: bool,
}

pub(super) fn spend<'r>(calls: impl Iterator<Item = &'r Record>) -> Spend {
    calls.fold(Spend::default(), |spend, call| Spend {
        amount: spend.amount + u64::from(call.cost.amount),
        at_least: spend.at_least || call.cost.basis == CostBasis::LowerBound,
    })
}

/// What an owner spent that a report did not read: one figure, or a range where another
/// owner may be the same account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Remainder {
    pub low: u64,
    pub high: u64,
    /// Whether the spend subtracted is a floor, so each end is a ceiling.
    pub at_most: bool,
}

/// One window as the remainder rule sees it.
struct Stake<'w, 'a> {
    window: &'w Window<'a>,
    total: u64,
    spend: Spend,
}

impl<'w, 'a> Stake<'w, 'a> {
    fn of(window: &'w Window<'a>) -> Self {
        Self {
            window,
            total: window.highest().map_or(0, |reading| reading.used.into()),
            spend: spend(window.calls.iter().copied()),
        }
    }

    fn is_known(&self) -> bool {
        matches!(self.window.owner, Owner::Account(_))
    }

    /// Whether the window could still be the one whose first reset is `point`.
    fn reaches(&self, point: i64) -> bool {
        (self.window.resets.first..=self.window.resets.last + SAME_RESET).contains(&point)
    }
}

/// The windows of other owners that may be charged to the same account as `window`.
pub(super) fn may_share<'w, 'a>(window: &Window<'a>, all: &'w [Window<'a>]) -> Vec<&'w Window<'a>> {
    let eligible = |owner: &Owner| matches!(owner, Owner::Account(_)) || owner.account_is_unknown();
    let limit = |window: &Window<'_>| window.readings.last().map(|reading| reading.limit);
    all.iter()
        .filter(|other| {
            other.owner != window.owner
                && eligible(&window.owner)
                && eligible(&other.owner)
                && (window.owner.account_is_unknown() || other.owner.account_is_unknown())
                && other.resource == window.resource
                && limit(other) == limit(window)
                && window.resets.first - other.resets.last <= SAME_RESET
                && other.resets.first - window.resets.last <= SAME_RESET
        })
        .collect()
}

/// The remainder of `window`, over every set of `others` that could be one account with
/// it; `None` where no reading gives a total.
///
/// A set's remainder is its highest total less its combined spend, so for each possible
/// holder of the highest total the least comes of joining everyone below it and the most
/// of joining nobody else. That reads every set without listing them.
pub(super) fn remainder(window: &Window<'_>, others: &[&Window<'_>]) -> Option<Remainder> {
    window.highest()?;
    let own = Stake::of(window);
    let others: Vec<Stake<'_, '_>> = others.iter().map(|other| Stake::of(other)).collect();
    let alone = own.total.saturating_sub(own.spend.amount);
    let (mut low, mut high) = (alone, alone);

    // Windows that are pairwise within the bound all reach one window's first reset, so
    // trying each of those resets tries every set that could be one window.
    let points: BTreeSet<i64> = std::iter::once(&own)
        .chain(&others)
        .map(|stake| stake.window.resets.first)
        .filter(|point| own.reaches(*point))
        .collect();
    for point in points {
        let here: Vec<&Stake<'_, '_>> = others.iter().filter(|o| o.reaches(point)).collect();
        let accounts = here.iter().filter(|o| o.is_known() && !own.is_known());
        for account in std::iter::once(None).chain(accounts.map(Some)) {
            let members: Vec<&Stake<'_, '_>> = here
                .iter()
                .filter(|o| {
                    !o.is_known() || account.is_some_and(|a| a.window.owner == o.window.owner)
                })
                .copied()
                .collect();
            for top in std::iter::once(None).chain(members.iter().map(Some)) {
                let total = top.map_or(own.total, |top| top.total);
                if total < own.total {
                    continue;
                }
                let joined = own.spend.amount + top.map_or(0, |top| top.spend.amount);
                let below: u64 = members
                    .iter()
                    .filter(|member| {
                        member.total <= total
                            && top.is_none_or(|top| top.window.owner != member.window.owner)
                    })
                    .map(|member| member.spend.amount)
                    .sum();
                low = low.min(total.saturating_sub(joined + below));
                high = high.max(total.saturating_sub(joined));
            }
        }
    }
    Some(Remainder {
        low,
        high,
        at_most: own.spend.at_least || others.iter().any(|other| other.spend.at_least),
    })
}
