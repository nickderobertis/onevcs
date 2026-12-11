//! The processes a run root left running, and stopping them before it is removed.
//!
//! A publication runs the repository's own hooks, and verifications start daemons —
//! ones that outlive the publication that started them. Removing the directory
//! reclaims nothing while one is running: the blocks a process holds open stay
//! allocated after the files are unlinked, and it goes on working against a tree
//! that is gone.
//!
//! **What names such a process is its working directory.** A hook runs in
//! the run root's worktree and everything it starts inherits that directory, so a
//! process sitting inside a run root this crate has already proven finished is one
//! that run left behind. Nothing is inferred from a name, a command line, or a
//! parent — those would each be this crate guessing which of a host's processes are
//! its business.
//!
//! A holder's parent, its state and how long it has been running are *reported*, and
//! that is a different question from which processes these are: nothing here is
//! selected, spared or signalled on the strength of one. What they are for is the
//! refusal — see [`Holder`]'s rendering — and a host that will not answer one of them
//! says so there rather than having it guessed.
//!
//! That one answer serves two verbs. The sweep asks it of a run root it has already
//! proven finished, and stops what it finds. [`crate::workspace::close`] asks it of
//! a session and **refuses** on any answer at all: a session somebody is working in
//! is not finished, and nothing there is this crate's to stop.
//!
//! Two are never signalled: this process, and anything it descends from — an
//! operator who ran a sweep from inside a workspace is not a daemon. Nor is a pid a
//! signal cannot name one process by, which [`Pid`] makes unrepresentable. And the
//! working directory is read again immediately before each signal, so a pid that
//! exited between the search and the act cannot be signalled as whatever reused it.
//!
//! All three hosts answer the same question the same way — the working directory a
//! process resolves relative paths against — each out of its own process table:
//! `/proc` on Linux, `proc_pidinfo` on macOS, and on Windows the process's own
//! parameters block, which is where every Windows tool that names a process's
//! directory reads it. A process that merely holds a file open inside the tree is not
//! a holder on any of them.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::guidance;

/// A process id a signal can name exactly one process by.
///
/// `0` and every negative value are how `kill` spells a whole process *group*, and
/// `1` is the host's own init. Neither is representable here, so the guard is the
/// type rather than a check at each of the two places a signal is sent.
// Serialized as the bare number, which is how `onevcs sweep --format json` names the
// processes a reclaimed workspace left running.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(transparent)]
pub struct Pid(i32);

impl Pid {
    /// The one way to make one: out of a pid this host listed, checked here.
    fn new(raw: u32) -> Option<Self> {
        i32::try_from(raw).ok().filter(|pid| *pid > 1).map(Pid)
    }

    /// The number, as a report that is not about signalling carries it.
    pub(crate) fn number(self) -> u32 {
        self.0.unsigned_abs()
    }
}

impl fmt::Display for Pid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "pid {}", self.0)
    }
}

/// The process a holder was started by, as a refusal names it.
///
/// A type of its own beside [`Pid`] because the two answer different questions. A
/// `Pid` is one a *signal* may name, which is why it refuses `1` — and `1` is exactly
/// the answer that matters here, since a holder reparented to init is one whose
/// dispatch has already gone. What this refuses instead is `0`, which names no process
/// an operator could go and look at: a parent a host reports as `0` is a parent it did
/// not answer, and it reads as unanswered rather than as a pid nobody has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ParentPid(u32);

/// Made only where a host answers a parent at all — which is every host with a process
/// table, and any test build, where the fixtures below drive one host's reading from
/// another.
#[cfg(any(target_os = "linux", target_os = "macos", windows, test))]
impl ParentPid {
    fn new(raw: u32) -> Option<Self> {
        (raw > 0).then_some(ParentPid(raw))
    }
}

impl fmt::Display for ParentPid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "parent pid {}", self.0)
    }
}

/// What this crate asks a process to do, which is the whole of what it ever asks.
///
/// Two, and no way to spell a third: what a reclamation may do to a process it did
/// not start is ask it to stop and then end it, and a number at that boundary is a
/// signal this crate has no business sending.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Signal {
    /// Put your state down and go.
    Terminate,
    /// You did not.
    Kill,
}

/// One process working inside a run root.
///
/// Made here and nowhere else: a holder whose path somebody else supplied would be
/// this crate signalling a process on a caller's say-so.
#[derive(Debug, Clone)]
pub struct Holder {
    pid: Pid,
    cwd: PathBuf,
    vitals: Vitals,
}

impl Holder {
    /// The process, as a report names it and a signal reaches it.
    pub fn pid(&self) -> Pid {
        self.pid
    }
}

/// What this host could establish about a holder besides where it is working.
///
/// Every field is its own answer, because a host's is not all-or-nothing: a process
/// table can name a parent and decline a start time, and one that answered nothing at
/// all is a process that exited between being listed and being asked about. What is
/// unanswered stays unanswered all the way into the refusal — this is the one place a
/// plausible-looking number would be indistinguishable from a real one.
#[derive(Debug, Clone, Default)]
struct Vitals {
    /// The process that started it, as this host reports it now.
    parent: Option<ParentPid>,
    /// What it is doing, where this host named a state this crate has a word for.
    state: Option<State>,
    /// How long it has been running.
    running_for: Option<Duration>,
}

/// What a process is doing, in the one vocabulary both supported hosts answer in.
///
/// The states a *holder* can be in and no others, which is why neither host's dead or
/// zombie value is here and why Linux's idle is not: a holder is a process whose
/// working directory one of these hosts answered a moment ago, and an idle one is a
/// kernel thread that has no working directory to answer. A value neither table below
/// names — the ones left out, and whatever a later kernel adds — is *unanswered*
/// rather than given a word, so drift in either vocabulary costs an answer and can
/// never produce a wrong one.
/// A Linux test build is the one configuration that constructs all six, because it
/// compiles the macOS half of the vocabulary beside its own in order to drive it from
/// the recorded values in `tests` — so there the expectation would go unfulfilled.
#[cfg_attr(
    not(all(test, target_os = "linux")),
    expect(
        dead_code,
        reason = "each host names a subset — `Starting` is macOS's alone, `WaitingOnTheHost` \
                  and `StoppedByATracer` are Linux's, and a build with no process table to \
                  read names none — so which variants a target constructs is a fact about \
                  that target"
    )
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Made, and not yet running. macOS names this; Linux has no letter for it.
    Starting,
    Running,
    Sleeping,
    /// In a sleep no signal interrupts, which is where a process waiting on the disk
    /// sits. Linux names this; macOS has no value for it.
    WaitingOnTheHost,
    Stopped,
    /// Stopped by a tracer rather than by a signal, which Linux distinguishes.
    StoppedByATracer,
}

