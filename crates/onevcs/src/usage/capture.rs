//! Reading the requests a `gh` process made out of its standard error, and handing on
//! exactly what it would have written there under its caller's own debug setting.
//!
//! Under `GH_DEBUG=api`, `gh` writes each request as `* Request at`, `* Request to`, `> `
//! request lines, a blank line and the body if there is one, then `< ` response lines, a
//! blank line and the body, and last `* Request took`, which also ends a request that got no
//! response. Concurrent requests interleave those lines one by one, and no line names the
//! request it is about. So two things are read of them:
//!
//! - **What is debug output** is counted: every line while a request is in flight.
//! - **Which request a line is about** is certain only while one is in flight. Of a burst,
//!   each line goes to the first request still waiting for one like it, and every request in
//!   it is [`ambiguous`](Request::ambiguous).

use std::borrow::Cow;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use time::format_description::well_known::Rfc2822;
use time::format_description::BorrowedFormatItem;
use time::macros::format_description;
use time::OffsetDateTime;
use url::Url;

/// The variable `gh` reads its debug setting from, over the older `DEBUG`.
pub(crate) const DEBUG_ENV: &str = "GH_DEBUG";
/// What makes `gh` write its requests to standard error.
pub(crate) const DEBUG_REQUESTS: &str = "api";

// llmlint: ignore-block[contracts_have_one_source_or_a_drift_gate] `gh` publishes neither its debug format nor its rule for the two variables, so there is no source to read them from. `tests/smoke/recording.rs` holds both to the `gh` installed, in `smoke.yml` on every pull request; the gate beside it is offline and installs no `gh`.
const REQUEST_AT: &str = "* Request at ";
const REQUEST_TO: &str = "* Request to ";
const REQUEST_TOOK: &str = "* Request took ";
/// How each command line `gh` traces begins: `[git remote -v]`.
const TRACES: [&str; 2] = ["[git ", "[git.exe "];
// llmlint: ignore-end[contracts_have_one_source_or_a_drift_gate]

/// How much of its debug output a caller asked `gh` for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Setting {
    /// None of it.
    Off,
    /// The `* ` lines and the command traces.
    Plain,
    /// All of it.
    Requests,
}

impl Setting {
    // llmlint: ignore-block[contracts_have_one_source_or_a_drift_gate] as above: `gh` states this rule nowhere, and `tests/smoke/recording.rs` holds it to the installed one under each of its settings.
    /// What `gh` reads from its two variables: `GH_DEBUG` wherever it is set, even to
    /// nothing, and otherwise the four words `DEBUG` is taken for.
    pub fn read(gh_debug: Option<OsString>, debug: Option<OsString>) -> Self {
        let words = |value: OsString| value.to_string_lossy().into_owned();
        match (gh_debug.map(words), debug.map(words)) {
            (Some(set), _) => match set.as_str() {
                "" | "0" | "false" | "no" => Self::Off,
                set if set.contains(DEBUG_REQUESTS) => Self::Requests,
                _ => Self::Plain,
            },
            (None, Some(older)) => match older.as_str() {
                DEBUG_REQUESTS => Self::Requests,
                "1" | "true" | "yes" => Self::Plain,
                _ => Self::Off,
            },
            (None, None) => Self::Off,
        }
    }
    // llmlint: ignore-end[contracts_have_one_source_or_a_drift_gate]
}

/// An HTTP status, between 100 and 599.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Status(u16);

impl Status {
    fn read(written: &str) -> Option<Self> {
        let code = written.parse().ok()?;
        (100..600).contains(&code).then_some(Self(code))
    }

    pub fn code(self) -> u16 {
        self.0
    }
}

/// The `X-Ratelimit-*` headers of a response, as far as they were read.
#[derive(Debug, Clone, Default)]
pub(super) struct Limits {
    pub resource: Option<String>,
    pub limit: Option<u32>,
    pub remaining: Option<u32>,
    pub used: Option<u32>,
    pub reset: Option<u32>,
}

/// Where a request was sent: an `http` or `https` URL, which always has a host.
#[derive(Debug, Clone)]
pub(super) struct Address(Url);

impl Address {
    fn read(url: &str) -> Option<Self> {
        let url = Url::parse(url).ok()?;
        matches!(url.scheme(), "https" | "http").then_some(Self(url))
    }

    /// The host, without a port.
    pub fn host(&self) -> &str {
        self.0.host_str().unwrap_or_default()
    }

