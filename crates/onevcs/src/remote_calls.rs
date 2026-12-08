//! Counting the calls a [`RemoteHost`](crate::RemoteHost) implementation makes to its
//! provider, for the `remote-calls` event an operation reports them on.
//!
//! A consumer that shares one provider allowance across many processes has to know what
//! each operation spent, and nothing an operation answers says so. So every call this
//! crate's implementations start is counted on the thread that starts it, and whatever
//! records an operation's events reports what was counted as that record ends.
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
//! **A call is reported once, by the outermost record open on its thread.** An
//! operation often opens the stream it records on only after the reads it records,
//! reads the host again once that stream has closed, and opens others inside itself — a
//! landing's, a lock's. So a record reports as it ends only where no other is still open
//! around it ([`leave`]), and then reports every call the thread has started that
//! nothing reported yet. A command, and an operation that reads back what it wrote, is
//! itself such a record ([`scoped`]): it has no stream of its own, so what it leaves is
//! written to the last stream that closed inside it. The one narrower report is a pass
//! over finished branches, which [takes](Mark::take) exactly the calls it made about one
//! identity and leaves the rest to whatever is open around it. The tally is its thread's
//! own, so two operations on two threads of one process never see each other's calls.

use std::cell::RefCell;
use std::collections::BTreeMap;

thread_local! {
    /// Every call this thread has started that nothing has reported yet, by label.
    static STARTED: RefCell<BTreeMap<&'static str, u64>> = const { RefCell::new(BTreeMap::new()) };
}

thread_local! {
    /// How many records are open on this thread, one inside another.
    static OPEN: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// A record that may come to report this thread's calls was opened.
pub(crate) fn enter() {
    OPEN.with(|open| open.set(open.get() + 1));
}

/// A record [entered](enter) on this thread ended. Where no other is still open around
/// it, answers every call the thread has started that nothing has reported, by label —
/// taken, so nothing answers them again — and `None` where there are none, or where an
/// outer record is still open to report them.
pub(crate) fn leave() -> Option<BTreeMap<&'static str, u64>> {
    let outermost = OPEN.with(|open| {
        // A record ended on a thread other than the one that opened it leaves this
        // thread's count where it was, never below nothing.
        open.set(open.get().saturating_sub(1));
        open.get() == 0
    });
    let calls = outermost.then(|| Mark(BTreeMap::new()).take())?;
    (!calls.is_empty()).then_some(calls)
}

thread_local! {
    /// A second writer of the last stream that closed on this thread, for a [`scoped`]
    /// operation to report on.
    static LAST: RefCell<Option<crate::stream::Stream>> = const { RefCell::new(None) };
}

/// `stream` is a second writer of a stream that just closed on this thread: the one a
/// [`scoped`] operation around it reports on, where no later one closes.
pub(crate) fn closed(stream: crate::stream::Stream) {
    // Replaced outside the borrow, so the one it replaces is dropped with nothing held.
    let before = LAST.with(|last| last.borrow_mut().replace(stream));
    drop(before);
}

/// Run `operation` as a record of its own on this thread, which the streams it opens
/// and closes are inside: where nothing is open around it, the calls it leaves
/// unreported as it ends — however it ends — are written, as one `remote-calls`, to the
/// last stream that closed inside it. An operation that wrote no stream reports nothing,
/// and its calls stay counted for the next record that ends on this thread.
pub(crate) fn scoped<T>(operation: impl FnOnce() -> T) -> T {
    /// Ends the record however `operation` returns, a panic included.
    struct Ended;
    impl Drop for Ended {
        fn drop(&mut self) {
            let Some(calls) = leave() else {
                return;
            };
            let last = LAST.with(|last| last.borrow_mut().take());
            match last {
                Some(mut stream) => {
                    stream.emit(crate::event::EventKind::RemoteCalls, payload(&calls))
                }
                None => STARTED.with(|started| {
                    let mut started = started.borrow_mut();
                    for (label, count) in calls {
                        *started.entry(label).or_insert(0) += count;
                    }
                }),
            }
        }
    }
    let outermost = OPEN.with(|open| open.get() == 0);
    if outermost {
        // A stream that closed before this operation began is not one it wrote.
        let before = LAST.with(|last| last.borrow_mut().take());
        drop(before);
    }
    enter();
    let _ended = Ended;
    operation()
}

/// A record [entered](enter) on this thread ended and reports nothing of its own
/// accord: whatever the thread has started and nothing has reported stays counted.
pub(crate) fn leave_unreported() {
    OPEN.with(|open| open.set(open.get().saturating_sub(1)));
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