impl fmt::Display for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            State::Starting => "starting",
            State::Running => "running",
            State::Sleeping => "sleeping",
            State::WaitingOnTheHost => "waiting on the host",
            State::Stopped => "stopped",
            State::StoppedByATracer => "stopped by a tracer",
        })
    }
}

/// How a refusal names one holder.
///
/// The pid a signal reaches it by, the directory that is *why* it holds the run root,
/// and then everything else this host could establish about it. Those last three are
/// what a refusal used to leave out, and leaving them out is what made an orphan
/// unreadable: a copy process reparented to init and spinning for twelve minutes was
/// named as a number and a directory, which is exactly how a live dispatch is named,
/// and the operator's move is opposite in the two cases. Each is answered or
/// *unanswered*; none is guessed.
impl fmt::Display for Holder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // llmlint: ignore-block[changed_behavior_has_e2e] the three *answered* readings
        // are driven end to end, by
        // `a_refused_close_says_enough_about_a_holder_to_tell_an_orphan_from_a_live_dispatch`
        // over two real processes holding a real run root. The three fallbacks beside
        // them are unbuildable as a journey on either platform this suite runs on: a
        // holder is by construction a process whose working directory `holding` read a
        // moment earlier, and a host that answered that answers the rest of the same
        // process table entry. What reaches them is a host that declined between the
        // two reads, and on Windows the state, which that host has no answer for —
        // `sealed_prepare_and_close_refuse_unfinished_merges_wrong_branches_and_occupants`
        // holds the Windows refusal to `state unanswered` on the `cross` job. The unit
        // test below
        // holds them for that reason, and it holds the thing that matters: that an
        // absent parent does not read as `parent pid 0` and an absent start does not
        // read as a process that began this second.
        write!(
            f,
            "{pid} in {cwd}, {parent}, {state}, {running}",
            pid = self.pid,
            cwd = self.cwd.display(),
            parent = self.vitals.parent.map_or_else(
                || "parent unanswered".to_owned(),
                |parent| parent.to_string()
            ),
            state = self.vitals.state.map_or_else(
                || "state unanswered".to_owned(),
                |state| format!("state {state}"),
            ),
            running = self.vitals.running_for.map_or_else(
                || "running time unanswered".to_owned(),
                |window| format!("running for {}", guidance::describe_duration(window)),
            ),
        )
        // llmlint: ignore-end[changed_behavior_has_e2e]
    }
}

/// How long a signalled process is given to go before the next one is sent.
///
/// A daemon that handles `SIGTERM` closes its socket and unlinks its own state
/// first, and one killed outright leaves that behind; two seconds is what a
/// well-behaved one needs and what the sweep waits before deciding this one is not.
const GRACE: Duration = Duration::from_secs(2);

const POLL: Duration = Duration::from_millis(20);

/// One look at where every process this host can show is working, taken the first
/// time a read asks and answered from for the rest of that read.
///
/// For a read that asks [`holding`]'s question of many run roots, each of which used
/// to list every process on the host and read where each one works: the answer it
/// gives about each run root is the one [`holding`] would give, as of that one look.
#[derive(Default)]
pub(crate) struct Look(std::sync::OnceLock<Vec<PathBuf>>);

impl Look {
    /// Take the look now, rather than the first time a run root is asked about.
    pub(crate) fn take(&self) {
        self.anybody_in(Path::new("/"));
    }

    /// Whether [`holding`] would name anybody inside `run_root`, as of this look.
    pub(crate) fn anybody_in(&self, run_root: &Path) -> bool {
        let run_root = comparable(run_root);
        self.0
            .get_or_init(|| {
                let ours = ancestry();
                live_pids()
                    .into_iter()
                    .filter(|pid| !ours.contains(pid))
                    .filter_map(Pid::new)
                    .filter_map(working_dir)
                    .collect()
            })
            .iter()
            .any(|cwd| cwd.starts_with(&run_root))
    }
}

/// Every process this host can show is working inside `run_root`.
///
/// The answer is what it can *show*: a process this user may not ask about is not
/// one it could signal either, and it is left out rather than guessed at.
pub fn holding(run_root: &Path) -> Vec<Holder> {
    let run_root = comparable(run_root);
    let ours = ancestry();
    let mut found: Vec<Holder> = live_pids()
        .into_iter()
        .filter(|pid| !ours.contains(pid))
        .filter_map(Pid::new)
        .filter_map(|pid| working_dir(pid).map(|cwd| (pid, cwd)))
        .filter(|(_, cwd)| cwd.starts_with(&run_root))
        // Asked of the holders alone, rather than of every process on the host: this
        // is a second read per process, and the answer is only ever reported about
        // one that turned out to be working inside the run root.
        .map(|(pid, cwd)| Holder {
            pid,
            cwd,
            vitals: vitals(pid),
        })
        .collect();
    found.sort_by_key(|holder| holder.pid.0);
    found
}

/// What became of one process a reclamation asked to stop.
///
/// One value per process rather than two lists beside each other: a pid is in
/// exactly one of these states, and a shape that could carry it in both would let a
/// report say a process both let go of a workspace and is still writing into it.
pub enum Outcome {
    /// It was signalled, and afterwards it was no longer working inside the run root
    /// — which is what this can *see*, and all a caller is told: a process that
    /// stopped and one that moved away look the same from outside, and both leave the
    /// directory nobody's.
    Released(Pid),
    /// It is still working inside it, signalled or not.
    Holding(Holder),
}