    /// The path, beginning with `/`.
    pub fn path(&self) -> &str {
        self.0.path()
    }

    pub fn query(&self) -> &str {
        self.0.query().unwrap_or_default()
    }

    /// Whether this is the GraphQL API, of github.com or of a server's own host.
    pub fn is_graphql(&self) -> bool {
        matches!(self.path(), "/graphql" | "/api/graphql")
    }
}

/// An HTTP method: upper-case letters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Method(String);

impl Method {
    /// The method of `GET /user HTTP/1.1`, whose last word `gh` leaves out of a request that
    /// followed a redirect; `None` of a header.
    fn read(line: &str) -> Option<Self> {
        let (method, target) = line.split_once(' ')?;
        let is_method = !method.is_empty() && method.bytes().all(|b| b.is_ascii_uppercase());
        (is_method && target.starts_with('/')).then(|| Self(method.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// How much of a request's exchange has been read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    RequestHead,
    RequestBody,
    ResponseHead,
    ResponseBody,
}

/// One request `gh` made, as its debug output shows it.
#[derive(Debug, Clone)]
pub(super) struct Request {
    pub at: OffsetDateTime,
    /// `None` until `gh` says it, as each field below that is an `Option`.
    pub address: Option<Address>,
    pub method: Option<Method>,
    /// It, or one in flight with it, carried an `Authorization` header, whose value `gh`
    /// masks.
    pub authorized: bool,
    /// It, or one in flight with it, asked `gh`'s own cache first.
    pub cacheable: bool,
    /// The GraphQL operation its body names.
    pub operation: Option<String>,
    pub status: Option<Status>,
    /// When the server says it answered.
    pub date: Option<OffsetDateTime>,
    pub retry_after: bool,
    pub limits: Limits,
    /// The response's body, where [`Request::is_body_read`] says it is one worth keeping.
    pub body: String,
    pub took: Option<Duration>,
    /// Another was in flight with it, so a response line may be the other's.
    pub ambiguous: bool,
    phase: Phase,
}

impl Request {
    fn sent(at: OffsetDateTime, ambiguous: bool) -> Self {
        Self {
            at,
            address: None,
            method: None,
            authorized: false,
            cacheable: false,
            operation: None,
            status: None,
            date: None,
            retry_after: false,
            limits: Limits::default(),
            body: String::new(),
            took: None,
            ambiguous,
            phase: Phase::default(),
        }
    }

    pub fn is_graphql(&self) -> bool {
        self.address.as_ref().is_some_and(Address::is_graphql)
    }

    /// Whether its response's body says something no header does: a GraphQL answer's cost
    /// and errors, and which limit refused a request.
    fn is_body_read(&self) -> bool {
        self.is_graphql() || matches!(self.status, Some(Status(403 | 429)))
    }

    /// Takes response header `name`, unless one like it was already read.
    fn take_header(&mut self, name: &str, value: &str) -> bool {
        fn first<T>(kept: &mut Option<T>, read: impl FnOnce() -> Option<T>) -> bool {
            let vacant = kept.is_none();
            if vacant {
                *kept = read();
            }
            vacant
        }
        let number = || value.parse().ok();
        let limits = &mut self.limits;
        match name.to_ascii_lowercase().as_str() {
            "date" => first(&mut self.date, || {
                OffsetDateTime::parse(value, &Rfc2822).ok()
            }),
            "retry-after" => !std::mem::replace(&mut self.retry_after, true),
            "x-ratelimit-resource" => first(&mut limits.resource, || Some(value.to_owned())),
            "x-ratelimit-limit" => first(&mut limits.limit, number),
            "x-ratelimit-remaining" => first(&mut limits.remaining, number),
            "x-ratelimit-used" => first(&mut limits.used, number),
            "x-ratelimit-reset" => first(&mut limits.reset, number),
            _ => true,
        }
    }
}

const ESCAPE: u8 = 0x1b;

/// How long the terminal escape `text` begins with is, where it is all there.
fn escape_length(text: &[u8]) -> Option<usize> {
    let ends = |from: usize, is: &dyn Fn(&[u8]) -> Option<usize>| {
        (from..text.len()).find_map(|at| Some(at + is(&text[at..])?))
    };
    match text.get(1)? {
        b'[' => ends(2, &|rest| (b'@'..=b'~').contains(&rest[0]).then_some(1)),
        b']' => ends(2, &|rest| match rest {
            [0x07, ..] => Some(1),
            [ESCAPE, b'\\', ..] => Some(2),
            _ => None,
        }),
        _ => Some(1),
    }
}

/// `line` without its terminal escapes: `gh` colours its debug output where its standard
/// output is a terminal.
fn uncoloured(line: &str) -> Cow<'_, str> {
    if !line.contains('\u{1b}') {
        return Cow::Borrowed(line);
    }
    let mut text = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find('\u{1b}') {
        text.push_str(&rest[..at]);
        let escape = &rest[at..];
        rest = escape_length(escape.as_bytes()).map_or("", |length| &escape[length..]);
    }
    text.push_str(rest);
    Cow::Owned(text)
}

/// The moment `gh` writes after `* Request at`: `2026-12-11 06:07:13.494720897 -0600 CST`,
/// the fraction's trailing zeros left off.
fn moment(written: &str) -> Option<OffsetDateTime> {
    const SECONDS: &[BorrowedFormatItem<'_>] = format_description!(
        "[year]-[month]-[day] [hour]:[minute]:[second] [offset_hour sign:mandatory][offset_minute]"
    );
    let mut words = written.split(' ');
    let (day, clock, offset) = (words.next()?, words.next()?, words.next()?);
    let (seconds, fraction) = clock.split_once('.').unwrap_or((clock, "0"));
    let at = OffsetDateTime::parse(&format!("{day} {seconds} {offset}"), SECONDS).ok()?;
    let nanoseconds: u32 = format!("{fraction:0<9}").parse().ok()?;
    at.replace_nanosecond(nanoseconds).ok()
}

/// A duration as Go writes one: `437.530315ms`, `1.2s`, `850µs`, `1m2.5s`.
fn duration(written: &str) -> Option<Duration> {
    const UNITS: [(&str, f64); 7] = [
        ("ns", 1e-9),
        ("µs", 1e-6),
        ("us", 1e-6),
        ("ms", 1e-3),
        ("s", 1.0),
        ("m", 60.0),
        ("h", 3600.0),
    ];
    let mut seconds = 0.0;
    let mut rest = written.trim();
    while !rest.is_empty() {
        let digits = rest.find(|c: char| !c.is_ascii_digit() && c != '.')?;
        let number: f64 = rest[..digits].parse().ok()?;
        rest = &rest[digits..];
        let (unit, length) = UNITS.iter().find(|(unit, _)| rest.starts_with(unit))?;
        seconds += number * length;
        rest = &rest[unit.len()..];
    }
    Duration::try_from_secs_f64(seconds).ok()
}

/// The operation a line of a GraphQL request's body names. `gh` prints the document itself
/// over several lines, or the whole body as JSON with the document in one string.
fn operation(line: &str) -> Option<String> {
    let line = line.trim_start();
    let document = match line.strip_prefix("\"query\":") {
        Some(json) => serde_json::from_str(json.trim().trim_end_matches(',')).ok()?,
        None => line.to_owned(),
    };
    document.split(['\n', '}']).find_map(|definition| {
        let definition = definition.trim_start();
        let named = ["query", "mutation", "subscription"]
            .iter()
            .find_map(|keyword| definition.strip_prefix(keyword))?;
        let name: String = named
            .strip_prefix(char::is_whitespace)?
            .trim_start()
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        Some(name).filter(|name| !name.is_empty())
    })
}

/// What one complete line is to whoever reads `gh`'s standard error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Line {
    /// What `gh` writes whatever its debug setting.
    Said,
    /// What it writes under any debug setting.
    Plain,
    /// What it writes only of its requests.
    Request,
}

/// Reads `gh`'s standard error as it arrives.
#[derive(Debug)]
pub(super) struct Reader {
    setting: Setting,
    requests: Vec<Request>,
    /// The requests in flight, oldest first.
    open: Vec<usize>,
    /// A line whose newline has not arrived.
    partial: Vec<u8>,
}

impl Reader {
    pub fn new(setting: Setting) -> Self {
        Self {
            setting,
            requests: Vec::new(),
            open: Vec::new(),
            partial: Vec::new(),
        }
    }

