//! Which windows a request names, and the order a report reads its sources in: this
//! machine's records, the account lookups they make due, then the CI jobs asked about.

use std::collections::BTreeMap;
use std::path::Path;

use onevcs_usage::{Outcome, RateLimitKind, RateLimitSource, Record};
use time::OffsetDateTime;

use super::answer::{
    earliest, empty_window, hour_before, NothingRecorded, Report, Sections, Sources, WindowAnswer,
};
use super::ci::{self, Hours};
use super::group::dimensions;
use super::owner::{self, Accounts, Owner};
use super::requests::{Requests, Sent};
use super::window::{Ledger, Window};
use super::{records, Host, ReportRequest, Unreadable, WindowChoice, HOUR, SAME_RESET};

/// How far back this machine keeps its records: `onevcs usage compact` deletes a day once it
/// ended this long ago, which `tests/e2e/usage_store.rs` holds the two to agreeing on.
const RETENTION_DAYS: i64 = 30;

/// The clock hours those days touch, the one being written to included.
const SEARCHED_HOURS: i64 = RETENTION_DAYS * 24 + 1;

/// This machine's records, as far back as it keeps them.
///
/// What is older is answered as gone whether or not a compaction has deleted it yet, so that
/// no figure depends on when one last ran.
#[derive(Debug, Clone, Copy)]
struct Store<'r> {
    root: &'r Path,
    kept_from: i64,
}

impl<'r> Store<'r> {
    fn new(root: &'r Path, now: i64) -> Self {
        Self {
            root,
            kept_from: now - RETENTION_DAYS * 24 * HOUR,
        }
    }

    fn records(self, from: i64, to: i64) -> (Vec<Record>, Unreadable) {
        let from = from.max(self.kept_from);
        if from < to {
            records(self.root, from, to)
        } else {
            (Vec::new(), Unreadable::default())
        }
    }
}

/// A window choice with nothing left to find out: what to answer, at what moment.
#[derive(Debug, Clone, Copy)]
enum Chosen {
    Live { now: i64 },
    Reset(i64),
    Overlapping { from: i64, to: i64 },
}

impl Chosen {
    /// Every moment a record answering this could have been made in: an hour either side
    /// reaches the whole of any window that overlaps, and its neighbours' readings.
    fn read_span(self) -> (i64, i64) {
        match self {
            Self::Live { now } => (now - 2 * HOUR, now + HOUR),
            Self::Reset(reset) => (reset - 2 * HOUR, reset + HOUR + SAME_RESET),
            Self::Overlapping { from, to } => (from - 2 * HOUR, to + 2 * HOUR),
        }
    }

    /// What the question itself covers, which is what retention is judged by: `read_span` is
    /// wider, and its margin being gone is nothing a person asked about.
    fn asked(self) -> (i64, i64) {
        match self {
            Self::Live { now } => (now - HOUR, now),
            Self::Reset(reset) => (reset - HOUR, reset),
            Self::Overlapping { from, to } => (from, to),
        }
    }

    /// The hours a CI job's calls must overlap for the job to be read.
    fn hours(self) -> Hours {
        match self {
            // A live window began within the last hour and has not ended.
            Self::Live { now } => Hours {
                begin: now - HOUR,
                end: now + HOUR,
            },
            Self::Reset(reset) => Hours {
                begin: reset - HOUR,
                end: reset,
            },
            Self::Overlapping { from, to } => Hours {
                begin: from - HOUR,
                end: to + HOUR,
            },
        }
    }
}