/// Stop them, and answer what became of each.
///
/// `SIGTERM` first and `SIGKILL` only after the grace, because the daemon this is
/// about has state of its own to put down. A caller decides what a survivor means;
/// what this promises is that everything it does not answer [`Outcome::Holding`] for
/// has stopped holding the directory. A holder that had already gone when its turn
/// came is in neither answer: nothing here did anything to it.
pub fn stop(holders: &[Holder], run_root: &Path) -> Vec<Outcome> {
    let mut left: Vec<Holder> = holders.to_vec();
    let mut signalled: Vec<Pid> = Vec::new();
    for signal in [Signal::Terminate, Signal::Kill] {
        // Asked again rather than assumed: a process that has already gone, or whose
        // pid has been taken over by something working elsewhere, is not this run
        // root's to signal.
        // llmlint: ignore-block[changed_behavior_has_e2e] this *re*-ask before a signal
        // is unbuildable as a journey: it is about a process exiting inside the window
        // between being found and being signalled, which nothing outside that process
        // can time. The same question *after* each signal is what every daemon journey
        // observes the process gone by, so what no journey reaches is the window and
        // never the answer.
        left.retain(|holder| still_holding(holder, run_root));
        // llmlint: ignore-end[changed_behavior_has_e2e]
        for holder in &left {
            signal_to(holder.pid, signal);
            if !signalled.contains(&holder.pid) {
                signalled.push(holder.pid);
            }
        }
        let deadline = Instant::now() + GRACE;
        while !left.is_empty() && Instant::now() < deadline {
            std::thread::sleep(POLL);
            left.retain(|holder| still_holding(holder, run_root));
        }
        if left.is_empty() {
            break;
        }
    }
    let mut outcomes: Vec<Outcome> = signalled
        .into_iter()
        .filter(|pid| !left.iter().any(|holder| holder.pid == *pid))
        .map(Outcome::Released)
        .collect();
    outcomes.extend(left.into_iter().map(Outcome::Holding));
    outcomes
}

/// Whether this pid is still the process that was found working inside the run root.
///
/// One question rather than two: a pid nothing can read a working directory for has
/// exited (or become a zombie, which holds no file open), and one whose working
/// directory has moved out of the run root is no longer holding it — either way
/// there is nothing here left to stop.
fn still_holding(holder: &Holder, run_root: &Path) -> bool {
    working_dir(holder.pid).is_some_and(|cwd| cwd.starts_with(comparable(run_root)))
}

/// This process and everything it descends from.
///
/// Walked rather than assumed: a sweep run from a shell whose own working directory
/// is inside a workspace would otherwise stop the operator's shell, which is not a
/// daemon and is not this verb's to end. A chain that repeats a pid or runs longer
/// than any real one stops where it is — an answer this could not finish is one that
/// protects fewer processes, never more.
fn ancestry() -> Vec<u32> {
    let mut chain = vec![std::process::id()];
    // llmlint: ignore-block[changed_behavior_has_e2e] the two stopping conditions —
    // sixty-four generations, and a chain that comes back to a pid it already named —
    // are unbuildable as journeys: no host answers a `ppid` cycle, and a process tree
    // that deep is a fixture standing in for the kernel. Both stop the walk where it
    // is, which is the answer that protects *fewer* processes: what they bound is this
    // loop, never who may be signalled.
    while chain.len() < 64 {
        let Some(parent) = chain.last().copied().and_then(parent_of) else {
            break;
        };
        if parent == 0 || chain.contains(&parent) {
            break;
        }
        chain.push(parent);
    }
    // llmlint: ignore-end[changed_behavior_has_e2e]
    chain
}

#[cfg(target_os = "linux")]
fn live_pids() -> Vec<u32> {
    // llmlint: ignore-block[changed_behavior_has_e2e] unbuildable as a journey: a
    // Linux host whose `/proc` cannot be listed is one no interface this crate exposes
    // can make. What it answers is what every host with no process listing at all
    // answers — nothing is named, so nothing is signalled and the removal goes ahead,
    // exactly as the module's note says of Windows.
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    // llmlint: ignore-end[changed_behavior_has_e2e]
    entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_string_lossy().parse::<u32>().ok())
        .collect()
}

#[cfg(target_os = "linux")]
fn working_dir(pid: Pid) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{}/cwd", pid.0)).ok()
}

#[cfg(target_os = "linux")]
fn parent_of(pid: u32) -> Option<u32> {
    stat_fields(pid)?.get(PARENT_FIELD)?.parse().ok()
}

/// The fields of `/proc/<pid>/stat` that follow the command name.
///
/// The command name is parenthesized and may itself contain spaces or `)`, so the
/// fields after it are counted from the final closing parenthesis — as
/// `workspace::process_started` counts the same file's.
#[cfg(target_os = "linux")]
fn stat_fields(pid: u32) -> Option<Vec<String>> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    Some(
        stat.rsplit_once(')')?
            .1
            .split_whitespace()
            .map(str::to_owned)
            .collect(),
    )
}

/// What `proc(5)` states about the file above: where the three fields this module
/// reads sit after the command name, and which state letters mean what.
///
/// Named here and read below rather than spelled at each reading, so the two readers
/// cannot come to disagree about which number is the parent, and a table rather than a
/// match arm apiece, so this host's vocabulary and the other's read as the same shape.
// llmlint: ignore-block[contracts_have_one_source_or_a_drift_gate] `proc(5)` is the
// only statement of either — the kernel ships no header for them and `libc` declares
// no constant — so this is where a Rust program spells them or it does not read the
// file at all, unlike the macOS values below, which are libc's own `<sys/proc.h>`
// constants and are taken from there rather than restated. What a second source would
// protect against is also not what either of these can do: `/proc/<pid>/stat` is an
// append-only ABI that has added fields since 2.6 and moved none, and a letter this
// table does not name is answered *unanswered* rather than given a word — so a
// vocabulary that grows costs an answer here and can never produce a wrong one, which
// is the same answer this module gives on a host it cannot ask at all.
#[cfg(target_os = "linux")]
const STATE_FIELD: usize = 0;

#[cfg(target_os = "linux")]
const PARENT_FIELD: usize = 1;

#[cfg(target_os = "linux")]
const STARTED_FIELD: usize = 19;

#[cfg(target_os = "linux")]
const STATES: [(&str, State); 5] = [
    ("R", State::Running),
    ("S", State::Sleeping),
    ("D", State::WaitingOnTheHost),
    ("T", State::Stopped),
    ("t", State::StoppedByATracer),
];
// llmlint: ignore-end[contracts_have_one_source_or_a_drift_gate]

