//! What this process is doing, for the labels of the requests it makes doing it.
//!
//! Each of `onevcs.verb`, `onevcs.identity` and `onevcs.branch` is set by whoever knows it,
//! for as long as it stays true, on the thread it is true of.

use std::cell::RefCell;
use std::marker::PhantomData;
use std::rc::Rc;

const VERB: &str = "onevcs.verb";
const IDENTITY: &str = "onevcs.identity";
const BRANCH: &str = "onevcs.branch";

#[derive(Debug)]
enum Said {
    Running(String),
    About {
        identity: String,
        branch: Option<String>,
    },
}

thread_local! {
    static SAID: RefCell<Vec<Rc<Said>>> = const { RefCell::new(Vec::new()) };
}

/// Takes back what it stands for when it is dropped, whatever was said since.
#[derive(Debug)]
pub(crate) struct Saying(Option<Rc<Said>>, PhantomData<*const ()>);

impl Drop for Saying {
    fn drop(&mut self) {
        if let Some(own) = self.0.take() {
            // A thread being torn down has nothing left to take back.
            let _ = SAID.try_with(|said| said.borrow_mut().retain(|one| !Rc::ptr_eq(one, &own)));
        }
    }
}

fn say(said: Said) -> Saying {
    let said = Rc::new(said);
    SAID.with(|all| all.borrow_mut().push(Rc::clone(&said)));
    Saying(Some(said), PhantomData)
}

/// This thread is running `verb`, unless it already said what it is running: a command runs
/// library operations, and an operation runs others.
///
/// A journey drives each kind of caller: a command, an operation one renders, and one none
/// does (`tests/e2e/usage/unix.rs`). One apiece for some fifty operations would each set up
/// the repository, change request or release it is about, to see one literal again. That every
/// operation says its own is held by `tests/contract.rs` instead, read out of these sources
/// against the table of what each command renders.
pub(crate) fn running(verb: &str) -> Saying {
    let is_named = |one: &Rc<Said>| matches!(**one, Said::Running(_));
    if SAID.with(|said| said.borrow().iter().any(is_named)) {
        return Saying(None, PhantomData);
    }
    say(Said::Running(verb.to_owned()))
}

/// What this thread is running is about the repository `identity` and, where it has one,
/// `branch`. Said inside another, it stands over it, and where it names no branch it keeps
/// the one already said of the same repository.
pub(crate) fn about(identity: &str, branch: Option<&str>) -> Saying {
    let branch = branch.map(str::to_owned).or_else(|| {
        SAID.with(
            |said| match said.borrow().iter().rev().map(Rc::as_ref).next()? {
                Said::About {
                    identity: before,
                    branch,
                } if before == identity => branch.clone(),
                _ => None,
            },
        )
    });
    say(Said::About {
        identity: identity.to_owned(),
        branch,
    })
}

/// Runs `act` under the labels this thread has said.
pub(super) fn labelled<T>(act: impl FnOnce() -> T) -> T {
    let said = SAID.with(|said| said.borrow().clone());
    let verb = said.iter().find_map(|one| match &**one {
        Said::Running(verb) => Some((VERB, verb.as_str())),
        Said::About { .. } => None,
    });
    let about = said.iter().rev().find_map(|one| match &**one {
        Said::About { identity, branch } => Some((identity, branch)),
        Said::Running(_) => None,
    });
    let mut labels: Vec<(&str, &str)> = verb.into_iter().collect();
    if let Some((identity, branch)) = about {
        labels.push((IDENTITY, identity));
        labels.extend(branch.as_ref().map(|branch| (BRANCH, branch.as_str())));
    }
    onevcs_usage::with_labels(&labels, act)
}