    /// Reads `chunk`, and answers what of it, and of what was held back, goes on.
    pub fn read(&mut self, chunk: &[u8]) -> Vec<u8> {
        let mut relayed = Vec::new();
        let mut rest = chunk;
        while let Some(end) = rest.iter().position(|byte| *byte == b'\n') {
            self.partial.extend_from_slice(&rest[..=end]);
            rest = &rest[end + 1..];
            self.line(&mut relayed);
        }
        self.partial.extend_from_slice(rest);
        if self.open.is_empty() {
            // `gh` asks a terminal about itself in front of its first debug line, and waits
            // for the answer.
            while self.partial.first() == Some(&ESCAPE) {
                let Some(length) = escape_length(&self.partial) else {
                    return relayed;
                };
                relayed.extend(self.partial.drain(..length));
            }
            if !self.may_open_debug_output() {
                relayed.append(&mut self.partial);
            }
        }
        relayed
    }

    /// What was held back of a line that will not be finished.
    pub fn end(&mut self) -> Vec<u8> {
        let mut relayed = Vec::new();
        if !self.partial.is_empty() {
            self.line(&mut relayed);
        }
        relayed
    }

    pub fn requests(&mut self) -> Vec<Request> {
        self.open.clear();
        std::mem::take(&mut self.requests)
    }