#[cfg(target_os = "linux")]
fn vitals(pid: Pid) -> Vitals {
    let Some(fields) = u32::try_from(pid.0).ok().and_then(stat_fields) else {
        return Vitals::default();
    };
    Vitals {
        parent: fields
            .get(PARENT_FIELD)
            .and_then(|parent| parent.parse().ok())
            .and_then(ParentPid::new),
        state: fields.get(STATE_FIELD).and_then(|state| {
            STATES
                .iter()
                .find(|(letter, _)| *letter == state.as_str())
                .map(|(_, named)| *named)
        }),
        running_for: fields
            .get(STARTED_FIELD)
            .and_then(|ticks| ticks.parse().ok())
            .and_then(running_since_boot),
    }
}

/// How long a process this host dated in clock ticks since boot has been running.
///
/// Two answers asked of the host separately — how fast it counts, and how long it has
/// been up — and a duration measured against either of them missing would be a
/// number with nothing behind it, so it is unanswered instead. Whole seconds of
/// uptime, because the fraction `/proc/uptime` carries is finer than anything this is
/// rendered at and parsing it is one more way the read can fail. A start this host
/// dates in the future is unanswered too, rather than a process that began now.
#[cfg(target_os = "linux")]
fn running_since_boot(start_ticks: u64) -> Option<Duration> {
    // SAFETY: `sysconf` reads one of this host's own constants and borrows nothing.
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    let hz = u64::try_from(hz).ok().filter(|hz| *hz > 0)?;
    let uptime = std::fs::read_to_string("/proc/uptime").ok()?;
    let uptime: u64 = uptime
        .split_whitespace()
        .next()?
        .split('.')
        .next()?
        .parse()
        .ok()?;
    Duration::from_secs(uptime).checked_sub(Duration::from_secs(start_ticks / hz))
}

/// Every process id this host is running right now.
///
/// The answer's *length* is deliberately not taken from what the call returns.
/// `proc_listallpids` reports a figure both readings of which are in circulation —
/// a count of pids, and the bytes those pids fill — and the two differ by four, so
/// taking the wrong one either misses three processes in four or reads past what was
/// filled. Neither is a question this crate needs to settle: the buffer is sized from
/// the larger reading, is zeroed before the call, and is read to its end. A slot the
/// kernel did not fill holds `0`, which is not a pid any signal may name and which
/// [`Pid`] refuses.
// llmlint: ignore-block[changed_behavior_has_e2e] every refusal these answers can meet
// — a listing the kernel would not size, a size no `c_int` can hold, a call that
// failed, a short read — is a question this host declined, and each answers by naming
// one process fewer. None is buildable as a journey: they are the kernel refusing, not
// an input any interface here takes. What they *do* is covered, and by the same
// journeys the Linux answers are: no daemon journey in `tests/e2e/sweep.rs` is gated by
// platform, and CI's `cross` job runs that suite on macOS. The one thing here that is
// not the kernel — what the three fields an entry carries say about a holder — is
// separated out into `macos_vitals` and driven from recorded fields by
// `a_macos_holder_is_named_...` below, on whatever host runs the suite.
#[cfg(target_os = "macos")]
fn live_pids() -> Vec<u32> {
    use std::ffi::c_int;

    // SAFETY: a null buffer with a zero size is how this call is asked for the size
    // it would fill, and it borrows nothing.
    let needed = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    let Ok(needed) = usize::try_from(needed) else {
        return Vec::new();
    };
    // One slot per pid under the larger reading, and sixty-four more for the
    // processes started between the two calls: what does not fit is silently left out
    // by the kernel, and a pid left out is one this crate does not stop.
    let room = needed + 64;
    let mut buffer = vec![0 as c_int; room];
    let Ok(size) = c_int::try_from(room * std::mem::size_of::<c_int>()) else {
        return Vec::new();
    };
    // SAFETY: `buffer` is writable for exactly `size` bytes and outlives the call,
    // which borrows it for its duration alone.
    let filled = unsafe { libc::proc_listallpids(buffer.as_mut_ptr().cast(), size) };
    if filled <= 0 {
        return Vec::new();
    }
    buffer
        .into_iter()
        .filter_map(|pid| u32::try_from(pid).ok())
        .collect()
}

#[cfg(target_os = "macos")]
fn working_dir(pid: Pid) -> Option<PathBuf> {
    use std::ffi::c_int;
    use std::os::unix::ffi::OsStringExt;

    let pid: c_int = pid.0;
    let size = c_int::try_from(std::mem::size_of::<libc::proc_vnodepathinfo>()).ok()?;
    let mut info = std::mem::MaybeUninit::<libc::proc_vnodepathinfo>::zeroed();
    // SAFETY: `info` is writable for exactly `size` bytes and is borrowed for the
    // duration of this call alone; a short read is refused below rather than read.
    let read = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if read != size {
        return None;
    }
    // SAFETY: the call above filled every byte of it, which is what the length it
    // answered says.
    let info = unsafe { info.assume_init() };
    // The path is declared as an array of arrays so that libc can name a length its
    // oldest supported compiler could, and it is one NUL-terminated string.
    let path: Vec<u8> = info
        .pvi_cdir
        .vip_path
        .iter()
        .flatten()
        .map(|byte| *byte as u8)
        .take_while(|byte| *byte != 0)
        .collect();
    match path.is_empty() {
        true => None,
        false => Some(PathBuf::from(std::ffi::OsString::from_vec(path))),
    }
}

#[cfg(target_os = "macos")]
fn parent_of(pid: u32) -> Option<u32> {
    Some(bsd_info(pid)?.pbi_ppid)
}

/// What this host says about one process, in the one call that answers all of it.
#[cfg(target_os = "macos")]
fn bsd_info(pid: u32) -> Option<libc::proc_bsdinfo> {
    use std::ffi::c_int;

    let pid = c_int::try_from(pid).ok().filter(|pid| *pid > 0)?;
    let size = c_int::try_from(std::mem::size_of::<libc::proc_bsdinfo>()).ok()?;
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    // SAFETY: as above — writable for exactly `size` bytes, borrowed for the call.
    let read = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if read != size {
        return None;
    }
    // SAFETY: the call above filled every byte of it.
    Some(unsafe { info.assume_init() })
}

