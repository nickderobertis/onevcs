//! `ghcap`: a throwaway pass-through for spike-gh-capture.
//!
//! Runs the real gh (`GHCAP_GH`, default `/usr/bin/gh`) with `GH_DEBUG=api`, takes gh's
//! debug blocks out of its stderr, appends one JSON record per HTTP request to `GHCAP_LOG`
//! (nothing is recorded when it is unset), and hands the caller everything else unchanged:
//! stdin and stdout are inherited, the rest of stderr is relayed as it arrives, and the
//! exit status (or terminating signal) is gh's own.
//!
//! A caller's own debug setting is honoured: with `GH_DEBUG` (or the legacy `DEBUG`) asking
//! for `api`, every debug line is relayed; asking for plain debug, only the `* ` lines plain
//! debug prints; otherwise none.

use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq)]
enum CallerDebug {
    Off,
    Plain,
    Api,
}

/// gh's own rule (`utils.IsDebugEnabled`): `GH_DEBUG` when set, else the legacy `DEBUG`.
fn caller_debug() -> (CallerDebug, Option<OsString>, Option<OsString>) {
    let gh_debug = std::env::var_os("GH_DEBUG");
    let legacy = std::env::var_os("DEBUG");
    let mode = match &gh_debug {
        Some(v) => {
            let v = v.to_string_lossy();
            match v.as_ref() {
                "false" | "0" | "no" | "" => CallerDebug::Off,
                v if v.contains("api") => CallerDebug::Api,
                _ => CallerDebug::Plain,
            }
        }
        None => match legacy.as_ref().map(|v| v.to_string_lossy().into_owned()).as_deref() {
            Some("api") => CallerDebug::Api,
            Some("true" | "1" | "yes") => CallerDebug::Plain,
            _ => CallerDebug::Off,
        },
    };
    (mode, gh_debug, legacy)
}

#[derive(Default, Clone)]
struct Req {
    at: String,
    url: String,
    method: String,
    path: String,
    content_length: u64,
    cache_ttl: bool,
    status: Option<u16>,
    resource: Option<String>,
    limit: Option<u64>,
    remaining: Option<u64>,
    used: Option<u64>,
    reset: Option<u64>,
    request_id: Option<String>,
    took_ms: Option<f64>,
    op: Option<String>,
    note: Option<String>,
    /// More than one request was awaiting a response when this one's arrived, so the
    /// pairing of response to request is a guess (gh's debug output carries no id).
    ambiguous: bool,
    /// No response part was seen for it (gh exited, or the request failed).
    unanswered: bool,
}

/// gh (through httpretty) logs each request as `* Request at`, `* Request to`, `> ` request
/// line and headers, a blank line, the request body if any, then `< HTTP/…`, the `< `
/// headers, the response body, and `* Request took …` — even when the request fails in
/// transport (a `* <error>` line comes before `took`). Concurrent requests (`gh pr checks`
/// sends three at once) interleave those lines one by one, and nothing in a response line
/// names its request. So:
///
/// - **Separation** counts requests in flight (`Request at` minus `Request took`): every line
///   while one is in flight is gh's debug output, every other line is gh's own stderr.
/// - **Attribution** is exact while one request is in flight at a time; for a burst of
///   overlapping requests the count and the multiset of statuses and rate-limit readings are
///   exact, but which response belongs to which request is a guess, flagged `ambiguous`.
struct Parser {
    mode: CallerDebug,
    /// Indices into `records` of requests in flight, oldest first.
    open: Vec<usize>,
    /// The record the latest `< HTTP/` line was given to.
    resp: Option<usize>,
    records: Vec<Req>,
    debug_lines: u64,
}

const START: &[u8] = b"* Request at ";

fn json_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Go's `time.Duration.String()`: `437.530315ms`, `1.2s`, `850µs`, `1m2.5s`.
fn go_duration_ms(s: &str) -> Option<f64> {
    let s = s.trim();
    let (mut total, mut rest) = (0.0f64, s);
    while !rest.is_empty() {
        let n = rest.find(|c: char| !(c.is_ascii_digit() || c == '.'))?;
        let num: f64 = rest[..n].parse().ok()?;
        rest = &rest[n..];
        let units: [(&str, f64); 7] = [
            ("ns", 1e-6),
            ("µs", 1e-3),
            ("us", 1e-3),
            ("ms", 1.0),
            ("s", 1e3),
            ("m", 60e3),
            ("h", 3600e3),
        ];
        let (u, f) = units.iter().find(|(u, _)| rest.starts_with(u))?;
        total += num * f;
        rest = &rest[u.len()..];
    }
    Some(total)
}

