//! Counting the calls a [`RemoteHost`](crate::RemoteHost) implementation makes to its
//! provider, for the `remote-calls` event an operation reports them on.
//!
//! A consumer that shares one provider allowance across many processes has to know what
//! each operation spent, and nothing an operation answers says so. So every call this
//! crate's implementations start is counted on the thread that starts it, and whatever
//! records an operation's events takes a [`Mark`] as the operation begins and reports
//! what was counted since — [`Mark::take`] — as it ends.
//!
//! **The label is the implementation's, and this layer gives it no meaning.** Each
//! implementation declares the labels of the calls it makes beside its own transport —
//! `gh.rs` holds GitHub's — and a second provider's adds its own without this module
//! changing.
//!
//! **A count is of calls that were started, never of what the provider charged.** A
//! retry is another call, each page fetched by its own call is another, and one the
//! provider refused or failed counts like one it answered. No argument, credential or
//! payload is kept.
//!
//! The tally is its thread's own, so two operations on two threads of one process never
//! see each other's calls. And a call is reported once: an operation that reports its
//! calls [takes](Mark::take) them, so one running inside another — the pass over finished
//! branches a landing's close runs — leaves the outer operation only the calls that were
//! the outer one's own.

use std::cell::RefCell;
use std::collections::BTreeMap;

thread_local! {
    /// Every call this thread has started that nothing has reported yet, by label.
    static STARTED: RefCell<BTreeMap<&'static str, u64>> = const { RefCell::new(BTreeMap::new()) };
}

/// Count one call labelled `label`, started on the calling thread.
pub(crate) fn count(label: &'static str) {
    STARTED.with(|started| *started.borrow_mut().entry(label).or_insert(0) += 1);
}

/// What the calling thread had counted at one moment.
#[derive(Debug, Clone)]
pub(crate) struct Mark(BTreeMap<&'static str, u64>);

impl Mark {
    /// What the calling thread has counted so far.
    pub(crate) fn now() -> Self {
        Self(STARTED.with(|started| started.borrow().clone()))
    }

    /// The calls the calling thread started after this mark that nothing has reported
    /// yet, by label — only the labels that have any, so an operation that made no call
    /// answers nothing at all. They are taken: no mark, this one included, answers them
    /// again.
    pub(crate) fn take(&self) -> BTreeMap<&'static str, u64> {
        STARTED.with(|started| {
            let mut started = started.borrow_mut();
            let mut taken = BTreeMap::new();
            for (label, total) in started.iter_mut() {
                let before = self.0.get(label).copied().unwrap_or(0);
                let made = total.saturating_sub(before);
                if made > 0 {
                    taken.insert(*label, made);
                    *total -= made;
                }
            }
            taken
        })
    }
}

/// The `remote-calls` payload for `calls`: `{"calls": {<label>: <count>}}`.
pub(crate) fn payload(
    calls: &BTreeMap<&'static str, u64>,
) -> serde_json::Map<String, serde_json::Value> {
    let counts: serde_json::Map<String, serde_json::Value> = calls
        .iter()
        .map(|(label, count)| ((*label).to_owned(), serde_json::json!(count)))
        .collect();
    let mut payload = serde_json::Map::new();
    payload.insert("calls".to_owned(), serde_json::Value::Object(counts));
    payload
}