/// The `p_stat` values `<sys/proc.h>` names, as [`State`] spells them.
///
/// What is stated here is which of them a holder can be in, and `SZOMB` is left out for
/// the reason `Z` is above. The numbers are recorded rather than read from `libc::SIDL`
/// and its three neighbours, because those declarations exist only on macOS and this
/// table is compiled — and driven — on hosts that are not one: what a Mac's refusal
/// says about a holder is then answerable by whatever host runs the suite, rather than
/// only by the one job that has a Mac. `the_recorded_macos_state_values_are_this_hosts_own`
/// is the drift gate, and it asks the question where libc's own declarations are the
/// authority.
///
/// `pbi_status` is the *process's* status and not a thread's, and it answers more
/// coarsely than Linux's letter does: a `sleep` waiting out its argument on the
/// `cross` job read `SRUN`, where `/proc/[pid]/stat` calls the same process `S`. Both
/// are the host's own answer to "what is this doing", which is the question a reader
/// of the refusal is asking, so neither is corrected towards the other — a state this
/// crate synthesised would be exactly the plausible-looking value [`Vitals`] exists to
/// keep out.
#[cfg(any(target_os = "macos", test))]
const MACOS_STATES: [(u32, State); 4] = [
    (1, State::Starting),
    (2, State::Running),
    (3, State::Sleeping),
    (4, State::Stopped),
];

#[cfg(target_os = "macos")]
fn vitals(pid: Pid) -> Vitals {
    let Some(info) = u32::try_from(pid.0).ok().and_then(bsd_info) else {
        return Vitals::default();
    };
    macos_vitals(info.pbi_ppid, info.pbi_status, info.pbi_start_tvsec)
}

/// What a macOS process table entry's three fields say about a holder.
///
/// Apart from the call that fills them, because the entry is three numbers and what
/// this crate does with them is the part an operator reads: which status word is which
/// state, that a parent of `0` is a parent nobody answered, and that a start this host
/// dates in the future is unanswered. Filling them needs a Mac; reading them does not,
/// and reading them is where an orphan either is or is not distinguishable from a live
/// dispatch — so it is proven from recorded fields on every host the suite runs on
/// rather than on the one that has the process table this shape came from.
#[cfg(any(target_os = "macos", test))]
fn macos_vitals(parent: u32, status: u32, started: u64) -> Vitals {
    Vitals {
        parent: ParentPid::new(parent),
        state: MACOS_STATES
            .iter()
            .find(|(value, _)| *value == status)
            .map(|(_, named)| *named),
        running_for: running_since_epoch(started),
    }
}

/// How long a process this host dated from the epoch has been running.
///
/// A start later than now is unanswered rather than nothing-at-all: a clock that has
/// been set backwards since the process began is the ordinary way that happens, and
/// "running for 0 second(s)" would name a process that had just started.
#[cfg(any(target_os = "macos", windows, test))]
fn running_since_epoch(started: u64) -> Option<Duration> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .checked_sub(Duration::from_secs(started))
}

// llmlint: ignore-end[changed_behavior_has_e2e]

/// Signal one process, and only ever one — which is what [`Pid`] guarantees.
#[cfg(unix)]
fn signal_to(pid: Pid, signal: Signal) {
    let signal = match signal {
        Signal::Terminate => libc::SIGTERM,
        Signal::Kill => libc::SIGKILL,
    };
    // SAFETY: `kill` with a pid above `1` signals that one process and borrows
    // nothing. A refusal — a process this user may not signal, or one that has
    // already gone — is answered by the caller asking again whether it still holds
    // the run root.
    unsafe {
        libc::kill(pid.0, signal);
    }
}

/// Every process this host is running right now, each beside the parent it names.
///
/// One snapshot of the process table, which is the one way Windows lists processes.
/// The parent it names is the pid that created the process *as it was then*: Windows
/// neither reparents an orphan nor keeps a pid from being reused, so a parent read
/// here is a number to be checked before it is believed — which [`parent_of`] does.
#[cfg(windows)]
fn process_table() -> Vec<(u32, u32)> {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    // SAFETY: a snapshot of every process on the system, borrowing nothing; the handle
    // is owned and closed by `Owned`.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    // llmlint: ignore-block[changed_behavior_has_e2e] a process table Windows would not
    // snapshot is the kernel refusing, not an input any interface here takes. It answers
    // what a Linux `/proc` that cannot be listed answers: nothing is named.
    if snapshot == INVALID_HANDLE_VALUE {
        return Vec::new();
    }
    // llmlint: ignore-end[changed_behavior_has_e2e]
    let snapshot = windows::Owned(snapshot);
    // SAFETY: zeroed is a valid value of this plain-integer structure, and `dwSize` is
    // set to its size as the walk requires.
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    let mut table = Vec::new();
    // SAFETY: the live snapshot, and an entry sized for it.
    let mut more = unsafe { Process32FirstW(snapshot.0, &raw mut entry) } != 0;
    while more {
        table.push((entry.th32ProcessID, entry.th32ParentProcessID));
        // SAFETY: as above.
        more = unsafe { Process32NextW(snapshot.0, &raw mut entry) } != 0;
    }
    table
}

#[cfg(windows)]
fn live_pids() -> Vec<u32> {
    process_table().into_iter().map(|(pid, _)| pid).collect()
}

/// Where one process is working, read out of its own memory.
///
/// Windows offers no call that answers this, and what every tool that does answer it
/// reads is the process's own parameters block: its `CurrentDirectory` is the
/// directory the process resolves relative paths against, which is exactly what
/// `/proc/<pid>/cwd` and macOS's `pvi_cdir` are. A process this user may not open for
/// reading is not answered — the same answer Linux gives about a process it may not
/// ask about — and neither is one that exits while it is read.
///
/// The answer is spelled the way [`comparable`] spells a run root, because the block
/// holds the spelling the process was handed — a short `RUNNER~1` name, a trailing
/// separator, any case — and a holder must not go unnamed for being spelled differently
/// from the record that names its run root.
#[cfg(windows)]
fn working_dir(pid: Pid) -> Option<PathBuf> {
    let raw = windows::current_directory(pid.number())?;
    Some(comparable(&raw))
}

