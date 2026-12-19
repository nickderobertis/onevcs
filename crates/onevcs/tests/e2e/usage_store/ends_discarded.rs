//! Loaded into a journey's `onevcs` before its `main`: the process ignores its children's
//! ends, so the system discards them and waiting for one answers that there is no child.
//!
//! It is set from inside because no launcher can set it on every system: a process started
//! with `SIGCHLD` ignored keeps discarding on Linux, and macOS forgets it at the `exec`.
//!
//! Compiled by `rustc` at journey time (`host.rs`), never by cargo, and `std` only for that
//! reason.

#[cfg(target_os = "linux")]
const SIGCHLD: i32 = 17;
#[cfg(not(target_os = "linux"))]
const SIGCHLD: i32 = 20;
const SIG_IGN: usize = 1;

extern "C" {
    fn signal(number: i32, handler: usize) -> usize;
}

extern "C" fn discard() {
    // SAFETY: the C library's own `signal`, given a signal and a disposition it defines.
    unsafe { signal(SIGCHLD, SIG_IGN) };
}

/// Where each system's loader looks for what to run as it loads a library.
#[used]
#[cfg_attr(target_vendor = "apple", link_section = "__DATA,__mod_init_func")]
#[cfg_attr(not(target_vendor = "apple"), link_section = ".init_array")]
static AT_LOAD: extern "C" fn() = discard;
