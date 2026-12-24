//! What a request `gh` made is recorded as.

use std::collections::BTreeSet;
use std::ffi::OsStr;

use onevcs_usage::{
    Cost, CostBasis, CostUnit, Kind, Outcome, RateLimit, RateLimitKind, RateLimitSource, Record,
};
use serde_json::Value;

use super::capture::{Address, Method, Request, Status};
use super::credential::Tokens;

/// Which of this program's two ways to a `gh` a request was made by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tool {
    /// This library started it.
    Onevcs,
    /// Somebody else did, through `onevcs gh`.
    PassThrough,
}

impl Tool {
    fn name(self) -> &'static str {
        match self {
            Self::Onevcs => "onevcs",
            Self::PassThrough => "onevcs-gh",
        }
    }
}

/// The program whose requests are recorded, and who asked it for them.
#[derive(Debug)]
pub(super) struct Writer {
    pub tool: Tool,
    pub caller: String,
}

/// Writes one record for each of `requests` that went to GitHub's API, and has the store they
/// went to compacted where that is due.
pub(super) fn record(requests: &[Request], writer: &Writer, tokens: Option<&Tokens<'_>>) {
    let mut asked: Vec<(&Request, &Address)> = requests
        .iter()
        .filter_map(|request| Some((request, request.address.as_ref()?)))
        .filter(|(_, address)| is_api(address))
        .collect();
    if asked.is_empty() {
        return;
    }
    asked.sort_by_key(|(request, _)| request.at);
    let machine = onevcs_usage::machine();
    let ci = onevcs_usage::ci();
    let authorized = |(request, address): &(&Request, &Address)| {
        request.authorized && is_public_api(address.host())
    };
    let credential = tokens
        .filter(|_| asked.iter().any(authorized))
        .and_then(Tokens::credential);
    for (request, address) in asked {
        let (route, repository) = addressed(address);
        let source = onevcs_usage::rate_limit_source(&route);
        let refusal = refusal(request);
        let outcome = outcome(request, refusal.is_some());
        let credential = credential
            .clone()
            .filter(|_| authorized(&(request, address)));
        onevcs_usage::record(&Record {
            schema_version: onevcs_usage::SCHEMA_VERSION,
            at: request.at,
            machine: machine.clone(),
            tool: writer.tool.name().to_owned(),
            tool_version: env!("CARGO_PKG_VERSION").to_owned(),
            caller: writer.caller.clone(),
            kind: if request.is_graphql() {
                Kind::Graphql
            } else {
                Kind::Rest
            },
            method: request
                .method
                .as_ref()
                .map_or("unknown", Method::as_str)
                .to_owned(),
            route,
            operation: request.operation.clone(),
            repository,
            status: request.status.map(Status::code),
            outcome,
            ambiguous: request.ambiguous,
            rate_limit_kind: refusal.flatten(),
            cost: cost(request, outcome, source),
            credential,
            rate_limit: reading(request, source),
            duration_ms: request
                .took
                .and_then(|took| u64::try_from(took.as_millis()).ok()),
            ci: ci.clone(),
            // `record()` writes its own answer to each of the five below.
            manager_session: None,
            labels: std::collections::BTreeMap::new(),
            labels_truncated: false,
            labels_removed: 0,
            fields_truncated: false,
        });
    }
    super::compact::start_if_due();
}

/// Whether `host` serves github.com's own API, whose quota its tokens spend.
fn is_public_api(host: &str) -> bool {
    matches!(host, "api.github.com" | "uploads.github.com")
}

/// Whether `address` is of an API of GitHub's: github.com's, a data-resident tenant's, or
/// an Enterprise server's. `gh` also follows redirects to storage hosts, which spend no
/// quota.
fn is_api(address: &Address) -> bool {
    let host = address.host();
    let tenant = ["api.", "uploads."].iter().any(|of| host.starts_with(of));
    let server = ["/api/v3/", "/api/graphql", "/api/uploads/"];
    is_public_api(host)
        || (tenant && host.ends_with(".ghe.com"))
        || server.iter().any(|path| address.path().starts_with(path))
}

/// `address` as a route, and the `owner/name` it is of.
fn addressed(address: &Address) -> (String, Option<String>) {
    let path = address.path();
    let path = ["/api/v3", "/api/uploads", "/api"]
        .iter()
        .find_map(|server| path.strip_prefix(server).filter(|it| it.starts_with('/')))
        .unwrap_or(path);
    let mut segments: Vec<&str> = path.split('/').collect();
    let repository = match segments.as_slice() {
        ["", "repos", owner, name, ..] if !owner.is_empty() && !name.is_empty() => {
            Some(format!("{owner}/{name}"))
        }
        _ => None,
    };
    if repository.is_some() {
        segments.splice(2..4, ["{owner}", "{repo}"]);
    }
    for segment in &mut segments {
        if !segment.is_empty() && segment.bytes().all(|byte| byte.is_ascii_digit()) {
            *segment = "{n}";
        }
    }
    let mut route = segments.join("/");
    let keys: BTreeSet<&str> = address
        .query()
        .split('&')
        .filter_map(|pair| pair.split('=').next())
        .filter(|key| !key.is_empty())
        .collect();
    if !keys.is_empty() {
        route.push('?');
        route.push_str(&keys.into_iter().collect::<Vec<_>>().join("&"));
    }
    (route, repository)
}