/// The process that started this one, where that process is still the one that did.
///
/// A parent pid Windows reports may since have been reused by an unrelated process, so
/// it is believed only for a process that was created no later than its child. One
/// whose creation either process will not answer is not believed: [`ancestry`] then
/// stops where it is, which protects fewer processes, never more, and a refusal reads
/// the parent as unanswered rather than naming somebody else.
#[cfg(windows)]
fn parent_of(pid: u32) -> Option<u32> {
    let (_, parent) = process_table()
        .into_iter()
        .find(|(listed, _)| *listed == pid)?;
    // llmlint: ignore-block[changed_behavior_has_e2e] the two refusals — a parent pid
    // reused by a process created after its child, and a creation time a process will
    // not answer — need a parent that exited and a pid Windows then handed to somebody
    // else, or a process this user may not query, neither of which a journey can
    // arrange on a hosted runner without racing the kernel's pid allocator. Each stops
    // the walk or reads the parent as unanswered, the side that protects fewer
    // processes; the accepted path is driven by the sealed occupancy journey, which
    // holds the refusal to name the journey's own pid as the holder's parent.
    let born = windows::created(pid)?;
    (windows::created(parent)? <= born).then_some(parent)
    // llmlint: ignore-end[changed_behavior_has_e2e]
}

/// Windows names a parent and a start, and no state this crate has a word for — its
/// processes are not in one, only their threads are — so the state is unanswered.
#[cfg(windows)]
fn vitals(pid: Pid) -> Vitals {
    Vitals {
        parent: parent_of(pid.number()).and_then(ParentPid::new),
        state: None,
        running_for: windows::created(pid.number())
            .and_then(windows::unix_seconds)
            .and_then(running_since_epoch),
    }
}

/// A run root as this host's process table spells a working directory.
///
/// Both sides of every comparison go through it on Windows, where one directory has
/// several spellings — the verbatim `\\?\` namespace `canonicalize` answers in, a
/// short 8.3 name, a case the filesystem does not distinguish — and `starts_with`
/// compares spellings. A path that cannot be resolved is compared as it stands.
///
/// The sealed occupancy journey starts its occupant in a directory spelled in another
/// case on Windows, so a holder whose spelling differs from the record's is the one it
/// proves is named.
#[cfg(windows)]
fn comparable(path: &Path) -> PathBuf {
    // llmlint: ignore-block[changed_behavior_has_e2e] the fallback is reached for a
    // path that no longer exists — a run root already removed — which no process can be
    // working inside on Windows, where a live working directory cannot be deleted; it
    // can only make a comparison find nobody, which is the answer such a root has.
    dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    // llmlint: ignore-end[changed_behavior_has_e2e]
}

/// Linux and macOS answer a working directory already resolved, which is the spelling a
/// run root is recorded in, so the comparison is the one it always was.
#[cfg(not(windows))]
fn comparable(path: &Path) -> PathBuf {
    path.to_path_buf()
}