    /// Whether what has arrived of a line may still turn out to be debug output. A prompt
    /// never is, and nobody would finish its line.
    fn may_open_debug_output(&self) -> bool {
        TRACES.into_iter().chain([REQUEST_AT]).any(|opening| {
            let opening = opening.as_bytes();
            let shared = opening.len().min(self.partial.len());
            self.partial[..shared] == opening[..shared]
        })
    }

    /// Takes the line held, complete now, and passes on what its caller is to see of it.
    fn line(&mut self, relayed: &mut Vec<u8>) {
        let raw = std::mem::take(&mut self.partial);
        let text = String::from_utf8_lossy(&raw);
        let line = uncoloured(&text);
        let kind = self.classify(line.trim_end_matches(['\n', '\r']));
        let relays = match kind {
            Line::Said => true,
            Line::Plain => self.setting != Setting::Off,
            Line::Request => self.setting == Setting::Requests,
        };
        if relays {
            relayed.extend_from_slice(&raw);
        } else if let Some((before, _)) = text.split_once(REQUEST_AT) {
            // What `gh` asks a terminal about its colours is not debug output.
            if kind == Line::Plain {
                relayed.extend_from_slice(before.as_bytes());
            }
        }
    }

    fn classify(&mut self, line: &str) -> Line {
        if let Some(at) = line.strip_prefix(REQUEST_AT) {
            let ambiguous = !self.open.is_empty();
            if ambiguous {
                self.each_open(|request| request.ambiguous = true);
            }
            let at = moment(at).unwrap_or_else(OffsetDateTime::now_utc);
            self.open.push(self.requests.len());
            self.requests.push(Request::sent(at, ambiguous));
            return Line::Plain;
        }
        let traced = TRACES.iter().any(|opening| line.starts_with(opening)) && line.ends_with(']');
        if self.open.is_empty() {
            return if traced { Line::Plain } else { Line::Said };
        }
        if let Some(took) = line.strip_prefix(REQUEST_TOOK) {
            self.close(duration(took));
            return Line::Plain;
        }
        // With every request in flight answered down to its body, any line is a body's,
        // whatever it looks like.
        if self.every_open(|request| request.phase == Phase::ResponseBody) {
            self.response_body(line);
            return Line::Request;
        }
        if let Some(url) = line.strip_prefix(REQUEST_TO) {
            if let Some(request) = self.last_open(|request| request.address.is_none()) {
                request.address = Address::read(url);
            }
            return Line::Plain;
        }
        if let Some(note) = line.strip_prefix("* ") {
            // Why a request failed, or what `gh` would not print of a body.
            let of_a_body = ["body ", "cannot "].iter().any(|it| note.starts_with(it));
            return if of_a_body {
                Line::Request
            } else {
                Line::Plain
            };
        }
        if let Some(head) = line.strip_prefix("> ") {
            self.request_head(head);
        } else if let Some(head) = line.strip_prefix("< ") {
            self.response_head(head);
        } else if line.is_empty() {
            self.blank();
        } else if traced {
            return Line::Plain;
        } else {
            self.body(line);
        }
        Line::Request
    }

    fn each_open(&mut self, mut act: impl FnMut(&mut Request)) {
        for at in &self.open {
            act(&mut self.requests[*at]);
        }
    }

