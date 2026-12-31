//! Spike only: which prototype design a read uses, and where its time goes.
//!
//! `ONEVCS_SPIKE_LANDINGS` is `today` (default), `remembered`,
//! `remembered-set`, `indexed` or `kept`;
//! `ONEVCS_SPIKE_RECOVERABLE=served` answers a `Full` report from the decision record.
//! Spans go to the directory `ONEPIPELINE_PROFILE_SPANS` names, as onepipeline's do.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Design {
    /// Every stream and session record parsed at every ask.
    Today,
    /// Parses kept in the process, held to each file's stamp, as the shipped reader does.
    Remembered,
    /// The same, dropping what is no longer listed through a set.
    RememberedSet,
    /// The streams the index on disk names, read afresh.
    Indexed,
    /// The index and the parses both kept in the process.
    Kept,
}

pub(crate) fn design() -> Design {
    match std::env::var("ONEVCS_SPIKE_LANDINGS").as_deref() {
        Ok("remembered") => Design::Remembered,
        Ok("remembered-set") => Design::RememberedSet,
        Ok("indexed") => Design::Indexed,
        Ok("kept") => Design::Kept,
        _ => Design::Today,
    }
}

pub(crate) fn served() -> bool {
    std::env::var("ONEVCS_SPIKE_RECOVERABLE").as_deref() == Ok("served")
}

static SPANS: Mutex<BTreeMap<&'static str, (u64, f64)>> = Mutex::new(BTreeMap::new());

/// Time `work` under `name`: inclusive, and summed over threads where several run it.
pub(crate) fn within<T>(name: &'static str, work: impl FnOnce() -> T) -> T {
    let began = Instant::now();
    let answer = work();
    if let Ok(mut spans) = SPANS.lock() {
        let span = spans.entry(name).or_default();
        span.0 += 1;
        span.1 += began.elapsed().as_secs_f64() * 1e3;
    }
    answer
}

/// Write what was timed, where a profiler asked for it.
pub fn flush() {
    let (Some(directory), Ok(spans)) = (
        std::env::var_os("ONEPIPELINE_PROFILE_SPANS"),
        SPANS.lock(),
    ) else {
        return;
    };
    let spans: Vec<_> = spans
        .iter()
        .map(|(name, (count, wall))| serde_json::json!({"name": name, "count": count, "wall_ms": wall}))
        .collect();
    let pid = std::process::id();
    let _ = std::fs::write(
        std::path::Path::new(&directory).join(format!("{pid}.json")),
        serde_json::json!({"pid": pid, "spans": spans}).to_string(),
    );
}