/// Which limit GitHub refused `request` for: `None` where it did not refuse it for one, and
/// `Some(None)` where it did and did not say which.
fn refusal(request: &Request) -> Option<Option<RateLimitKind>> {
    let kind_named = |message: &str| {
        let message = message.to_lowercase();
        if message.contains("secondary rate limit") || message.contains("abuse detection") {
            Some(RateLimitKind::Secondary)
        } else if message.contains("rate limit") {
            Some(RateLimitKind::Primary)
        } else {
            None
        }
    };
    if request.is_graphql() {
        if let Some(message) = graphql_refusal(&request.body) {
            return Some(kind_named(&message));
        }
    }
    let status = request.status?.code();
    if !matches!(status, 403 | 429) {
        return None;
    }
    let exhausted = request.limits.remaining == Some(0);
    let named = match kind_named(&request.body) {
        // A 403 whose body says something else is about something else, even where the
        // request it answers was the last the window had.
        None if status == 403 && !request.body.is_empty() && !request.retry_after => return None,
        Some(RateLimitKind::Secondary) => Some(RateLimitKind::Secondary),
        _ if exhausted => Some(RateLimitKind::Primary),
        _ if request.retry_after => Some(RateLimitKind::Secondary),
        named => named,
    };
    (named.is_some() || status == 429).then_some(named)
}

/// The message of the `RATE_LIMITED` error a GraphQL response carries. One that lies among
/// another's lines, as a burst prints them, is no JSON and is found by the error's own line,
/// whose quotes no string inside a response could hold unescaped.
fn graphql_refusal(body: &str) -> Option<String> {
    const TYPE: &str = "RATE_LIMITED";
    if !body.contains(TYPE) {
        return None;
    }
    match serde_json::from_str::<Value>(body) {
        Ok(answer) => answer
            .get("errors")?
            .as_array()?
            .iter()
            .find(|error| error["type"] == TYPE)
            .map(|error| error["message"].as_str().unwrap_or_default().to_owned()),
        Err(_) => body
            .contains(&format!("\"type\": \"{TYPE}\""))
            .then(|| body.to_owned()),
    }
}

fn outcome(request: &Request, rate_limited: bool) -> Outcome {
    let Some(status) = request.status else {
        return Outcome::Unanswered;
    };
    // `gh` keeps an answer with its headers, so one it served itself says when GitHub did.
    let answered_before = request
        .date
        .is_some_and(|date| date.unix_timestamp() < request.at.unix_timestamp());
    if request.cacheable && answered_before {
        Outcome::Cached
    } else if rate_limited {
        Outcome::RateLimited
    } else if status.code() < 400 {
        Outcome::Answered
    } else {
        Outcome::Refused
    }
}

fn cost(request: &Request, outcome: Outcome, source: RateLimitSource) -> Cost {
    let graphql = request.is_graphql();
    let reported = || {
        // Parsing a whole answer is only for the one that can say.
        let body = Some(&request.body).filter(|body| graphql && body.contains("\"rateLimit\""))?;
        let answer: Value = serde_json::from_str(body).ok()?;
        u32::try_from(answer["data"]["rateLimit"]["cost"].as_u64()?).ok()
    };
    let (amount, basis) = if matches!(outcome, Outcome::RateLimited | Outcome::Cached) {
        (0, CostBasis::NotRun)
    } else if source == RateLimitSource::RateLimitEndpoint {
        (0, CostBasis::Uncharged)
    } else if !graphql && request.authorized && request.status.is_some_and(|s| s.code() == 304) {
        // GitHub does not count an authorized conditional request answered not modified.
        (0, CostBasis::Uncharged)
    } else if !graphql {
        (1, CostBasis::Counted)
    } else if let Some(points) = reported() {
        (points, CostBasis::Reported)
    } else {
        (1, CostBasis::LowerBound)
    };
    let unit = if graphql {
        CostUnit::Points
    } else {
        CostUnit::Requests
    };
    Cost {
        unit,
        amount,
        basis,
    }
}

fn reading(request: &Request, source: RateLimitSource) -> Option<RateLimit> {
    let limits = &request.limits;
    Some(RateLimit {
        resource: limits.resource.clone()?,
        limit: limits.limit?,
        remaining: limits.remaining?,
        used: limits.used?,
        reset: limits.reset?,
        source,
    })
}

/// The file name of an executable, as [`Record::caller`] holds one. Linux marks the path of
/// one replaced since it started.
pub(super) fn executable_name(path: &std::path::Path) -> Option<String> {
    let name = path.file_name().map(OsStr::to_string_lossy)?;
    Some(name.trim_end_matches(" (deleted)").to_owned())
}
