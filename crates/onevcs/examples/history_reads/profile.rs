//! One measured command, or a window of a driver, as one JSON document.
//!
//! **Two passes.** `strace` slows what it watches, so wall, CPU, memory and bytes come
//! from a pass nothing traces and the counts from a second, traced one. A command that
//! changes what it reads is given `before`, which puts the state back ahead of each pass.
//!
//! `read_bytes` is the kernel's `rchar`: every byte a read call returned, from the page
//! cache or a pipe or the disk, of the process and the children it waited for. The disk's
//! own figure depends on what happened to be cached, and this one does not.

use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const SCHEMA: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub schema: u32,
    /// The arguments after the binary, no path of the host.
    pub command: String,
    pub wall_seconds: f64,
    pub cpu_seconds: f64,
    pub peak_rss_bytes: u64,
    pub read_bytes: u64,
    /// Files opened to read under the workload's roots.
    pub opens: u64,
    /// Of those, opens of a file this process had already opened.
    pub repeat_opens: u64,
    /// Direct children started.
    pub processes: u64,
    /// GitHub requests that reached the loopback host.
    pub host_requests: u64,
    /// onepipeline's own span record, `{}` for another binary.
    pub spans: Value,
}

/// What the counting pass saw beside the record's own fields: which kinds of file were
/// opened, by file name with every run of digits folded, so none names a run.
#[derive(Debug, Default)]
pub struct Counts {
    pub opens: u64,
    pub repeats: u64,
    pub processes: u64,
    pub by_kind: BTreeMap<String, u64>,
    pub programs: BTreeMap<String, u64>,
}

pub struct Asked<'a> {
    pub label: String,
    /// Builds the command afresh for each pass.
    pub command: &'a dyn Fn() -> Command,
    pub before: &'a dyn Fn(),
    pub roots: Vec<PathBuf>,
    pub scratch: PathBuf,
    pub loopback: Option<PathBuf>,
    pub stdin: Option<PathBuf>,
}

fn wire(command: &mut Command, asked: &Asked<'_>, name: &str) {
    let out = std::fs::File::create(asked.scratch.join(name)).expect("an output file");
    match &asked.stdin {
        Some(path) => command.stdin(std::fs::File::open(path).expect("the stdin file")),
        None => command.stdin(Stdio::null()),
    };
    command.stdout(out.try_clone().expect("a handle")).stderr(out);
}

/// Run the command twice and write what it did as one record.
pub fn measure(asked: &Asked<'_>) -> (Record, Counts, i32) {
    std::fs::create_dir_all(&asked.scratch).expect("a scratch directory");
    let spans = asked.scratch.join("spans");
    let _ = std::fs::remove_dir_all(&spans);
    std::fs::create_dir_all(&spans).expect("a spans directory");
    (asked.before)();
    let requests = requested(asked.loopback.as_deref());
    let mut command = (asked.command)();
    wire(&mut command, asked, "output");
    command.env("ONEPIPELINE_PROFILE_SPANS", &spans);
    let began = Instant::now();
    let child = command.spawn().expect("the command starts");
    let ended = reap(child, began);
    let host_requests = requested(asked.loopback.as_deref()) - requests;
    (asked.before)();
    let counts = traced(asked);
    let record = Record {
        schema: SCHEMA,
        command: asked.label.clone(),
        wall_seconds: ended.wall,
        cpu_seconds: ended.cpu,
        peak_rss_bytes: ended.rss,
        read_bytes: ended.read,
        opens: counts.opens,
        repeat_opens: counts.repeats,
        processes: counts.processes,
        host_requests,
        spans: spans_in(&spans, ended.pid),
    };
    (record, counts, ended.status)
}

struct Ended {
    pid: u32,
    wall: f64,
    cpu: f64,
    rss: u64,
    read: u64,
    status: i32,
}

