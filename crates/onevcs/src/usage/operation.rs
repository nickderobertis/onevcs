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
/// does (`tests/e2e/usage/operations.rs`). One apiece for some fifty operations would each set up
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
///
/// `tests` below holds one repository said inside another, and guards dropped out of order:
/// no verb nests two repositories today, and a journey for it would have to add one that does.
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The labels a request made now is recorded with, as a child process is handed them.
    fn said() -> serde_json::Value {
        let env = labelled(onevcs_usage::child_env);
        let labels = env
            .iter()
            .find(|(name, _)| *name == onevcs_usage::LABELS_ENV);
        serde_json::from_str(&labels.expect("the labels").1).expect("JSON")
    }

    fn of(identity: &str, branch: Option<&str>) -> serde_json::Value {
        let mut labels = serde_json::json!({ IDENTITY: identity });
        if let Some(branch) = branch {
            labels[BRANCH] = branch.into();
        }
        labels
    }

    #[test]
    fn a_repository_said_inside_another_takes_no_branch_of_it_and_gives_it_back() {
        let outer = about("github.com/acme/alpha", Some("feature"));
        {
            let _same = about("github.com/acme/alpha", None);
            assert_eq!(said(), of("github.com/acme/alpha", Some("feature")));
            let _other = about("github.com/acme/beta", None);
            assert_eq!(said(), of("github.com/acme/beta", None));
        }
        assert_eq!(said(), of("github.com/acme/alpha", Some("feature")));
        drop(outer);
        assert_eq!(said(), serde_json::json!({}));
    }

    #[test]
    fn what_was_said_since_outlasts_what_was_said_before_it() {
        let older = about("github.com/acme/alpha", Some("older"));
        let newer = about("github.com/acme/beta", Some("newer"));
        drop(older);
        assert_eq!(said(), of("github.com/acme/beta", Some("newer")));
        drop(newer);
        assert_eq!(said(), serde_json::json!({}));
    }
}
