//! The processes around a recorded `gh`: who asked for it, and what reaches it.

use std::process::{Child, Command, ExitStatus};

/// This process's parent.
#[cfg(unix)]
pub(super) fn parent() -> Option<u32> {
    Some(std::os::unix::process::parent_id())
}

/// Whether process `pid` started this one. The shim's shell becomes this process, so nothing
/// stands between them.
#[cfg(unix)]
pub(super) fn is_started_by(pid: u32) -> bool {
    parent() == Some(pid)
}

/// The file name of the executable process `pid` runs.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub(super) fn name_of(pid: u32) -> Option<String> {
    let path = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    super::requests::executable_name(&path)
}

#[cfg(target_os = "macos")]
pub(super) fn name_of(pid: u32) -> Option<String> {
    use std::os::unix::ffi::OsStrExt;

    let pid = i32::try_from(pid).ok()?;
    let mut path = vec![0_u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let room = u32::try_from(path.len()).ok()?;
    // SAFETY: `path` is writable for the `room` bytes named, and the call writes no more.
    let written = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), room) };
    let path = path.get(..usize::try_from(written).ok().filter(|it| *it > 0)?)?;
    super::requests::executable_name(std::path::Path::new(std::ffi::OsStr::from_bytes(path)))
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    windows
)))]
pub(super) fn name_of(_pid: u32) -> Option<String> {
    None
}

/// Every process of this host as `(pid, parent, executable file name)`.
#[cfg(windows)]
fn processes() -> Vec<(u32, u32, String)> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let mut found = Vec::new();
    // SAFETY: the snapshot is a fresh handle closed below and used nowhere else, and `entry`
    // is a writable entry whose `dwSize` says its size, as both calls require.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return found;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry);
        while more != 0 {
            let name = entry.szExeFile.split(|unit| *unit == 0).next();
            found.push((
                entry.th32ProcessID,
                entry.th32ParentProcessID,
                String::from_utf16_lossy(name.unwrap_or_default()),
            ));
            more = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
    }
    found
}

/// Who started process `pid`.
#[cfg(windows)]
fn parent_of(pid: u32) -> Option<u32> {
    processes()
        .into_iter()
        .find(|(of, _, _)| *of == pid)
        .map(|(_, parent, _)| parent)
}

/// This process's parent: the `cmd.exe` running `gh.cmd`, where that is what was asked for.
#[cfg(windows)]
pub(super) fn parent() -> Option<u32> {
    parent_of(std::process::id())
}

/// Whether process `pid` started this one, itself or by the `cmd.exe` that runs `gh.cmd`.
#[cfg(windows)]
pub(super) fn is_started_by(pid: u32) -> bool {
    let parent = parent();
    parent == Some(pid) || parent.and_then(parent_of) == Some(pid)
}

#[cfg(windows)]
pub(super) fn name_of(pid: u32) -> Option<String> {
    processes()
        .into_iter()
        .find(|(of, _, _)| *of == pid)
        .map(|(_, _, name)| name)
}

/// Starts `command` so that a signal sent to this process reaches it, as one sent to `gh`
/// would have: whoever stops this process means to stop `gh`.
pub(super) fn start(command: &mut Command) -> std::io::Result<Passed> {
    #[cfg(unix)]
    let forwarding = signals::Forwarding::begin();
    #[cfg(target_os = "linux")]
    signals::end_with_this_thread(command);
    let child = command.spawn()?;
    #[cfg(unix)]
    forwarding.to(&child);
    Ok(Passed {
        child,
        #[cfg(unix)]
        _forwarding: forwarding,
    })
}

/// A process started in this one's place.
#[derive(Debug)]
pub(super) struct Passed {
    pub child: Child,
    #[cfg(unix)]
    _forwarding: signals::Forwarding,
}

impl Passed {
    pub fn wait(mut self) -> std::io::Result<ExitStatus> {
        self.child.wait()
    }
}

#[cfg(unix)]
mod signals {
    use std::process::Child;
    use std::sync::atomic::{AtomicI32, Ordering};

    use libc::{c_int, c_void, sigaction, siginfo_t};

    const FORWARDED: [c_int; 4] = [libc::SIGTERM, libc::SIGHUP, libc::SIGINT, libc::SIGQUIT];

    /// The process signals are handed to, or 0.
    static CHILD: AtomicI32 = AtomicI32::new(0);

    extern "C" fn forward(signal: c_int, info: *mut siginfo_t, _: *mut c_void) {
        // SAFETY: the kernel hands a handler installed with `SA_SIGINFO` a valid `info`, and
        // `kill` and `_exit` are both safe to call in one.
        unsafe {
            // One a terminal sent went to every process at it, `gh` among them.
            #[cfg(target_os = "linux")]
            if (*info).si_code == libc::SI_KERNEL {
                return;
            }
            #[cfg(not(target_os = "linux"))]
            let _ = info;
            match CHILD.load(Ordering::SeqCst) {
                0 => libc::_exit(128 + signal),
                child => {
                    libc::kill(child, signal);
                }
            }
        }
    }

    /// Signals to this process go to another for as long as this is held.
    pub struct Forwarding {
        before: Vec<(c_int, sigaction)>,
    }

    impl std::fmt::Debug for Forwarding {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("Forwarding").finish_non_exhaustive()
        }
    }

    impl Forwarding {
        pub fn begin() -> Self {
            let mut before = Vec::new();
            for signal in FORWARDED {
                // SAFETY: both are plain structures `sigaction` fills or reads, zeroed is a
                // valid value of each, and the handler has the signature `SA_SIGINFO` names.
                unsafe {
                    let mut now: sigaction = std::mem::zeroed();
                    libc::sigaction(signal, std::ptr::null(), &mut now);
                    // One a caller ignores, as `nohup` does, `gh` is to ignore too.
                    if now.sa_sigaction == libc::SIG_IGN {
                        continue;
                    }
                    let mut ours: sigaction = std::mem::zeroed();
                    let handler: extern "C" fn(c_int, *mut siginfo_t, *mut c_void) = forward;
                    ours.sa_sigaction = handler as libc::sighandler_t;
                    ours.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
                    libc::sigemptyset(&mut ours.sa_mask);
                    libc::sigaction(signal, &ours, std::ptr::null_mut());
                    before.push((signal, now));
                }
            }
            Self { before }
        }

        pub fn to(&self, child: &Child) {
            CHILD.store(child.id().cast_signed(), Ordering::SeqCst);
        }
    }

    impl Drop for Forwarding {
        fn drop(&mut self) {
            for (signal, before) in &self.before {
                // SAFETY: `before` is what `sigaction` answered for this signal.
                unsafe { libc::sigaction(*signal, before, std::ptr::null_mut()) };
            }
            CHILD.store(0, Ordering::SeqCst);
        }
    }

    /// Has the kernel end `command` where this process is ended by a signal nothing can
    /// forward.
    #[cfg(target_os = "linux")]
    pub fn end_with_this_thread(command: &mut std::process::Command) {
        use std::os::unix::process::CommandExt;

        // SAFETY: `prctl` is a system call alone, which is all a forked child may make.
        unsafe {
            command.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
    }
}

/// Ends this process by `signal`, as `gh` was ended, so that whoever waits for it is told so.
#[cfg(unix)]
pub(crate) fn end_by(signal: i32) {
    // SAFETY: both are system calls naming this process and a signal that ended another.
    unsafe {
        libc::signal(signal, libc::SIG_DFL);
        libc::kill(libc::getpid(), signal);
    }
}