/// Wait for the command, reading its I/O counters as it exits: the kernel hides them once
/// it has, so this process seizes it for that one stop, which costs a running command
/// nothing. They hold those of every child it reaped itself.
fn reap(child: Child, began: Instant) -> Ended {
    let pid = child.id();
    let id = pid as i32;
    let mut read = 0;
    // SAFETY: `pid` is a child of this process nothing else waits for, and `wait4` is given
    // live values of the types it fills.
    unsafe {
        let options = libc::PTRACE_O_TRACEEXIT as usize as *mut libc::c_void;
        let nothing = std::ptr::null_mut::<libc::c_void>();
        assert!(libc::ptrace(libc::PTRACE_SEIZE, id, nothing, options) == 0, "the command could not be watched: {}", std::io::Error::last_os_error());
        let mut usage: libc::rusage = std::mem::zeroed();
        let mut status = 0;
        loop {
            if libc::wait4(id, &mut status, libc::__WALL, &mut usage) != id {
                continue;
            }
            if !libc::WIFSTOPPED(status) {
                break;
            }
            let event = status >> 16;
            if event == libc::PTRACE_EVENT_EXIT {
                read = rchar(pid);
            }
            let signal = if event == 0 { libc::WSTOPSIG(status) } else { 0 };
            libc::ptrace(libc::PTRACE_CONT, id, nothing, signal as usize as *mut libc::c_void);
        }
        let wall = began.elapsed().as_secs_f64();
        let seconds = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
        Ended {
            pid,
            wall,
            cpu: seconds(usage.ru_utime) + seconds(usage.ru_stime),
            rss: usage.ru_maxrss as u64 * 1024,
            read,
            status: if libc::WIFEXITED(status) { libc::WEXITSTATUS(status) } else { -1 },
        }
    }
}

fn rchar(pid: u32) -> u64 {
    let text = std::fs::read_to_string(format!("/proc/{pid}/io")).expect("the kernel's I/O counters");
    text.lines().find_map(|line| line.strip_prefix("rchar: ")).and_then(|n| n.parse().ok()).expect("rchar")
}

