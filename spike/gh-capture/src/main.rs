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

#[derive(Default)]
struct Req {
    at: String,
    url: String,
    method: String,
    path: String,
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
}

#[derive(PartialEq)]
enum Phase {
    ReqHeaders,
    ReqBody,
    RespHeaders,
    RespBody,
}

struct Parser {
    mode: CallerDebug,
    cur: Option<(Req, Phase)>,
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

    /// One complete stderr line (with its newline). Returns whether to relay it.
    fn line(&mut self, raw: &[u8]) -> bool {
        let text = String::from_utf8_lossy(raw);
        let line = text.trim_end_matches(['\n', '\r']);
        if raw.starts_with(START) {
            if let Some((req, _)) = self.cur.take() {
                self.records.push(req);
            }
            let req = Req { at: line[START.len()..].to_string(), ..Req::default() };
            self.cur = Some((req, Phase::ReqHeaders));
            self.debug_lines += 1;
            return self.relay_debug(raw);
        }
        let Some((req, phase)) = self.cur.as_mut() else {
            return true;
        };
        self.debug_lines += 1;
        if let Some(rest) = line.strip_prefix("* Request to ") {
            req.url = rest.to_string();
        } else if let Some(rest) = line.strip_prefix("* Request took ") {
            req.took_ms = go_duration_ms(rest);
            let (req, _) = self.cur.take().unwrap();
            self.records.push(req);
        } else if let Some(rest) = line.strip_prefix("> ") {
            if req.method.is_empty() {
                let mut it = rest.split(' ');
                req.method = it.next().unwrap_or("").to_string();
                req.path = it.next().unwrap_or("").to_string();
            }
        } else if let Some(rest) = line.strip_prefix("< ") {
            *phase = Phase::RespHeaders;
            if rest.starts_with("HTTP/") {
                req.status = rest.split(' ').nth(1).and_then(|s| s.parse().ok());
            } else if let Some((k, v)) = rest.split_once(": ") {
                match k.to_ascii_lowercase().as_str() {
                    "x-ratelimit-resource" => req.resource = Some(v.to_string()),
                    "x-ratelimit-limit" => req.limit = v.parse().ok(),
                    "x-ratelimit-remaining" => req.remaining = v.parse().ok(),
                    "x-ratelimit-used" => req.used = v.parse().ok(),
                    "x-ratelimit-reset" => req.reset = v.parse().ok(),
                    "x-github-request-id" => req.request_id = Some(v.to_string()),
                    _ => {}
                }
            }
        } else if line.is_empty() {
            *phase = match phase {
                Phase::ReqHeaders => Phase::ReqBody,
                Phase::RespHeaders => Phase::RespBody,
                Phase::ReqBody => Phase::ReqBody,
                Phase::RespBody => Phase::RespBody,
            };
        } else if *phase == Phase::ReqBody {
            if req.op.is_none() {
                req.op = op_name(line);
            }
        } else if line.starts_with("* ") && req.note.is_none() {
            req.note = Some(line[2..].chars().take(120).collect());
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
    let mut err = child.stderr.take().unwrap();

    // Relay stderr on its own thread so a grandchild that keeps stderr open cannot hold
    // the caller past gh's own exit by more than the drain grace below.
    let (tx, rx) = mpsc::channel::<Parser>();
    std::thread::spawn(move || {
        let mut p = Parser { mode, cur: None, records: Vec::new(), debug_lines: 0 };
        let mut out = std::io::stderr().lock();
        let mut buf = vec![0u8; 64 * 1024];
        let mut pending: Vec<u8> = Vec::new();
        loop {
            let n = match err.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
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
            if p.cur.is_none()
                && !pending.is_empty()
                && !START.starts_with(&pending[..pending.len().min(START.len())])
            {
                let _ = out.write_all(&pending);
                pending.clear();
            }
            let _ = out.flush();
        }
        if !pending.is_empty() && p.line(&pending) {
            let _ = out.write_all(&pending);
        }
        let _ = out.flush();
        if let Some((req, _)) = p.cur.take() {
            p.records.push(req);
        }
        let _ = tx.send(p);
    });

    let status: ExitStatus = child.wait().expect("wait for gh");
    let parser = rx.recv_timeout(Duration::from_millis(200)).ok();
    let code = status.code();

    if let (Some(p), Some(path)) = (parser.as_ref(), std::env::var_os("GHCAP_LOG")) {
        if !p.records.is_empty() {
            let unix_ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
            let mut all = String::new();
            for r in &p.records {
                all.push_str(&record_json(r, &argv, code, unix_ms));
            }
            let t = Instant::now();
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
                let _ = f.write_all(all.as_bytes());
            }
            let _ = t;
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