    fn every_open(&self, is: impl Fn(&Request) -> bool) -> bool {
        self.open.iter().all(|at| is(&self.requests[*at]))
    }

    fn first_open(&mut self, is: impl Fn(&Request) -> bool) -> Option<&mut Request> {
        let at = self.open.iter().find(|at| is(&self.requests[**at]))?;
        Some(&mut self.requests[*at])
    }

    fn last_open(&mut self, is: impl Fn(&Request) -> bool) -> Option<&mut Request> {
        let at = self.open.iter().rev().find(|at| is(&self.requests[**at]))?;
        Some(&mut self.requests[*at])
    }

    /// Ends the request `* Request took` is about: the first answered, or one that never was.
    fn close(&mut self, took: Option<Duration>) {
        let answered = |at: &usize| self.requests[*at].status.is_some();
        let ended = self.open.iter().position(answered).unwrap_or(0);
        let at = self.open.remove(ended);
        self.requests[at].took = took;
    }

    fn request_head(&mut self, line: &str) {
        if let Some(method) = Method::read(line) {
            if let Some(request) = self.first_open(|request| request.method.is_none()) {
                request.method = Some(method);
            }
            return;
        }
        // Said of every request in flight: nothing tells whose header it is, and one that
        // never asked the cache is told from one it answered by when GitHub answered.
        let name = line.split(':').next().unwrap_or_default();
        let authorized = name.eq_ignore_ascii_case("authorization");
        let cacheable = name.eq_ignore_ascii_case("x-gh-cache-ttl");
        self.each_open(|request| {
            request.authorized |= authorized;
            request.cacheable |= cacheable;
        });
    }

    fn response_head(&mut self, line: &str) {
        if line.starts_with("HTTP/") {
            let status = line.split(' ').nth(1).and_then(Status::read);
            if let Some(request) = self.first_open(|request| request.status.is_none()) {
                request.status = status;
                request.phase = Phase::ResponseHead;
            }
            return;
        }
        let Some((name, value)) = line.split_once(": ") else {
            return;
        };
        for at in &self.open {
            let request = &mut self.requests[*at];
            if request.status.is_some() && request.take_header(name, value) {
                return;
            }
        }
    }

    fn blank(&mut self) {
        if let Some(request) = self.first_open(|request| request.phase == Phase::ResponseHead) {
            request.phase = Phase::ResponseBody;
        } else if let Some(request) = self.first_open(|r| r.phase == Phase::RequestHead) {
            request.phase = Phase::RequestBody;
        }
    }

    fn body(&mut self, line: &str) {
        let naming = |request: &Request| {
            request.phase == Phase::RequestBody
                && request.is_graphql()
                && request.operation.is_none()
        };
        match self.first_open(naming) {
            Some(request) => request.operation = operation(line),
            None => self.response_body(line),
        }
    }

    fn response_body(&mut self, line: &str) {
        let answered = self.first_open(|request| request.phase == Phase::ResponseBody);
        if let Some(request) = answered.filter(|request| request.is_body_read()) {
            // Not without end: `gh` prints nothing of a body past 100,000 bytes.
            request.body.push_str(line);
            request.body.push('\n');
        }
    }
}

/// How long a `gh` that has ended is given to have its standard error closed.
///
/// `tests/contract.rs` holds it to the contract's figure, and no journey times it: on a busy
/// host starting `onevcs` alone can take longer, so a ceiling near it would fail on nothing
/// and one well clear of it would prove nothing more. What a journey proves is that this is
/// what ends the wait: a process left holding the pipe for 30 s does not.
const DRAIN: Duration = Duration::from_millis(200);
/// How often a caller that is slow to read what is passed on is looked at again.
const LOOK: Duration = Duration::from_millis(10);
/// The most a pipe holds, and so the most `gh` can have left in one as it ended.
const PIPE_LIMIT: u64 = 1024 * 1024;

#[derive(Debug)]
struct Progress {
    reader: Reader,
    /// What was passed on, where it is handed back rather than written.
    kept: Vec<u8>,
    bytes: u64,
    /// Nothing is left to pass on, and the pipe has been asked for more.
    waiting: bool,
    ended: bool,
}

/// Where what `gh` says goes as it arrives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Passing {
    /// To this process's own standard error.
    Through,
    /// Into what [`Following::finish`] answers.
    Back,
}