/// What only Windows needs in order to read another process: owned handles, and the
/// layout of the memory a working directory is read out of.
#[cfg(windows)]
mod windows {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStringExt;
    use std::path::PathBuf;

    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_ACCESS_RIGHTS, PROCESS_QUERY_INFORMATION,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
    };

    /// A handle this module opened, closed exactly once.
    pub(super) struct Owned(pub(super) HANDLE);

    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: a handle this value owns, closed once.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    fn open(pid: u32, access: PROCESS_ACCESS_RIGHTS) -> Option<Owned> {
        // SAFETY: asks for a handle to a numeric pid and borrows nothing.
        let handle = unsafe { OpenProcess(access, 0, pid) };
        (!handle.is_null()).then_some(Owned(handle))
    }

    /// When the process was created, in Windows' own 100ns ticks since 1601.
    pub(super) fn created(pid: u32) -> Option<u64> {
        let process = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
        let mut created = FILETIME::default();
        let mut exited = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        // SAFETY: an open handle, and four writable values that outlive the call.
        let answered = unsafe {
            GetProcessTimes(
                process.0,
                &raw mut created,
                &raw mut exited,
                &raw mut kernel,
                &raw mut user,
            )
        } != 0;
        let ticks = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
        (answered && ticks > 0).then_some(ticks)
    }

    /// Windows' ticks as seconds since the Unix epoch, which is what the refusal's
    /// running time is measured from on every host. A moment before 1970 is not one a
    /// running process was created at, so it is unanswered.
    pub(super) fn unix_seconds(ticks: u64) -> Option<u64> {
        const TICKS_PER_SECOND: u64 = 10_000_000;
        const SECONDS_FROM_1601_TO_1970: u64 = 11_644_473_600;
        (ticks / TICKS_PER_SECOND).checked_sub(SECONDS_FROM_1601_TO_1970)
    }

    /// `PROCESS_BASIC_INFORMATION`, of which only the environment block's address is
    /// read. Spelled here rather than taken from `windows-sys`, whose declaration of it
    /// and of the block it points at needs a feature for nothing but this.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct BasicInformation {
        exit_status: i32,
        environment_block: usize,
        affinity_mask: usize,
        base_priority: i32,
        unique_process_id: usize,
        inherited_from_unique_process_id: usize,
    }

    /// The head of `RTL_USER_PROCESS_PARAMETERS`, up to and including the
    /// `CurrentDirectory.DosPath` string, at this build's own pointer width.
    ///
    /// Microsoft documents the structure only as reserved fields around
    /// `ImagePathName`, so the layout is the one every reader of another process's
    /// directory takes — `CurrentDirectory` at `0x38` on a 64-bit host and `0x24` on a
    /// 32-bit one — and what holds it to that is the arithmetic below, checked by the
    /// compiler, and the occupancy journey in `tests/e2e/sealed.rs`, which reads a real
    /// process's directory through it on the `cross` job's Windows runner.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct ParametersHead {
        maximum_length: u32,
        length: u32,
        flags: u32,
        debug_flags: u32,
        console_handle: usize,
        console_flags: u32,
        standard_input: usize,
        standard_output: usize,
        standard_error: usize,
        current_directory: Text<usize>,
    }

    const _: () = assert!(
        std::mem::offset_of!(ParametersHead, current_directory)
            == if cfg!(target_pointer_width = "64") {
                0x38
            } else {
                0x24
            }
    );

    /// A `UNICODE_STRING`: a length in bytes and where the UTF-16 is, at the pointer
    /// width of the process it was read out of.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Text<Pointer> {
        length: u16,
        maximum_length: u16,
        buffer: Pointer,
    }

    /// The environment block's `ProcessParameters` pointer sits after two bytes, a
    /// flag, a byte, two pointers and the loader's pointer — the fifth pointer-sized
    /// slot on either width.
    const PARAMETERS_IN_BLOCK: usize = 4 * std::mem::size_of::<usize>();

    /// The same two offsets in a 32-bit process, read by a 64-bit build.
    #[cfg(target_pointer_width = "64")]
    const PARAMETERS_IN_BLOCK_32: usize = 0x10;
    #[cfg(target_pointer_width = "64")]
    const DIRECTORY_IN_PARAMETERS_32: usize = 0x24;

    /// The longest path Windows can name, in UTF-16 units — a bound on what is read
    /// out of another process's memory on the strength of a length it wrote there.
    const LONGEST_PATH: usize = 32_767;

    /// Read one value of plain integers out of the process's memory, whole or not at all.
    fn read<T: Copy>(process: &Owned, at: usize) -> Option<T> {
        use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;

        let mut value = std::mem::MaybeUninit::<T>::zeroed();
        let mut read = 0usize;
        // SAFETY: `value` is writable for exactly `size_of::<T>()` bytes and outlives
        // the call; the address is the other process's and is only ever read there.
        let answered = unsafe {
            ReadProcessMemory(
                process.0,
                at as *const c_void,
                value.as_mut_ptr().cast(),
                std::mem::size_of::<T>(),
                &raw mut read,
            )
        } != 0;
        // SAFETY: every `T` read here is made of integers alone, and the call above
        // filled every byte of it — which is what the length it answered says.
        (answered && read == std::mem::size_of::<T>()).then(|| unsafe { value.assume_init() })
    }

    /// The UTF-16 a `UNICODE_STRING` names, as a path.
    fn text(process: &Owned, length: u16, at: usize) -> Option<PathBuf> {
        // A length is a count of bytes of UTF-16, so an odd one is not a string this
        // process wrote; it is unanswered rather than read short.
        // llmlint: ignore-block[changed_behavior_has_e2e] every refusal here is a
        // malformed block in another process's memory, which no process this suite can
        // start writes and no interface here takes; each answers as a process that
        // would not be read, which is the answer a journey does drive for a process
        // this user may not open.
        if !length.is_multiple_of(2) {
            return None;
        }
        let units = usize::from(length) / 2;
        if units == 0 || units > LONGEST_PATH || at == 0 {
            return None;
        }
        // llmlint: ignore-end[changed_behavior_has_e2e]
        let mut buffer = vec![0u16; units];
        let mut read = 0usize;
        // SAFETY: `buffer` is writable for exactly `units * 2` bytes and outlives the
        // call; a short read is refused below rather than read.
        let answered = unsafe {
            windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory(
                process.0,
                at as *const c_void,
                buffer.as_mut_ptr().cast(),
                units * 2,
                &raw mut read,
            )
        } != 0;
        (answered && read == units * 2)
            .then(|| PathBuf::from(std::ffi::OsString::from_wide(&buffer)))
    }

    /// Ask the process for one class of its information, sized as `T`.
    fn query<T: Copy>(process: &Owned, class: i32) -> Option<T> {
        use windows_sys::Wdk::System::Threading::NtQueryInformationProcess;

        let size = u32::try_from(std::mem::size_of::<T>()).ok()?;
        let mut value = std::mem::MaybeUninit::<T>::zeroed();
        let mut written = 0u32;
        // SAFETY: `value` is writable for exactly `size` bytes and outlives the call.
        let status = unsafe {
            NtQueryInformationProcess(
                process.0,
                class,
                value.as_mut_ptr().cast(),
                size,
                &raw mut written,
            )
        };
        // SAFETY: an `NTSTATUS` of zero or above is success, and the call filled the
        // whole of the integers-only `T` it was handed — the length it wrote says so.
        (status >= 0 && written == size).then(|| unsafe { value.assume_init() })
    }

    /// The directory a process is working in, as it holds it.
    pub(super) fn current_directory(pid: u32) -> Option<PathBuf> {
        use windows_sys::Wdk::System::Threading::ProcessBasicInformation;

        let process = open(pid, PROCESS_QUERY_INFORMATION | PROCESS_VM_READ)?;
        #[cfg(target_pointer_width = "64")]
        if let Some(block) = wow64_block(&process) {
            let parameters: u32 = read(&process, block + PARAMETERS_IN_BLOCK_32)?;
            let directory: Text<u32> = read(
                &process,
                usize::try_from(parameters).ok()? + DIRECTORY_IN_PARAMETERS_32,
            )?;
            return text(
                &process,
                directory.length,
                usize::try_from(directory.buffer).ok()?,
            );
        }
        let basic: BasicInformation = query(&process, ProcessBasicInformation)?;
        let parameters: usize = read(&process, basic.environment_block + PARAMETERS_IN_BLOCK)?;
        let head: ParametersHead = read(&process, parameters)?;
        text(
            &process,
            head.current_directory.length,
            head.current_directory.buffer,
        )
    }

    /// Where a 32-bit process keeps its own environment block, if this is one.
    ///
    /// A 32-bit process on a 64-bit host keeps the directory it works in in its own
    /// 32-bit block, and the native block beside it is not kept current — so reading the
    /// native one would name the directory it started in.
    // llmlint: ignore-block[changed_behavior_has_e2e] a 32-bit process is not one this
    // suite can start on the hosted runner without shipping a 32-bit toolchain to build
    // it, which would cost more than the reading it proves; the layout is held by the
    // compile-time offsets above and is the same arithmetic as the native read a
    // journey does drive.
    #[cfg(target_pointer_width = "64")]
    fn wow64_block(process: &Owned) -> Option<usize> {
        use windows_sys::Wdk::System::Threading::ProcessWow64Information;

        query::<usize>(process, ProcessWow64Information).filter(|block| *block != 0)
    }
    // llmlint: ignore-end[changed_behavior_has_e2e]
}

