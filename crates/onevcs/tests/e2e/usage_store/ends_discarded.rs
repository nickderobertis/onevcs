//! Loaded into a journey's `onevcs` before its `main`: the process ignores its children's
//! ends, so the system discards them and waiting for one answers that there is no child.
//!
//! It is set from inside because no launcher can set it on every system: a process started
//! with `SIGCHLD` ignored keeps discarding on Linux, and macOS forgets it at the `exec`.
//!
//! It takes itself out of the environment, so no program that process starts loads it too.
//! macOS's own `sh` is built for another architecture than this is and ends at loading it,
//! before the stand-in `gh` it was to run has written a request down.
//!
//! Compiled by `rustc` at journey time (`host.rs`), never by cargo, and `std` only for that
//! reason.

#[cfg(target_os = "linux")]
const SIGCHLD: i32 = 17;
#[cfg(not(target_os = "linux"))]
const SIGCHLD: i32 = 20;
const SIG_IGN: usize = 1;

/// What names this library to each system's loader, as `Desk::with_ends_discarded` sets it.
#[cfg(target_vendor = "apple")]
const LOADED_BY: &std::ffi::CStr = c"DYLD_INSERT_LIBRARIES";
#[cfg(not(target_vendor = "apple"))]
const LOADED_BY: &std::ffi::CStr = c"LD_PRELOAD";

extern "C" {
    fn signal(number: i32, handler: usize) -> usize;
    fn unsetenv(name: *const std::ffi::c_char) -> i32;
}

extern "C" fn discard() {
    // SAFETY: the C library's own `signal`, given a signal and a disposition it defines.
    unsafe { signal(SIGCHLD, SIG_IGN) };
    // SAFETY: the C library's own `unsetenv`, given a terminated name, before `main` has
    // started any thread that could be reading the environment.
    unsafe { unsetenv(LOADED_BY.as_ptr()) };
}

/// Where each system's loader looks for what to run as it loads a library.
#[used]
#[cfg_attr(target_vendor = "apple", link_section = "__DATA,__mod_init_func")]
#[cfg_attr(not(target_vendor = "apple"), link_section = ".init_array")]
static AT_LOAD: extern "C" fn() = discard;