/// The line without terminal escapes: gh colours its debug output when stdout is a terminal
/// (`< \x1b[34;1mHTTP/2.0\x1b[0m \x1b[31m404 Not Found\x1b[0m`), and may precede a line with
/// its terminal queries (`\x1b]11;?\x1b\\\x1b[6n`).
fn strip_ansi(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == 0x1b && i + 1 < b.len() && b[i + 1] == b'[' {
            i += 2;
            while i < b.len() && !(0x40..=0x7e).contains(&b[i]) {
                i += 1;
            }
            i += 1;
        } else if b[i] == 0x1b && i + 1 < b.len() && b[i + 1] == b']' {
            i += 2;
            while i < b.len() && b[i] != 0x07 && !(b[i] == 0x1b && b.get(i + 1) == Some(&b'\\')) {
                i += 1;
            }
            i += if i < b.len() && b[i] == 0x07 { 1 } else { 2 };
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The first named operation in a GraphQL document: `query Name`, `mutation Name`.
fn op_name(line: &str) -> Option<String> {
    for kw in ["query", "mutation", "subscription"] {
        let mut from = 0;
        while let Some(i) = line[from..].find(kw) {
            let at = from + i;
            from = at + kw.len();
            let before_ok = at == 0
                || !line.as_bytes()[at - 1].is_ascii_alphanumeric() && line.as_bytes()[at - 1] != b'_';
            let after = &line[at + kw.len()..];
            if !before_ok || !after.starts_with(|c: char| c.is_whitespace()) {
                continue;
            }
            let name: String = after
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if !name.is_empty() {
                return Some(name);
            }
        }
    }
    None
}

impl Parser {
    fn relay_debug(&self, line: &[u8]) -> bool {
        match self.mode {
            CallerDebug::Api => true,
            CallerDebug::Plain => line.starts_with(b"* "),
            CallerDebug::Off => false,
        }
    }

    fn in_flight(&self) -> bool {
        !self.open.is_empty()
    }

    fn first_open(&self, f: impl Fn(&Req) -> bool) -> Option<usize> {
        self.open.iter().copied().find(|&i| f(&self.records[i]))
    }

    fn last_open(&self, f: impl Fn(&Req) -> bool) -> Option<usize> {
        self.open.iter().rev().copied().find(|&i| f(&self.records[i]))
    }

    fn finish(&mut self) {
        for i in self.open.drain(..) {
            self.records[i].unanswered = true;
        }
    }

    /// One complete stderr line (with its newline). Returns whether to relay it.
    fn line(&mut self, raw: &[u8]) -> bool {
        let text = strip_ansi(&String::from_utf8_lossy(raw));
        let line = text.trim_end_matches(['\n', '\r']);

        if line.as_bytes().starts_with(START) {
            self.debug_lines += 1;
            let ambiguous = self.in_flight();
            if ambiguous {
                for &i in &self.open {
                    self.records[i].ambiguous = true;
                }
            }
            self.records.push(Req { at: line[START.len()..].to_string(), ambiguous, ..Req::default() });
            self.open.push(self.records.len() - 1);
            return self.relay_debug(raw);
        }
        if !self.in_flight() {
            // Plain debug also prints each command gh runs, as `[git remote -v]`.
            if line.starts_with('[') && line.ends_with(']') && line.len() > 2 {
                self.debug_lines += 1;
                return self.mode != CallerDebug::Off;
            }
            return true;
        }
        self.debug_lines += 1;

        if let Some(rest) = line.strip_prefix("* Request to ") {
            if let Some(i) = self.last_open(|r| r.url.is_empty()) {
                self.records[i].url = rest.to_string();
            }
        } else if let Some(rest) = line.strip_prefix("* Request took ") {
            let i = self
                .resp
                .filter(|i| self.open.contains(i))
                .or_else(|| self.first_open(|_| true))
                .unwrap();
            self.records[i].took_ms = go_duration_ms(rest);
            self.open.retain(|&j| j != i);
            self.resp = None;
        } else if let Some(rest) = line.strip_prefix("* ") {
            if let Some(i) = self.first_open(|r| r.status.is_none() && r.note.is_none()) {
                self.records[i].note = Some(rest.chars().take(120).collect());
            }
        } else if let Some(rest) = line.strip_prefix("> ") {
            let mut words = rest.split(' ');
            let first = words.next().unwrap_or("");
            if rest.ends_with(" HTTP/1.1") || rest.ends_with(" HTTP/2.0") {
                if let Some(i) = self.first_open(|r| r.method.is_empty()) {
                    self.records[i].method = first.to_string();
                    self.records[i].path = words.next().unwrap_or("").to_string();
                }
            } else if let Some((k, v)) = rest.split_once(": ") {
                if let Some(i) = self.last_open(|r| !r.method.is_empty() && r.status.is_none()) {
                    let r = &mut self.records[i];
                    match k.to_ascii_lowercase().as_str() {
                        "content-length" => r.content_length = v.trim().parse().unwrap_or(0),
                        "x-gh-cache-ttl" => r.cache_ttl = true,
                        _ => {}
                    }
                }
            }
        } else if let Some(rest) = line.strip_prefix("< ") {
            if rest.starts_with("HTTP/") {
                if let Some(i) = self.first_open(|r| r.status.is_none()) {
                    self.records[i].status = rest.split(' ').nth(1).and_then(|s| s.parse().ok());
                    self.resp = Some(i);
                }
            } else if let (Some(i), Some((k, v))) = (self.resp, rest.split_once(": ")) {
                let r = &mut self.records[i];
                match k.to_ascii_lowercase().as_str() {
                    "x-ratelimit-resource" => r.resource = Some(v.to_string()),
                    "x-ratelimit-limit" => r.limit = v.parse().ok(),
                    "x-ratelimit-remaining" => r.remaining = v.parse().ok(),
                    "x-ratelimit-used" => r.used = v.parse().ok(),
                    "x-ratelimit-reset" => r.reset = v.parse().ok(),
                    "x-github-request-id" => r.request_id = Some(v.to_string()),
                    _ => {}
                }
            }
        } else if !line.is_empty() {
            // A body line. Only a request body (before its response began) can name the
            // GraphQL operation; a response body could quote any text.
            if let Some(i) =
                self.last_open(|r| r.path == "/graphql" && r.op.is_none() && r.status.is_none())
            {
                self.records[i].op = op_name(line);
            }
        }
        self.relay_debug(raw)
    }
}

fn record_json(req: &Req, argv: &[OsString], exit: Option<i32>, unix_ms: u128) -> String {
    let mut s = String::with_capacity(400);
    s.push_str("{\"v\":1,\"tool\":\"gh\",\"at\":");
    json_str(&mut s, &req.at);
    s.push_str(&format!(",\"logged_ms\":{unix_ms},\"pid\":{}", std::process::id()));
    s.push_str(",\"cmd\":");
    let cmd: Vec<String> = argv
        .iter()
        .take(2)
        .map(|a| a.to_string_lossy().into_owned())
        .filter(|a| !a.starts_with('-'))
        .collect();
    json_str(&mut s, &cmd.join(" "));
    s.push_str(",\"method\":");
    json_str(&mut s, &req.method);
    let host = req
        .url
        .split("://")
        .nth(1)
        .and_then(|r| r.split('/').next())
        .unwrap_or("");
    s.push_str(",\"host\":");
    json_str(&mut s, host);
    s.push_str(",\"path\":");
    json_str(&mut s, &req.path);
    let num = |s: &mut String, k: &str, v: Option<u64>| {
        if let Some(v) = v {
            s.push_str(&format!(",\"{k}\":{v}"));
        }
    };
    num(&mut s, "status", req.status.map(u64::from));
    if let Some(r) = &req.resource {
        s.push_str(",\"resource\":");
        json_str(&mut s, r);
    }
    num(&mut s, "limit", req.limit);
    num(&mut s, "remaining", req.remaining);
    num(&mut s, "used", req.used);
    num(&mut s, "reset", req.reset);
    if let Some(ms) = req.took_ms {
        s.push_str(&format!(",\"ms\":{ms:.1}"));
    }
    if let Some(op) = &req.op {
        s.push_str(",\"op\":");
        json_str(&mut s, op);
    }
    if let Some(id) = &req.request_id {
        s.push_str(",\"request_id\":");
        json_str(&mut s, id);
    }
    if req.cache_ttl && req.took_ms.is_some_and(|ms| ms < 50.0) {
        s.push_str(",\"cached\":true");
    }
    if req.ambiguous {
        s.push_str(",\"ambiguous\":true");
    }
    if req.unanswered {
        s.push_str(",\"unanswered\":true");
    }
    if let Some(n) = &req.note {
        s.push_str(",\"note\":");
        json_str(&mut s, n);
    }
    if let Some(e) = exit {
        s.push_str(&format!(",\"exit\":{e}"));
    }
    s.push_str("}\n");
    s
}

fn main() {
    let t0 = Instant::now();
    let argv: Vec<OsString> = std::env::args_os().skip(1).collect();
    let real = std::env::var_os("GHCAP_GH").unwrap_or_else(|| "/usr/bin/gh".into());
    let (mode, _, _) = caller_debug();

    // The terminal's Ctrl-C reaches gh too; gh decides, and we report what it did.
    unsafe {
        libc::signal(libc::SIGINT, libc::SIG_IGN);
        libc::signal(libc::SIGQUIT, libc::SIG_IGN);
    }
    let mut cmd = Command::new(&real);
    cmd.args(&argv).env("GH_DEBUG", "api").stderr(Stdio::piped());
    unsafe {
        use std::os::unix::process::CommandExt;
        cmd.pre_exec(|| {
            libc::signal(libc::SIGINT, libc::SIG_DFL);
            libc::signal(libc::SIGQUIT, libc::SIG_DFL);
            Ok(())
        });
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("ghcap: cannot run {}: {e}", real.to_string_lossy());
            std::process::exit(127);
        }
    };
    let t_spawned = Instant::now();
    let mut err = child.stderr.take().unwrap();
    // Spike instrumentation: a copy of gh's unfiltered stderr, to count its requests.
    let mut tee = std::env::var_os("GHCAP_TEE")
        .and_then(|p| OpenOptions::new().create(true).append(true).open(p).ok());

    // Relay stderr on its own thread so a grandchild that keeps stderr open cannot hold
    // the caller past gh's own exit by more than the drain grace below.
    let (tx, rx) = mpsc::channel::<Parser>();
    std::thread::spawn(move || {
        let mut p = Parser { mode, open: Vec::new(), resp: None, records: Vec::new(), debug_lines: 0 };
        let mut out = std::io::stderr().lock();
        let mut buf = vec![0u8; 64 * 1024];
        let mut pending: Vec<u8> = Vec::new();
        loop {
            let n = match err.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            if let Some(t) = tee.as_mut() {
                let _ = t.write_all(&buf[..n]);
            }
            pending.extend_from_slice(&buf[..n]);
            let mut start = 0;
            while let Some(i) = pending[start..].iter().position(|&b| b == b'\n') {
                let end = start + i + 1;
                if p.line(&pending[start..end]) {
                    let _ = out.write_all(&pending[start..end]);
                }
                start = end;
            }
            pending.drain(..start);
            // A partial line outside a debug block that cannot become one (a prompt) is
            // relayed at once rather than held for a newline that may never come.
            let could_open = |pre: &[u8]| pre.starts_with(&pending[..pending.len().min(pre.len())]);
            if !p.in_flight() && !pending.is_empty() && !could_open(START) {
                let _ = out.write_all(&pending);
                pending.clear();
            }
            let _ = out.flush();
        }
        if !pending.is_empty() && p.line(&pending) {
            let _ = out.write_all(&pending);
        }
        let _ = out.flush();
        p.finish();
        let _ = tx.send(p);
    });

    let status: ExitStatus = child.wait().expect("wait for gh");
    let t_exited = Instant::now();
    let parser = rx.recv_timeout(Duration::from_millis(200)).ok();
    let code = status.code();

    if let (Some(p), Some(path)) = (parser.as_ref(), std::env::var_os("GHCAP_LOG")) {
        if !p.records.is_empty() {
            let unix_ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
            let mut all = String::new();
            for r in &p.records {
                all.push_str(&record_json(r, &argv, code, unix_ms));
            }
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
                let _ = f.write_all(all.as_bytes());
            }
        }
    }
    // Spike instrumentation: the wall time ghcap itself spent before gh started and after
    // gh exited (draining, parsing the tail, appending), in microseconds.
    if let Some(path) = std::env::var_os("GHCAP_TIMING") {
        let t_end = Instant::now();
        let line = format!(
            "{} {}\n",
            (t_spawned - t0).as_micros(),
            (t_end - t_exited).as_micros()
        );
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
            let _ = f.write_all(line.as_bytes());
        }
    }

    use std::os::unix::process::ExitStatusExt;
    if let Some(sig) = status.signal() {
        unsafe {
            libc::signal(sig, libc::SIG_DFL);
            libc::kill(libc::getpid(), sig);
        }
    }
    std::process::exit(code.unwrap_or(1));
}