/// What this crate answers on a host it has no supported way to ask: nothing, and it
/// signals nothing. Claiming a process holds a run root, or ending one, on the
/// strength of a question this host never answered is the one thing worse than
/// leaving the directory where it is.
// llmlint: ignore-block[changed_behavior_has_e2e] no released target compiles these:
// Linux and macOS read their process tables above and Windows reads its own, so they
// are what a build for any other host answers, and no host this suite runs on can
// reach them.
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn live_pids() -> Vec<u32> {
    Vec::new()
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn working_dir(_pid: Pid) -> Option<PathBuf> {
    None
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn parent_of(_pid: u32) -> Option<u32> {
    None
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn vitals(_pid: Pid) -> Vitals {
    Vitals::default()
}
// llmlint: ignore-end[changed_behavior_has_e2e]

/// Windows offers no signal to send, and stopping a process this crate did not start
/// is the sweep's to answer there; until it does, a holder is reported rather than
/// ended, and its run root is retained rather than half-emptied.
// llmlint: ignore-block[changed_behavior_has_e2e] what a Windows sweep does with a
// holder it cannot signal is that it keeps the run root and names the holder, the same
// answer `stop` gives any holder that will not go; no Windows journey drives a sweep,
// because the sweep's fixtures hang off journeys that are Unix-only for reasons of
// their own.
#[cfg(not(unix))]
fn signal_to(_pid: Pid, _signal: Signal) {}
// llmlint: ignore-end[changed_behavior_has_e2e]

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use super::{macos_vitals, Holder, Pid, Vitals};

    /// The refusal's own words for one holder, which is what an operator reads.
    ///
    /// Held here rather than the three fields it was built from, for the same reason
    /// the journey holds the whole sentence: what failed the operator was a sentence
    /// that read like a live dispatch, and a field is not a sentence.
    fn named(vitals: Vitals) -> String {
        Holder {
            pid: Pid::new(4242).expect("a pid a signal may name"),
            cwd: std::path::PathBuf::from("/runs/one/worktree"),
            vitals,
        }
        .to_string()
    }

    /// A start this host would date that many seconds back, as macOS dates one.
    fn started(ago: Duration) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("a host whose clock is after the epoch")
            .checked_sub(ago)
            .expect("a host that has been up since the epoch")
            .as_secs()
    }

    /// A holder this host would answer nothing about beyond where it is working.
    ///
    /// Not reachable as a journey, which is why it is here: every host these run on
    /// answers a live process's parent, state and start, and a holder is by
    /// construction a process whose working directory one of them answered a moment
    /// ago. What it holds is the fallback — on a host that declines one of the three,
    /// as Windows declines a state, an absent parent must not
    /// read as `parent pid 0` and an absent start must not read as a process that
    /// began this second. Those are the two readings an operator would act on, and
    /// both are the opposite of what happened.
    #[test]
    fn a_holder_this_host_could_not_answer_for_reads_as_unanswered_rather_than_as_a_value() {
        assert_eq!(
            named(Vitals::default()),
            "pid 4242 in /runs/one/worktree, parent unanswered, state unanswered, running time \
             unanswered"
        );
    }

    /// The two cases a refusal has to tell apart, from a macOS process table entry.
    ///
    /// `proc_pidinfo(PROC_PIDTBSDINFO)` fills three fields this reads — `pbi_ppid`,
    /// `pbi_status` and `pbi_start_tvsec` — and every host but a Mac declines to fill
    /// them, which is why they are supplied here: the *filling* needs macOS and the
    /// reading does not, and the reading is the whole of what an operator is being
    /// given. The status values are `<sys/proc.h>`'s own, held to libc's below on the
    /// host that has them.
    ///
    /// An orphan is `SRUN` with `pbi_ppid` of `1` — the kernel reparents what is left
    /// of a dispatch to init — and has been running far longer than a dispatch that
    /// just started one. A live dispatch names a parent an operator can go and look at.
    /// Told apart in the sentence, which is what was missing.
    #[test]
    fn a_macos_holder_reads_as_an_orphan_or_as_a_live_dispatch_rather_than_as_either() {
        assert_eq!(
            named(macos_vitals(1, 2, started(Duration::from_secs(750)))),
            "pid 4242 in /runs/one/worktree, parent pid 1, state running, running for 12 \
             minute(s)",
        );
        assert_eq!(
            named(macos_vitals(90210, 3, started(Duration::from_secs(3900)))),
            "pid 4242 in /runs/one/worktree, parent pid 90210, state sleeping, running for 1 \
             hour(s) 5 minute(s)",
        );
        assert_eq!(
            named(macos_vitals(90210, 1, started(Duration::from_secs(3600)))),
            "pid 4242 in /runs/one/worktree, parent pid 90210, state starting, running for 1 \
             hour(s)",
        );
    }

    /// What that host declines to answer, answered as declined.
    ///
    /// Three declinations in one entry, because they are one property: a `pbi_ppid` of
    /// `0` names no process an operator could go and look at; `SZOMB` is a value this
    /// table deliberately does not name, standing for every value macOS may add to a
    /// vocabulary this crate does not follow; and a start this host dates in the future
    /// is what a clock set backwards since the process began leaves behind. Each must
    /// read as unanswered — `parent pid 0`, a synthesised state, or "running for 0
    /// second(s)" are the three plausible-looking values an operator would act on.
    #[test]
    fn a_macos_field_this_host_declines_reads_as_unanswered_rather_than_as_a_value() {
        let ahead = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("a host whose clock is after the epoch")
            + Duration::from_secs(3600);
        assert_eq!(
            named(macos_vitals(0, 5, ahead.as_secs())),
            "pid 4242 in /runs/one/worktree, parent unanswered, state unanswered, running time \
             unanswered",
        );
    }

    /// The recorded status values are still this host's own.
    ///
    /// The one question about that table a host without `<sys/proc.h>` cannot ask, so
    /// it is asked where libc's declarations are the authority — the `cross` job's
    /// macOS runner. `SZOMB` is held *out* by the same gate: a zombie holds no working
    /// directory, so it is not a state a holder is ever found in, and naming it would
    /// be this crate reporting a process that has already gone as one still working.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_recorded_macos_state_values_are_this_hosts_own() {
        assert_eq!(
            super::MACOS_STATES.map(|(value, _)| value),
            [libc::SIDL, libc::SRUN, libc::SSLEEP, libc::SSTOP],
        );
        assert!(
            !super::MACOS_STATES
                .iter()
                .any(|(value, _)| *value == libc::SZOMB),
            "a zombie holds no working directory, so it is no state a holder is found in",
        );
    }
}