/// The span record of `pid`: a command starting `onepipeline` again leaves one each.
fn spans_in(dir: &Path, pid: u32) -> Value {
    std::fs::read_dir(dir)
        .expect("the spans")
        .filter_map(|entry| std::fs::read(entry.ok()?.path()).ok())
        .filter_map(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .find(|record| record["pid"].as_u64().is_none_or(|own| own == u64::from(pid)))
        .unwrap_or_else(|| serde_json::json!({}))
}

/// How many requests the loopback has logged, one line each.
fn requested(log: Option<&Path>) -> u64 {
    log.and_then(|path| std::fs::read_to_string(path).ok()).map_or(0, |text| text.lines().count() as u64)
}

const CALLS: &str = "trace=execve,clone,clone3,fork,vfork,open,openat,openat2";

fn traced(asked: &Asked<'_>) -> Counts {
    let into = asked.scratch.join("trace");
    let _ = std::fs::remove_dir_all(&into);
    std::fs::create_dir_all(&into).expect("a trace directory");
    let inner = (asked.command)();
    let mut strace = Command::new("strace");
    strace.args(["-ff", "--seccomp-bpf", "-qq", "-s", "4096", "-e", CALLS, "-e", "signal=none", "-o"]).arg(into.join("t")).arg(inner.get_program()).args(inner.get_args()).env_clear();
    if let Some(dir) = inner.get_current_dir() {
        strace.current_dir(dir);
    }
    for (key, value) in inner.get_envs() {
        if let Some(value) = value {
            strace.env(key, value);
        }
    }
    wire(&mut strace, asked, "traced-output");
    let child = strace.spawn().expect("strace starts");
    let root = child.id();
    let _ = child.wait_with_output();
    let counts = counts(&into, None, &asked.roots);
    let _ = (root, std::fs::remove_dir_all(&into));
    counts
}

/// Read a `strace -ff` directory: the measured process is `of`, or the one that executed
/// first, with every thread it made; its other clones are its children.
fn counts(into: &Path, of: Option<u32>, roots: &[PathBuf]) -> Counts {
    #[derive(Default)]
    struct One {
        threads: Vec<u32>,
        children: Vec<u32>,
        opened: Vec<String>,
        ran: Option<String>,
    }
    let mut all: BTreeMap<u32, One> = BTreeMap::new();
    for entry in std::fs::read_dir(into).expect("the traces") {
        let path = entry.expect("a trace").path();
        let Some(pid) = path.extension().and_then(|e| e.to_str()).and_then(|e| e.parse::<u32>().ok()) else { continue };
        let mut one = One::default();
        for line in String::from_utf8_lossy(&std::fs::read(&path).expect("a trace")).lines() {
            let Some((call, _)) = line.split_once('(') else { continue };
            let result = line.rsplit_once("= ").and_then(|(_, n)| n.split_whitespace().next()?.parse::<u32>().ok());
            match call {
                "open" | "openat" | "openat2" if result.is_some() && line.contains("O_RDONLY") && !line.contains("O_DIRECTORY") => {
                    if let Some(path) = line.split('"').nth(1).filter(|path| roots.iter().any(|root| Path::new(path).starts_with(root))) {
                        one.opened.push(path.to_owned());
                    }
                }
                "execve" if line.ends_with("= 0") => {
                    one.ran.get_or_insert_with(|| line.split('"').nth(1).and_then(|p| p.rsplit('/').next()).unwrap_or("?").to_owned());
                }
                "clone" | "clone3" | "fork" | "vfork" => {
                    if let Some(made) = result {
                        if line.contains("CLONE_THREAD") { one.threads.push(made) } else { one.children.push(made) }
                    }
                }
                _ => {}
            }
        }
        all.insert(pid, one);
    }
    let made: BTreeSet<u32> = all.values().flat_map(|one| one.threads.iter().chain(&one.children)).copied().collect();
    let mut group: Vec<u32> = match of {
        // An attached trace never saw the threads made, so every task of the process then is given.
        Some(pid) => std::fs::read_dir(format!("/proc/{pid}/task")).map(|tasks| tasks.filter_map(|t| t.ok()?.file_name().to_str()?.parse().ok()).collect()).unwrap_or_else(|_| vec![pid]),
        None => vec![*all.keys().find(|pid| !made.contains(pid)).expect("a traced process")],
    };
    let mut at = 0;
    while at < group.len() {
        for thread in all.get(&group[at]).map(|one| one.threads.clone()).unwrap_or_default() {
            if !group.contains(&thread) {
                group.push(thread);
            }
        }
        at += 1;
    }
    let mut out = Counts::default();
    let mut seen = BTreeSet::new();
    for one in group.iter().filter_map(|pid| all.get(pid)) {
        for path in &one.opened {
            out.opens += 1;
            out.repeats += u64::from(!seen.insert(path.clone()));
            *out.by_kind.entry(kind_of(path)).or_default() += 1;
        }
        for child in &one.children {
            out.processes += 1;
            let ran = all.get(child).and_then(|one| one.ran.clone()).unwrap_or_else(|| "(no program)".into());
            *out.programs.entry(ran).or_default() += 1;
        }
    }
    out
}

/// A file's kind, naming nothing of the host: a name is printed only where the stack or
/// git chose it, and every other file is its extension under the kind of its directory.
fn kind_of(path: &str) -> String {
    const NAMES: [&str; 24] = [
        "config", "HEAD", "packed-refs", "index", "events.jsonl", "launch.json", "summary.json", "checkpoint.json", "plan.json", "result.json", "liveness.json", "registry.json", "rules.yml",
        "commands.jsonl", "command-outcomes.jsonl", "commands-cursor.json", "queue.json", "surfaces.jsonl", "deliveries.json", "ended.jsonl", "store-operations.jsonl", "driver.log", "releases.yml",
        "oneharness-sessions.jsonl",
    ];
    const EXTENSIONS: [&str; 9] = ["ndjson", "json", "jsonl", "yml", "yaml", "lock", "md", "toml", "pack"];
    let name = path.rsplit('/').next().unwrap_or_default();
    let shown = match name.rsplit_once('.') {
        _ if NAMES.contains(&name) => name.to_owned(),
        Some((_, extension)) if EXTENSIONS.contains(&extension) => format!("*.{extension}"),
        _ => "*".to_owned(),
    };
    const KINDS: [(&str, &str); 9] = [
        ("/streams/", "onevcs streams"), (".git/", "git"), ("/decisions/", "onevcs decisions"), ("/cache/", "onevcs cache"), ("/locks/", "onevcs locks"),
        ("/channel/", "run channel"), ("/human-items/", "human items"), ("/sessions/", "sessions"), ("/runs/", "run"),
    ];
    let kind = KINDS.iter().find(|(marker, _)| path.contains(marker)).map_or("other", |(_, kind)| kind);
    format!("{kind}: {shown}")
}

/// A driver this process started, measured over a window of what it does while it runs.
pub struct Driver {
    child: Child,
    scratch: PathBuf,
}

impl Driver {
    /// Start `command`, letting a sibling `strace` attach to it later: yama allows a
    /// process's own parent alone unless the process names another.
    pub fn start(mut command: Command, scratch: &Path) -> Self {
        std::fs::create_dir_all(scratch).expect("a scratch directory");
        let log = std::fs::File::create(scratch.join("driver.log")).expect("a log");
        command.stdin(Stdio::null()).stdout(log.try_clone().expect("a handle")).stderr(log).process_group(0);
        // SAFETY: `prctl` with these arguments touches only the calling process's own flags.
        unsafe {
            command.pre_exec(|| {
                libc::prctl(libc::PR_SET_PTRACER, libc::PR_SET_PTRACER_ANY, 0, 0, 0);
                Ok(())
            });
        }
        Self { child: command.spawn().expect("the driver starts"), scratch: scratch.to_owned() }
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn running(&mut self) -> bool {
        self.child.try_wait().expect("the driver").is_none()
    }

    fn cpu(&self) -> f64 {
        let stat = std::fs::read_to_string(format!("/proc/{}/stat", self.pid())).expect("the driver's stat");
        let fields: Vec<f64> = stat.rsplit_once(") ").expect("a stat line").1.split_whitespace().skip(11).take(4).filter_map(|n| n.parse().ok()).collect();
        // SAFETY: sysconf reads a constant of the running system.
        fields.iter().sum::<f64>() / unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64
    }

    fn peak(&self) -> u64 {
        let status = std::fs::read_to_string(format!("/proc/{}/status", self.pid())).expect("the driver's status");
        status.lines().find_map(|line| line.strip_prefix("VmHWM:")).and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok()).expect("VmHWM") * 1024
    }

    /// One window untraced and then one as long traced, as one record. `spans` stays `{}`:
    /// the engine writes its span record as it ends, over its whole life and not a window.
    pub fn window(&mut self, label: &str, length: Duration, roots: &[PathBuf], loopback: Option<&Path>) -> (Record, Counts) {
        let (cpu, read, requests, began) = (self.cpu(), rchar(self.pid()), requested(loopback), Instant::now());
        std::thread::sleep(length);
        let wall = began.elapsed().as_secs_f64();
        let (cpu, read, requests) = (self.cpu() - cpu, rchar(self.pid()) - read, requested(loopback) - requests);
        assert!(self.running(), "the driver ended inside its window");
        let into = self.scratch.join("trace");
        let _ = std::fs::remove_dir_all(&into);
        std::fs::create_dir_all(&into).expect("a trace directory");
        let mut tracer = Command::new("strace")
            .args(["-ff", "-qq", "-s", "4096", "-e", CALLS, "-e", "signal=none", "-o"])
            .arg(into.join("t"))
            .args(["-p", &self.pid().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(self.scratch.join("strace.log")).expect("a log"))
            .spawn()
            .expect("strace starts");
        std::thread::sleep(length);
        // SAFETY: the signal goes to the tracer this function started and has not reaped.
        unsafe { libc::kill(tracer.id() as i32, libc::SIGINT) };
        let _ = tracer.wait();
        let counts = counts(&into, Some(self.pid()), roots);
        let _ = std::fs::remove_dir_all(&into);
        let record = Record {
            schema: SCHEMA,
            command: label.to_owned(),
            wall_seconds: wall,
            cpu_seconds: cpu,
            peak_rss_bytes: self.peak(),
            read_bytes: read,
            opens: counts.opens,
            repeat_opens: counts.repeats,
            processes: counts.processes,
            host_requests: requests,
            spans: serde_json::json!({}),
        };
        (record, counts)
    }

    /// End the process group this started, and nothing else.
    pub fn stop(mut self) {
        // SAFETY: the group is the one `start` made for its own child.
        unsafe { libc::kill(-(self.pid() as i32), libc::SIGTERM) };
        let began = Instant::now();
        while self.running() && began.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(100));
        }
        // SAFETY: as above.
        unsafe { libc::kill(-(self.pid() as i32), libc::SIGKILL) };
        let _ = self.child.wait();
    }
}