pub(super) fn answer<H: Host>(
    host: &H,
    root: &Path,
    request: &ReportRequest<H::Repository>,
    now: OffsetDateTime,
) -> Result<Report, H::Error> {
    let seconds = now.unix_timestamp();
    let store = Store::new(root, seconds);
    let mut resource = request
        .resource
        .as_ref()
        .map(|name| name.as_str().to_owned());
    // Where `last-exhausted` met a record it could not read: how far on from its answer the
    // search had begun, since any such record may have shown a later window running out.
    let mut searched_to = None;
    let chosen = match &request.window {
        WindowChoice::Current => Chosen::Live { now: seconds },
        WindowChoice::Reset(reset) => Chosen::Reset(i64::from(*reset)),
        WindowChoice::Range(range) => Chosen::Overlapping {
            from: i64::from(range.from),
            to: i64::from(range.to),
        },
        WindowChoice::LastExhausted => {
            let search = last_exhausted(store, resource.as_deref(), seconds);
            let Some((exhausted, reset)) = search.latest else {
                let unreadable = search
                    .damaged_to
                    .map_or_else(Unreadable::default, |newest| {
                        store.records(newest - SEARCHED_HOURS * HOUR, newest).1
                    });
                return Ok(no_exhausted_window(&request.window, &unreadable));
            };
            resource = Some(exhausted);
            searched_to = search.damaged_to;
            Chosen::Reset(reset)
        }
    };
    let resource = resource.as_deref();

    let (from, to) = chosen.read_span();
    let (local, mut unreadable) = store.records(from, to);
    if let Some(newest) = searched_to.filter(|newest| *newest > to) {
        // Read as one span, so that nothing both reads met is counted twice.
        unreadable = store.records(from, newest).1;
    }
    let mut requests = Requests::new(host);
    {
        let accounts = Accounts::known(root, local.iter());
        let ledger = Ledger::new(&local, &accounts);
        let answered = chosen_calls(&ledger, chosen, resource);
        owner::look_up(host, root, answered.into_iter(), &mut requests, now)?;
    }

    let mut statements = Vec::new();
    let mut all = local;
    let ci = match &request.ci {
        None => None,
        Some(asked) => {
            let fetched = ci::fetch(
                host,
                root,
                asked,
                chosen.hours(),
                (from, to),
                &mut requests,
                now,
            )?;
            all.extend(fetched.records);
            unreadable.add(fetched.unreadable);
            statements.extend(fetched.statements);
            Some(fetched.sources)
        }
    };

    let accounts = Accounts::known(root, all.iter());
    let ledger = Ledger::new(&all, &accounts);
    let sections = Sections {
        ledger: &ledger,
        accounts: &accounts,
        by: dimensions(&request.by),
    };
    let mut windows = match chosen {
        Chosen::Live { now } => vec![live(&sections, resource, now)],
        Chosen::Reset(reset) => vec![resetting(&sections, resource, reset)],
        Chosen::Overlapping { from, to } => overlapping(&sections, resource, from, to),
    };
    let (begins, ends) = chosen.asked();
    // A range answers each window it overlaps whole, and the first may begin before it does.
    let begins = windows
        .iter()
        .filter_map(|window| Some(window.reset? - HOUR))
        .fold(begins, i64::min);
    let is_partly_gone = begins < store.kept_from;
    if is_partly_gone {
        let of = if ends <= store.kept_from {
            "what was asked about"
        } else {
            "the part of what was asked about that is older"
        };
        statements.push(format!(
            "this machine's store keeps {RETENTION_DAYS} days of records and holds none of {of}, \
             so no figure of this machine's is given for it"
        ));
    }
    for window in &mut windows {
        if window.sections.is_empty() && window.other_windows.is_empty() {
            window.nothing_recorded = Some(NothingRecorded {
                total: (),
                remainder: (),
                because: nothing_recorded(is_partly_gone, ci.is_some()),
            });
        }
    }
    statements.extend(accounts.warnings.iter().cloned());
    statements.extend(unread_lines(&unreadable));
    Ok(Report {
        schema_version: Report::SCHEMA_VERSION,
        asked: request.window.to_string(),
        sources: Sources {
            machine: onevcs_usage::machine(),
            ci,
            requests: requests.sent(),
            unreadable: unreadable.count,
        },
        windows,
        statements,
    })
}

fn nothing_recorded(is_partly_gone: bool, with_ci: bool) -> String {
    let here = if is_partly_gone {
        format!(
            "this machine's store holds no records of this window, as it keeps {RETENTION_DAYS} \
             days of them"
        )
    } else {
        "this machine recorded no GitHub call in this window".to_owned()
    };
    let in_ci = if with_ci {
        ", and no CI job read holds one: no unexpired artifact that was fetched has a call in it"
    } else {
        ""
    };
    format!("{here}{in_ci}, so its total and remainder are unknown")
}

fn unread_lines(unreadable: &Unreadable) -> Option<String> {
    let first = unreadable.first.as_ref()?;
    Some(format!(
        "{} of the records asked for could not be read and are in no figure; the first: {first}",
        unreadable.count
    ))
}

fn no_exhausted_window(asked: &WindowChoice, unreadable: &Unreadable) -> Report {
    let none_recorded = format!(
        "this machine recorded no exhausted window within its {RETENTION_DAYS}-day retention; \
         name the window to ask about, --window <the epoch second it resets at> or --window \
         <from>..<to>, with --ci <owner/name> for its CI jobs"
    );
    Report {
        schema_version: Report::SCHEMA_VERSION,
        asked: asked.to_string(),
        sources: Sources {
            machine: onevcs_usage::machine(),
            ci: None,
            requests: Sent::default(),
            unreadable: unreadable.count,
        },
        windows: Vec::new(),
        statements: std::iter::once(none_recorded)
            .chain(unread_lines(unreadable))
            .collect(),
    }
}

