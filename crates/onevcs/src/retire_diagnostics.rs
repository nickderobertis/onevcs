//! The finished-branches pass's own account of what it did, for a journey that holds it
//! to *when* it did it.
//!
//! Where `ONEVCS_RETIREMENT_DIAGNOSTICS` names a file, a pass appends one JSON line per
//! step — `{"pid": N, "step": WORD}` — as it scans this host's records, takes and gives
//! back an identity's exclusive turn, asks the host about a change request, or reuses
//! what the host last answered. A line names no identity, branch or path. The order of
//! one process's lines is the order it worked in, which nothing a pass prints says.

use std::io::Write as _;

const DIAGNOSTICS_ENV: &str = "ONEVCS_RETIREMENT_DIAGNOSTICS";

/// Append `step` to the file [`DIAGNOSTICS_ENV`] names, where it names one. A file that
/// cannot be written changes nothing about the pass.
pub(crate) fn note(step: &str) {
    let Some(path) = std::env::var_os(DIAGNOSTICS_ENV).filter(|value| !value.is_empty()) else {
        return;
    };
    let line = serde_json::json!({"pid": std::process::id(), "step": step});
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| writeln!(file, "{line}"));
}