/// One `gh`'s standard error, being read on a thread of its own.
#[derive(Debug)]
pub(crate) struct Following {
    shared: Arc<(Mutex<Progress>, Condvar)>,
    passing: Passing,
}

fn locked(shared: &(Mutex<Progress>, Condvar)) -> MutexGuard<'_, Progress> {
    shared.0.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Writes `said` to standard error. Nobody is told of one that will not take it, as `gh`
/// tells nobody.
fn say(said: &[u8]) {
    if !said.is_empty() {
        let _ = std::io::stderr().write_all(said);
    }
}

/// A thread ready to read one `gh`'s standard error, made before that `gh` is started: where
/// the system has no thread to give, the call is made unrecorded rather than not at all. No
/// journey takes a system's last thread from this process alone; a limit on its user's would
/// refuse the `gh` it starts as well.
#[derive(Debug)]
pub(crate) struct Follower {
    pipe: mpsc::Sender<Box<dyn Read + Send>>,
    following: Following,
}

impl Follower {
    pub(super) fn ready(setting: Setting, passing: Passing) -> Option<Self> {
        let shared = Arc::new((
            Mutex::new(Progress {
                reader: Reader::new(setting),
                kept: Vec::new(),
                bytes: 0,
                waiting: false,
                ended: false,
            }),
            Condvar::new(),
        ));
        let (pipe, given) = mpsc::channel::<Box<dyn Read + Send>>();
        let of_the_thread = Arc::clone(&shared);
        std::thread::Builder::new()
            .spawn(move || {
                let ended = Ended(of_the_thread);
                // A `gh` that never started has nothing to read.
                if let Ok(stderr) = given.recv() {
                    drain(stderr, &ended.0, passing);
                }
            })
            .ok()?;
        Some(Self {
            pipe,
            following: Following { shared, passing },
        })
    }

    /// Hands `stderr` over to the thread, to be read until it closes.
    pub fn follow(self, stderr: impl Read + Send + 'static) -> Following {
        // The thread takes it or, having panicked, has said it ended.
        let _ = self.pipe.send(Box::new(stderr));
        self.following
    }
}

/// Says the reading is over however it came to be.
struct Ended(Arc<(Mutex<Progress>, Condvar)>);

impl Drop for Ended {
    fn drop(&mut self) {
        locked(&self.0).ended = true;
        self.0 .1.notify_all();
    }
}

fn drain(mut stderr: Box<dyn Read + Send>, shared: &(Mutex<Progress>, Condvar), passing: Passing) {
    let mut chunk = vec![0; 64 * 1024];
    loop {
        locked(shared).waiting = true;
        let read = match stderr.read(&mut chunk) {
            Ok(0) => return,
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return,
        };
        let said = {
            let mut progress = locked(shared);
            progress.waiting = false;
            progress.bytes += read as u64;
            let mut said = progress.reader.read(&chunk[..read]);
            if passing == Passing::Back {
                progress.kept.append(&mut said);
            }
            said
        };
        // With nothing held: a caller slow to read this must not keep anybody else.
        say(&said);
    }
}

impl Following {
    /// The requests read, and what was passed back, once `gh` has ended.
    ///
    /// Waits for the pipe to close and no longer than [`DRAIN`], because a process `gh` left
    /// behind may hold it open for good. Only a caller still reading what `gh` itself said is
    /// waited for beyond that.
    pub(super) fn finish(self) -> (Vec<Request>, Vec<u8>) {
        let changed = &self.shared.1;
        let deadline = Instant::now() + DRAIN;
        let mut progress = locked(&self.shared);
        while !progress.ended {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            progress = changed
                .wait_timeout(progress, left)
                .map_or_else(|poisoned| poisoned.into_inner().0, |(held, _)| held);
        }
        let at_the_deadline = progress.bytes;
        loop {
            let before = progress.bytes;
            if progress.ended || before - at_the_deadline > PIPE_LIMIT {
                break;
            }
            progress = changed
                .wait_timeout(progress, LOOK)
                .map_or_else(|poisoned| poisoned.into_inner().0, |(held, _)| held);
            if progress.waiting && progress.bytes == before {
                break;
            }
        }
        let mut last = progress.reader.end();
        let requests = progress.reader.requests();
        let mut kept = std::mem::take(&mut progress.kept);
        drop(progress);
        match self.passing {
            Passing::Through => say(&last),
            Passing::Back => kept.append(&mut last),
        }
        (requests, kept)
    }
}
