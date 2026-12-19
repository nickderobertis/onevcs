//! What this process is doing, for the labels of the requests it makes doing it.
//!
//! Three labels say it: `onevcs.verb`, `onevcs.identity` and `onevcs.branch`. Each is set by
//! whoever knows it, for as long as it stays true, on the thread it is true of.

use std::cell::{Cell, RefCell};

pub(super) const VERB: &str = "onevcs.verb";
const IDENTITY: &str = "onevcs.identity";
const BRANCH: &str = "onevcs.branch";

thread_local! {
    static SAID: RefCell<Vec<(u64, &'static str, String)>> = const { RefCell::new(Vec::new()) };
    static NEXT: Cell<u64> = const { Cell::new(0) };
}

/// Takes back what it stands for when it is dropped, whatever was said since.
#[derive(Debug)]
pub(crate) struct Saying {
    number: u64,
    /// It is the thread's own, and cannot be dropped on another.
    _thread: std::marker::PhantomData<*const ()>,
}

impl Drop for Saying {
    fn drop(&mut self) {
        // A thread being torn down has nothing left to take back.
        let _ = SAID.try_with(|said| {
            said.borrow_mut()
                .retain(|(number, _, _)| *number != self.number);
        });
    }
}

fn say<'a>(labels: impl IntoIterator<Item = (&'static str, &'a str)>) -> Saying {
    let number = NEXT.with(|next| next.replace(next.get() + 1));
    SAID.with(|said| {
        said.borrow_mut().extend(
            labels
                .into_iter()
                .map(|(key, value)| (number, key, value.to_owned())),
        );
    });
    Saying {
        number,
        _thread: std::marker::PhantomData,
    }
}

/// This thread is running `verb`, unless it already said what it is running: a command runs
/// library operations, and an operation runs others.
pub(crate) fn running(verb: &str) -> Saying {
    let named = SAID.with(|said| said.borrow().iter().any(|(_, key, _)| *key == VERB));
    say((!named).then_some((VERB, verb)))
}

/// What this thread is running is about the repository `identity` and, where it has one,
/// `branch`. Said inside another, it stands over it.
pub(crate) fn about(identity: &str, branch: Option<&str>) -> Saying {
    say(std::iter::once((IDENTITY, identity)).chain(branch.map(|branch| (BRANCH, branch))))
}

/// Runs `act` under the labels this thread has said. The branch is the one last said of the
/// repository last named, so that no repository is given another's.
pub(super) fn labelled<T>(act: impl FnOnce() -> T) -> T {
    let said = SAID.with(|said| said.borrow().clone());
    let last = |wanted: &str, of: &dyn Fn(u64) -> bool| {
        said.iter()
            .rev()
            .find(|(number, key, _)| *key == wanted && of(*number))
            .map(|(_, key, value)| (*key, value.as_str()))
    };
    let identity = last(IDENTITY, &|_| true);
    let of_the_same = |number| {
        said.iter()
            .any(|(of, key, value)| *of == number && identity == Some((*key, value)))
    };
    let labels: Vec<(&str, &str)> = [last(VERB, &|_| true), identity, last(BRANCH, &of_the_same)]
        .into_iter()
        .flatten()
        .collect();
    onevcs_usage::with_labels(&labels, act)
}
