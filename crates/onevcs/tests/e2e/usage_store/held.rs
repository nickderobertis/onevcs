//! Loaded into a journey's `onevcs`, and whatever it starts, to stop it at one system call:
//! about to make the one `HELD_AT` names (`rename`, `unlink` or `open`, and how the path ends), it
//! writes its id to `HELD_IN/reached` and goes on once `HELD_IN/go` is there. Only the first
//! process to get there is stopped, so that one that should never have got there shows in what
//! it did rather than in a journey that waits for it. Each rename is also written down in
//! `HELD_IN/renamed`.
//!
//! One nobody lets go is ended after `HELD_FOR` seconds, or as soon as `HELD_IN` is gone with
//! the journey that made it, so that a journey that fails leaves no process behind.
//!
//! Only a process stopped there shows what another meets between two of its steps, and
//! nothing the program itself offers can stop it.
//!
//! Compiled by `rustc` at journey time (`compaction.rs`), never by cargo, and `std` only for
//! that reason.

use std::ffi::{c_char, c_int, c_void, CStr};
use std::io::Write;
use std::path::Path;

const RTLD_NEXT: *mut c_void = -1_isize as *mut c_void;

extern "C" {
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

fn about_to(call: &str, path: *const c_char) {
    let (Some(at), Some(within)) = (std::env::var_os("HELD_AT"), std::env::var_os("HELD_IN"))
    else {
        return;
    };
    // SAFETY: the caller hands the C library a terminated path, and this reads it before it.
    let path = unsafe { CStr::from_ptr(path) }.to_string_lossy();
    let within = Path::new(&within);
    if call == "rename" {
        let log = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(within.join("renamed"));
        let _ = log.and_then(|mut log| log.write_all(format!("{path}\n").as_bytes()));
    }
    let at = at.to_string_lossy();
    let is_here = at
        .split_once(' ')
        .is_some_and(|(named, end)| named == call && path.ends_with(end));
    if !is_here || within.join("go").exists() {
        return;
    }
    // Written beside its name and linked to it, so that whoever sees the name reads all of it.
    let id = within.join(format!("{}.id", std::process::id()));
    let _ = std::fs::write(&id, std::process::id().to_string());
    if std::fs::hard_link(&id, within.join("reached")).is_err() {
        return;
    }
    let seconds = std::env::var("HELD_FOR").ok().and_then(|it| it.parse().ok());
    let longest = std::time::Duration::from_secs(seconds.unwrap_or(0));
    let began = std::time::Instant::now();
    while !within.join("go").exists() {
        if began.elapsed() > longest || !within.exists() {
            std::process::abort();
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[no_mangle]
pub unsafe extern "C" fn rename(from: *const c_char, to: *const c_char) -> c_int {
    about_to("rename", to);
    // SAFETY: the C library's own `rename`, found by name and given what this one was.
    unsafe {
        let next = dlsym(RTLD_NEXT, c"rename".as_ptr());
        let next: extern "C" fn(*const c_char, *const c_char) -> c_int = std::mem::transmute(next);
        next(from, to)
    }
}

#[no_mangle]
pub unsafe extern "C" fn unlink(path: *const c_char) -> c_int {
    about_to("unlink", path);
    // SAFETY: the C library's own `unlink`, found by name and given what this one was.
    unsafe {
        let next = dlsym(RTLD_NEXT, c"unlink".as_ptr());
        let next: extern "C" fn(*const c_char) -> c_int = std::mem::transmute(next);
        next(path)
    }
}

/// `open`, under the name Rust's library calls it by. Declared without the `...` C gives it,
/// which is passed the same way where a Linux runs.
#[no_mangle]
pub unsafe extern "C" fn open64(path: *const c_char, flags: c_int, mode: c_int) -> c_int {
    about_to("open", path);
    // SAFETY: the C library's own `open64`, found by name and given what this one was.
    unsafe {
        let next = dlsym(RTLD_NEXT, c"open64".as_ptr());
        let next: extern "C" fn(*const c_char, c_int, ...) -> c_int = std::mem::transmute(next);
        next(path, flags, mode)
    }
}
