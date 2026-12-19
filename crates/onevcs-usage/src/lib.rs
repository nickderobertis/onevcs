//! The record every tool writes for a GitHub request it makes, and the local store
//! those records are kept in.
//!
//! This crate is the one source of the record's shape: every writer and every reader
//! builds against [`Record`], whose JSON Schema is committed at
//! `schema/record.v1.json`. It makes no request and reads no credential.
//!
//! # The store
//!
//! A directory on the machine, or in the CI job, that made the requests: [`root`].
//!
//! | Path under the root | What it holds |
//! | --- | --- |
//! | `records/<YYYY-MM-DD>/<HH>.jsonl` | that UTC hour's records, appended only by [`record`] |
//! | `records/<YYYY-MM-DD>/<HH>.jsonl.gz` | the same lines compressed, replacing the plain file from 48 hours after the hour ended |
//! | `records/<YYYY-MM-DD>/<HH>.late-<unique>.jsonl` | one record of that hour written 47 or more hours after the hour ended |
//!
//! Once an hour's compressed file exists, a plain file still beside it is a leftover
//! that [`read`] ignores. The hour between the two thresholds is what lets [`record`]
//! append without a lock: nothing is appended to a file being replaced.
//!
//! ```
//! use onevcs_usage::{rate_limit_source, with_labels, labels, RateLimitSource};
//!
//! assert_eq!(rate_limit_source("/rate_limit"), RateLimitSource::RateLimitEndpoint);
//! let inside = with_labels(&[("onevcs.command", "publish")], labels);
//! assert_eq!(inside["onevcs.command"], "publish");
//! ```

#![warn(missing_docs)]
#![forbid(unsafe_code)]

mod context;
mod environment;
mod error;
mod fit;
mod model;
mod store;

pub use context::{
    child_env, labels, manager_session, set_process_labels, set_process_manager_session,
    with_labels,
};
pub use environment::{ci, machine, root};
pub use error::{Error, Result};
pub use model::{
    Ci, Cost, CostBasis, CostUnit, Credential, Fingerprint, InvalidFingerprint, Kind, Outcome,
    RateLimit, RateLimitKind, RateLimitSource, Record,
};
pub use store::{read, record};

/// The record shape this build writes and reads.
pub const SCHEMA_VERSION: u32 = 1;

/// The labels a process inherits and passes on: a JSON object of string to string.
///
/// A key matches `^[a-z0-9][a-z0-9._-]{0,63}$` and a value is at most 256 characters; a
/// label of any other shape is passed over. Each tool owns the keys under its own prefix.
pub const LABELS_ENV: &str = "ONEVCS_USAGE_LABELS";

/// The label naming the run a call was made for: a launcher of runs sets it, and a report
/// tells a run's calls from its manager session's own by it.
pub const RUN_ID_LABEL: &str = "onepipeline.run_id";

/// The root of this machine's, or this CI job's, local store, as [`root`] reads it.
pub const DIR_ENV: &str = "ONEVCS_USAGE_DIR";

/// The name this machine's records carry, as [`machine`] reads it.
pub const MACHINE_ENV: &str = "ONEVCS_USAGE_MACHINE";

/// `1` writes nothing.
pub const DISABLE_ENV: &str = "ONEVCS_USAGE_DISABLE";

/// The key telling one instance of a CI job from another, recorded as [`Ci::instance`].
///
/// `c<check_run_id>` where the runner provides it; otherwise, for a matrix job,
/// `m<strategy.job-index>-<h>`, `<h>` the first 8 lowercase hex digits of the SHA-256 of
/// its `matrix` values as RFC 8785 canonical JSON; otherwise the empty string.
pub const CI_INSTANCE_ENV: &str = "ONEVCS_USAGE_CI_INSTANCE";

/// The manager session a process starting a nested agent-harness session sets on it, so
/// the nested session's own id never replaces its manager's.
pub const MANAGER_SESSION_ENV: &str = "ONEVCS_USAGE_MANAGER_SESSION";

/// Which counter a response's `X-Ratelimit-*` headers read: the one rule every writer
/// sets [`RateLimit::source`] by.
pub fn rate_limit_source(route: &str) -> RateLimitSource {
    let path = route.split_once('?').map_or(route, |(path, _)| path);
    if path == "/rate_limit" {
        RateLimitSource::RateLimitEndpoint
    } else {
        RateLimitSource::Charged
    }
}
