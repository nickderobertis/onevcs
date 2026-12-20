//! One machine's busiest day of calls, written through the real `record()`: [`RECORDS`] of
//! them, [`PEAK`] in the peak hour, [`REFUSED`] of those once the `core` window ran out.
//!
//! The shares of tools, callers, machines' repositories, routes, operations and labels are
//! those `spike-gh-capture` generated its records by, from the `gh` calls it captured.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use onevcs_usage::{
    Cost, CostBasis, CostUnit, Credential, Kind, Outcome, RateLimit, RateLimitKind,
    RateLimitSource, Record,
};
use time::macros::format_description;
use time::{Duration, OffsetDateTime};

pub const RECORDS: usize = 120_000;
pub const PEAK: usize = 20_000;
pub const REFUSED: usize = 8_000;
const LIMIT: u32 = 5_000;
const HOURS: usize = 24;
/// Which of the day's hours the window ran out in, the last being the one just ended.
const PEAK_HOUR: usize = 18;

/// The one token the machine calls with.
pub const FINGERPRINT: &str = "3fa1c09b";

const CALLERS: &[(&str, u64)] = &[
    ("onepipeline", 45),
    ("onevcs", 25),
    ("claude", 15),
    ("onefollowup", 8),
    ("onetaskgraph", 7),
];
const OPERATIONS: &[(&str, u64)] = &[
    ("PullRequestByNumber", 30),
    ("PullRequestList", 12),
    ("PullRequestStatusChecks", 8),
    ("RepositoryInfo", 6),
    ("IssueList", 3),
    ("PullRequestProjectItems", 3),
    ("UserCurrent", 2),
];
const ROUTES: &[((&str, &str), u64)] = &[
    (("GET", "/repos/{owner}/{repo}/pulls?head&state"), 40),
    (
        (
            "GET",
            "/repos/{owner}/{repo}/commits/{sha}/check-runs?per_page",
        ),
        8,
    ),
    (
        ("GET", "/repos/{owner}/{repo}/actions/runs?branch&per_page"),
        6,
    ),
    (("GET", "/repos/{owner}/{repo}/git/ref/heads/{ref}"), 6),
    (("GET", "/repos/{owner}/{repo}"), 6),
    (
        ("GET", "/repos/{owner}/{repo}/issues/{n}/comments?per_page"),
        5,
    ),
    (("POST", "/repos/{owner}/{repo}/issues/{n}/comments"), 2),
    (("PATCH", "/repos/{owner}/{repo}/pulls/{n}"), 1),
];
const REPOSITORIES: u64 = 36;
const WORDS: [&str; 13] = [
    "usage", "fix", "sealed", "session", "verdict", "ledger", "publish", "spike", "budget",
    "report", "recover", "stop", "window",
];

/// The same draws at every run, so that a figure moves with the code and not with the day.
struct Draws(u64);

impl Draws {
    /// `splitmix64`, `below` excluded.
    fn number(&mut self, below: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (mixed ^ (mixed >> 31)) % below
    }

    fn pick<T: Copy>(&mut self, from: &[(T, u64)]) -> T {
        let mut drawn = self.number(from.iter().map(|(_, share)| share).sum());
        for (item, share) in from {
            if drawn < *share {
                return *item;
            }
            drawn -= share;
        }
        unreachable!("a draw is below the shares' sum")
    }

    fn word(&mut self) -> &'static str {
        let count = u64::try_from(WORDS.len()).expect("a count");
        WORDS[usize::try_from(self.number(count)).expect("an index")]
    }
}

/// The peak hour has its own count, and the others share the rest so that the day's sum is
/// exact.
fn calls_in(hour: usize) -> usize {
    if hour == PEAK_HOUR {
        return PEAK;
    }
    let others = HOURS - 1;
    let nth = if hour < PEAK_HOUR { hour } else { hour - 1 };
    let calls = RECORDS - PEAK;
    (nth + 1) * calls / others - nth * calls / others
}

/// The epoch second the window that ran out reset at, of a day that ended at `ended`.
pub fn exhausted_reset(ended: OffsetDateTime) -> i64 {
    let after = i64::try_from(HOURS - 1 - PEAK_HOUR).expect("hours");
    ended.unix_timestamp() - after * 3600
}

/// Records the day whose last hour ended at `ended` into this process's store.
pub fn write(ended: OffsetDateTime) {
    let mut draws = Draws(20_261_211);
    let began = ended - Duration::hours(24);
    for hour in 0..HOURS {
        let calls = calls_in(hour);
        let answered = if hour == PEAK_HOUR {
            calls - REFUSED
        } else {
            calls
        };
        let starts = began + Duration::hours(i64::try_from(hour).expect("an hour"));
        let reset = u32::try_from((starts + Duration::HOUR).unix_timestamp()).expect("a reset");
        let pace = 3_600_000 / i64::try_from(calls).expect("a count");
        for nth in 0..calls {
            let within = draws.number(pace.unsigned_abs()).cast_signed();
            let at = starts
                + Duration::milliseconds(pace * i64::try_from(nth).expect("a count") + within);
            let is_refused = nth >= answered;
            // The window climbs to its limit by the last call it answers, where it runs out.
            let climbed = if hour == PEAK_HOUR {
                (nth + 1).min(answered) * 5_000 / answered
            } else {
                nth.div_ceil(2)
            };
            let used = u32::try_from(climbed).expect("a count");
            one(&mut draws, at, is_refused, used, reset);
        }
    }
}