/// What looking for the latest exhausted window came to.
struct Search {
    /// Its resource and reset.
    latest: Option<(String, i64)>,
    /// The end of the span searched, where something in it could not be read.
    damaged_to: Option<i64>,
}

/// The latest window this machine recorded running out.
///
/// Read backwards an hour at a time, so the usual answer costs a few hours' files rather
/// than the whole store.
fn last_exhausted(store: Store<'_>, resource: Option<&str>, now: i64) -> Search {
    let ran_out = |record: &Record| {
        record.rate_limit_kind == Some(RateLimitKind::Primary)
            || (record.outcome != Outcome::Cached
                && record.rate_limit.as_ref().is_some_and(|reading| {
                    reading.remaining == 0 && reading.source == RateLimitSource::Charged
                }))
    };
    let newest = (now.div_euclid(HOUR) + 1) * HOUR;
    let mut damaged_to = None;
    for hour in 0..SEARCHED_HOURS {
        let end = newest - hour * HOUR;
        let (recorded, unreadable) = store.records(end - HOUR, end);
        damaged_to = damaged_to.or((unreadable.count > 0).then_some(newest));
        if !recorded.iter().any(ran_out) {
            continue;
        }
        // Two hours further back holds every window the evidence could belong to, and any
        // that an hour earlier shows running out with a later reset.
        let (around, _) = store.records(end - 3 * HOUR, end + HOUR);
        let accounts = Accounts::known(store.root, around.iter());
        let latest = Ledger::new(&around, &accounts)
            .windows
            .into_iter()
            .filter(|window| resource.is_none_or(|resource| window.resource == resource))
            .filter_map(|window| {
                let at = window.exhausted_at()?;
                Some((window.resets.last, at, window.resource))
            })
            .max();
        if let Some((reset, _, resource)) = latest {
            return Search {
                latest: Some((resource, reset)),
                damaged_to,
            };
        }
    }
    Search {
        latest: None,
        damaged_to,
    }
}

fn asked_for(resource: Option<&str>, of: &str) -> bool {
    resource.is_none_or(|resource| resource == of)
}

/// The windows resetting at `reset`: for each owner and resource the nearest within the
/// bound.
fn resetting_at<'l, 'a>(
    ledger: &'l Ledger<'a>,
    resource: Option<&str>,
    reset: i64,
) -> Vec<&'l Window<'a>> {
    let mut nearest: BTreeMap<(&Owner, &str), &Window<'a>> = BTreeMap::new();
    for window in &ledger.windows {
        let distance = window.resets.distance(reset);
        if distance > SAME_RESET || !asked_for(resource, &window.resource) {
            continue;
        }
        let best = nearest
            .entry((&window.owner, &window.resource))
            .or_insert(window);
        if distance < best.resets.distance(reset) {
            *best = window;
        }
    }
    nearest.into_values().collect()
}

type LooseCalls<'l, 'a> = BTreeMap<(&'l Owner, &'a str), Vec<&'a Record>>;

/// Calls in `span` that no window of their owner holds.
fn loose_in<'l, 'a>(
    ledger: &'l Ledger<'a>,
    resource: Option<&str>,
    span: std::ops::Range<i64>,
) -> LooseCalls<'l, 'a> {
    let mut calls = LooseCalls::new();
    for loose in &ledger.loose {
        if span.contains(&loose.item.at.unix_timestamp()) && asked_for(resource, loose.resource) {
            calls
                .entry((&loose.owner, loose.resource))
                .or_default()
                .push(loose.item);
        }
    }
    calls
}

/// This machine's records of the windows that are about to be answered: what makes a
/// token's account worth asking about.
fn chosen_calls<'a>(
    ledger: &Ledger<'a>,
    chosen: Chosen,
    resource: Option<&str>,
) -> Vec<&'a Record> {
    let (windows, span) = match chosen {
        Chosen::Live { now } => (live_windows(ledger, resource, now), now - HOUR..now + HOUR),
        Chosen::Reset(reset) => (resetting_at(ledger, resource, reset), hour_before(reset)),
        Chosen::Overlapping { from, to } => {
            (overlapping_windows(ledger, resource, from, to), from..to)
        }
    };
    let loose = loose_in(ledger, resource, span);
    windows
        .into_iter()
        .flat_map(|window| window.calls.iter().copied())
        .chain(loose.into_values().flatten())
        .collect()
}

