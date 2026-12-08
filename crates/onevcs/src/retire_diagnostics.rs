//! The finished-branches pass's own account of what it did, for a journey that holds it
//! to *when* it did it.
//!
//! Where `ONEVCS_RETIREMENT_DIAGNOSTICS` names a file, a pass appends one JSON line per
//! [`Step`] — `{"pid": N, "step": WORD}` and whatever that step is about — as it scans
//! this host's records, takes and gives back an identity's exclusive turn, asks the host
//! about a change request, reuses what the host last answered, or reports the calls it
//! made. A line names an identity where its step is about one, and never a branch, a
//! path or anything the host said. The order of the lines is the order the steps were
//! taken in, across every process writing the file, which nothing a pass prints says.

use std::io::Write as _;

const DIAGNOSTICS_ENV: &str = "ONEVCS_RETIREMENT_DIAGNOSTICS";

/// One thing a pass did that a journey holds to its place in the order.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Step<'a> {
    /// The host's session records and streams were listed: how many files were read,
    /// and how many were taken from what this process had already read.
    RecordsScanned { read: usize, reused: usize },
    /// An identity's exclusive turn was taken.
    TurnTaken(&'a str),
    /// An identity's exclusive turn is about to be given back: every step noted since
    /// it was taken was taken while it was held.
    TurnReleasing(&'a str),
    /// An identity's exclusive turn has been given back.
    TurnReleased(&'a str),
    /// The host was asked about a change request.
    HostAsked,
    /// What the host last answered about a change request was taken instead of asking.
    AnswerReused,
    /// The calls a pass made about an identity were written to the pass stream.
    CallsReported(&'a str),
}

impl Step<'_> {
    /// The line this step is noted as, without the process that took it.
    fn line(self) -> serde_json::Value {
        use serde_json::json;
        match self {
            Step::RecordsScanned { read, reused } => {
                json!({"step": "records-scanned", "read": read, "reused": reused})
            }
            Step::TurnTaken(identity) => json!({"step": "turn-taken", "identity": identity}),
            Step::TurnReleasing(identity) => {
                json!({"step": "turn-releasing", "identity": identity})
            }
            Step::TurnReleased(identity) => {
                json!({"step": "turn-released", "identity": identity})
            }
            Step::HostAsked => json!({"step": "host-asked"}),
            Step::AnswerReused => json!({"step": "answer-reused"}),
            Step::CallsReported(identity) => {
                json!({"step": "calls-reported", "identity": identity})
            }
        }
    }
}

/// Append `step` to the file [`DIAGNOSTICS_ENV`] names, where it names one. A file that
/// cannot be written changes nothing about the pass.
pub(crate) fn note(step: Step<'_>) {
    let Some(path) = std::env::var_os(DIAGNOSTICS_ENV).filter(|value| !value.is_empty()) else {
        return;
    };
    let mut line = step.line();
    line["pid"] = serde_json::json!(std::process::id());
    // One write of the whole line, so lines from several processes never interleave.
    let line = format!("{line}\n");
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| file.write_all(line.as_bytes()));
}