fn one(draws: &mut Draws, at: OffsetDateTime, is_refused: bool, used: u32, reset: u32) {
    let caller = draws.pick(CALLERS);
    let is_graphql = !is_refused && draws.number(100) < 45;
    let (method, route) = draws.pick(ROUTES);
    let repository = format!("acme/repository-{:02}", draws.number(REPOSITORIES));
    let (outcome, status) = match (is_refused, draws.number(100)) {
        (true, _) => (Outcome::RateLimited, 403),
        (false, 0..=5) if !is_graphql => (Outcome::Refused, 404),
        _ => (Outcome::Answered, 200),
    };
    let resource = if is_graphql { "graphql" } else { "core" };
    let used = if is_graphql { used / 2 } else { used };
    let (unit, basis) = match (is_refused, is_graphql) {
        (true, _) => (CostUnit::Requests, CostBasis::NotRun),
        (false, true) => (CostUnit::Points, CostBasis::LowerBound),
        (false, false) => (CostUnit::Requests, CostBasis::Counted),
    };
    let record = Record {
        schema_version: onevcs_usage::SCHEMA_VERSION,
        at,
        machine: "workbench".to_owned(),
        tool: if caller == "claude" {
            "onevcs-gh"
        } else {
            "onevcs"
        }
        .to_owned(),
        tool_version: "0.74.0".to_owned(),
        caller: caller.to_owned(),
        kind: if is_graphql {
            Kind::Graphql
        } else {
            Kind::Rest
        },
        method: if is_graphql { "POST" } else { method }.to_owned(),
        route: if is_graphql { "/graphql" } else { route }.to_owned(),
        operation: is_graphql.then(|| draws.pick(OPERATIONS).to_owned()),
        repository: (!is_graphql).then(|| repository.clone()),
        status: Some(status),
        outcome,
        ambiguous: false,
        rate_limit_kind: is_refused.then_some(RateLimitKind::Primary),
        cost: Cost {
            unit,
            amount: u32::from(!is_refused),
            basis,
        },
        credential: Some(Credential {
            fingerprint: FINGERPRINT.to_owned().try_into().expect("a fingerprint"),
            token_type: "oauth".to_owned(),
        }),
        rate_limit: Some(RateLimit {
            resource: resource.to_owned(),
            limit: LIMIT,
            remaining: LIMIT - used,
            used,
            reset,
            source: RateLimitSource::Charged,
        }),
        duration_ms: Some(180 + draws.number(700)),
        ci: None,
        manager_session: None,
        labels: BTreeMap::new(),
        labels_truncated: false,
        labels_removed: 0,
        fields_truncated: false,
    };
    let run = format!("run-{}-{}", draws.word(), draws.number(40));
    let node = format!("{}-{}", draws.word(), draws.word());
    let branch = format!(
        "dana/{}-{}-2026-{}-{:02}/{}-{}",
        draws.word(),
        draws.word(),
        10 + draws.number(3),
        1 + draws.number(28),
        draws.word(),
        draws.word()
    );
    let identity = format!("github.com/{repository}");
    let mut labels = Vec::new();
    if matches!(caller, "onepipeline" | "claude") {
        labels.extend([
            (onevcs_usage::RUN_ID_LABEL, run.as_str()),
            ("onepipeline.node", node.as_str()),
        ]);
    }
    if matches!(caller, "onepipeline" | "onevcs") {
        labels.extend([
            ("onevcs.verb", "publish"),
            ("onevcs.identity", identity.as_str()),
            ("onevcs.branch", branch.as_str()),
        ]);
    }
    onevcs_usage::with_labels(&labels, || onevcs_usage::record(&record));
}

/// The hour files under `store`, with the day each is of.
pub fn hours(store: &Path) -> Vec<(time::Date, PathBuf)> {
    let mut found = Vec::new();
    for day in std::fs::read_dir(store.join("records")).expect("its days") {
        let day = day.expect("a day").path();
        let name = day.file_name().expect("a name").to_string_lossy();
        let date = time::Date::parse(&name, format_description!("[year]-[month]-[day]"));
        let date = date.expect("a day's name");
        for file in std::fs::read_dir(&day).expect("its hours") {
            found.push((date, file.expect("an hour").path()));
        }
    }
    found.sort();
    found
}

/// Where the hour file `file` of `day` stands `earlier` days before, its directory made.
pub fn moved(store: &Path, day: time::Date, file: &Path, earlier: i64) -> PathBuf {
    let day = (day - Duration::days(earlier))
        .format(format_description!("[year]-[month]-[day]"))
        .expect("a day");
    let directory = store.join("records").join(day);
    std::fs::create_dir_all(&directory).expect("a day");
    directory.join(file.file_name().expect("an hour"))
}

/// `lines` as the same calls made `days` earlier.
pub fn earlier(lines: &str, day: time::Date, days: i64) -> String {
    let spelled = format_description!("[year]-[month]-[day]");
    let of = |day: time::Date| format!("\"at\":\"{}T", day.format(spelled).expect("a day"));
    let (now, then) = (of(day), of(day - Duration::days(days)));
    let key = "\"reset\":";
    let mut moved = String::with_capacity(lines.len());
    for line in lines.lines() {
        let line = line.replacen(&now, &then, 1);
        let (before, reset) = line.split_once(key).expect("a reading");
        let digits = reset.find(|c: char| !c.is_ascii_digit()).expect("its end");
        let (reset, after) = reset.split_at(digits);
        let reset = reset.parse::<i64>().expect("a reset") - days * 86_400;
        moved.push_str(&format!("{before}{key}{reset}{after}\n"));
    }
    moved
}