fn live_windows<'l, 'a>(
    ledger: &'l Ledger<'a>,
    resource: Option<&str>,
    now: i64,
) -> Vec<&'l Window<'a>> {
    ledger
        .windows
        .iter()
        .filter(|window| window.resets.last > now && asked_for(resource, &window.resource))
        .collect()
}

fn live(sections: &Sections<'_, '_>, resource: Option<&str>, now: i64) -> WindowAnswer {
    let windows = live_windows(sections.ledger, resource, now);
    let mut answer = empty_window(None, now - HOUR, now);
    answer.sections = windows
        .iter()
        .map(|window| sections.window(window))
        .collect();
    // A reading taken in the last hour by `GET /rate_limit` names a reset still to come.
    let span = (now - HOUR, now + HOUR + SAME_RESET);
    for ((owner, of), calls) in loose_in(sections.ledger, resource, now - HOUR..now + HOUR) {
        if !windows
            .iter()
            .any(|w| w.owner == *owner && w.resource == of)
        {
            answer
                .sections
                .push(sections.unread(owner, of, &calls, span));
        }
    }
    answer.exhausted_at = earliest(&answer.sections);
    answer
}

fn resetting(sections: &Sections<'_, '_>, resource: Option<&str>, reset: i64) -> WindowAnswer {
    let hour = hour_before(reset);
    let windows = resetting_at(sections.ledger, resource, reset);
    let mut answer = empty_window(Some(reset), hour.start, hour.end);
    answer.sections = windows
        .iter()
        .map(|window| sections.window(window))
        .collect();
    for window in &sections.ledger.windows {
        if windows.iter().any(|chosen| std::ptr::eq(*chosen, window))
            || !asked_for(resource, &window.resource)
        {
            continue;
        }
        let calls = window
            .calls
            .iter()
            .filter(|call| call.outcome != Outcome::Cached)
            .filter(|call| hour.contains(&call.at.unix_timestamp()))
            .count();
        if calls > 0 {
            answer.other_windows.push(sections.other(window, calls));
        }
    }
    let span = (hour.start, hour.end + SAME_RESET);
    for ((owner, of), calls) in loose_in(sections.ledger, resource, hour) {
        // Beside its own window, such a call is the hour before's: no reading of that
        // window reaches back to it.
        if !windows
            .iter()
            .any(|w| w.owner == *owner && w.resource == of)
        {
            answer
                .sections
                .push(sections.unread(owner, of, &calls, span));
        }
    }
    answer.exhausted_at = earliest(&answer.sections);
    answer
}

fn overlapping_windows<'l, 'a>(
    ledger: &'l Ledger<'a>,
    resource: Option<&str>,
    from: i64,
    to: i64,
) -> Vec<&'l Window<'a>> {
    ledger
        .windows
        .iter()
        .filter(|window| window.resets.starts() < to && window.resets.last > from)
        .filter(|window| asked_for(resource, &window.resource))
        .collect()
}

/// Each window of time that overlaps the range, answered exactly as naming its reset
/// answers it, then whatever was called in the range outside all of them.
fn overlapping(
    sections: &Sections<'_, '_>,
    resource: Option<&str>,
    from: i64,
    to: i64,
) -> Vec<WindowAnswer> {
    let mut resets: Vec<i64> = Vec::new();
    let mut lasts: Vec<i64> = overlapping_windows(sections.ledger, resource, from, to)
        .iter()
        .map(|window| window.resets.last)
        .collect();
    lasts.sort_unstable();
    for last in lasts {
        if resets.last().is_none_or(|reset| last - reset > SAME_RESET) {
            resets.push(last);
        }
    }
    let mut answers: Vec<WindowAnswer> = resets
        .iter()
        .map(|reset| resetting(sections, resource, *reset))
        .collect();
    let mut outside = empty_window(None, from, to);
    for ((owner, of), calls) in loose_in(sections.ledger, resource, from..to) {
        let calls: Vec<&Record> = calls
            .into_iter()
            .filter(|call| {
                let at = call.at.unix_timestamp();
                !resets.iter().any(|reset| hour_before(*reset).contains(&at))
            })
            .collect();
        if !calls.is_empty() {
            outside
                .sections
                .push(sections.unread(owner, of, &calls, (from, to + HOUR)));
        }
    }
    if answers.is_empty() || !outside.sections.is_empty() {
        answers.push(outside);
    }
    answers
}
