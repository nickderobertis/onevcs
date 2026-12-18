//! What a process and its children record every request under: labels and the manager
//! session.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::{LABELS_ENV, MANAGER_SESSION_ENV};

type Labels = BTreeMap<String, String>;

static PROCESS_LABELS: Mutex<Labels> = Mutex::new(Labels::new());
static PROCESS_SESSION: Mutex<Option<String>> = Mutex::new(None);

thread_local! {
    static SCOPED_LABELS: RefCell<Vec<Labels>> = const { RefCell::new(Vec::new()) };
}

/// What each agent harness exports to the processes its session starts, after
/// [`MANAGER_SESSION_ENV`] and in the order they are asked.
const HARNESS_SESSION_ENVS: [&str; 4] = [
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_SESSION_ID",
    "CODEX_THREAD_ID",
    "CODEX_SESSION_ID",
];

/// What `mutex` holds. No test poisons one, because nothing that can panic runs under
/// either lock: each is held for one clone or one assignment of a value already built.
/// Recovering is what keeps `record()` from failing its caller were that to change.
fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether `text` is one character of `first`, then up to `rest_max` of `first` or
/// `._-`.
fn is_identifier(text: &str, first: impl Fn(u8) -> bool, rest_max: usize) -> bool {
    text.len() <= rest_max + 1
        && text.bytes().next().is_some_and(&first)
        && text.bytes().all(|b| first(b) || b"._-".contains(&b))
}

fn is_session_id(id: &str) -> bool {
    is_identifier(id, |b| b.is_ascii_alphanumeric(), 199)
}

/// Whether a label is of the shape [`LABELS_ENV`] states.
pub(crate) fn is_label(key: &str, value: &str) -> bool {
    is_identifier(key, |b| b.is_ascii_lowercase() || b.is_ascii_digit(), 63)
        && value.chars().count() <= 256
}

fn valid_labels(labels: &[(&str, &str)]) -> Labels {
    labels
        .iter()
        .filter(|(key, value)| is_label(key, value))
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect()
}

fn inherited_labels() -> Labels {
    let Ok(text) = std::env::var(LABELS_ENV) else {
        return Labels::new();
    };
    serde_json::from_str::<BTreeMap<String, serde_json::Value>>(&text)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(key, value)| match value {
            serde_json::Value::String(value) if is_label(&key, &value) => Some((key, value)),
            _ => None,
        })
        .collect()
}

/// The effective labels: the inherited [`LABELS_ENV`] ones, overlaid by the process's,
/// overlaid by the calling thread's scoped ones.
///
/// A label whose key or value is not of the shape [`LABELS_ENV`] states is passed over
/// wherever it was set.
pub fn labels() -> BTreeMap<String, String> {
    let mut effective = inherited_labels();
    effective.extend(locked(&PROCESS_LABELS).clone());
    // A thread being torn down has no scope left to read, which is not a failure.
    let _ = SCOPED_LABELS.try_with(|scopes| {
        for scope in scopes.borrow().iter() {
            effective.extend(scope.clone());
        }
    });
    effective
}

/// Sets the labels every record of this process carries, replacing any set before.
pub fn set_process_labels(labels: &[(&str, &str)]) {
    *locked(&PROCESS_LABELS) = valid_labels(labels);
}

/// Runs `f` with `labels` laid over the calling thread's, and takes them off again
/// however `f` ends. A thread `f` starts does not carry them.
pub fn with_labels<T>(labels: &[(&str, &str)], f: impl FnOnce() -> T) -> T {
    struct Scope;
    impl Drop for Scope {
        fn drop(&mut self) {
            SCOPED_LABELS.with(|scopes| scopes.borrow_mut().pop());
        }
    }
    SCOPED_LABELS.with(|scopes| scopes.borrow_mut().push(valid_labels(labels)));
    let _scope = Scope;
    f()
}

/// Sets the manager session this process's records are written under, over anything it
/// inherited. An id [`manager_session`] does not read as one is passed over.
pub fn set_process_manager_session(id: &str) {
    *locked(&PROCESS_SESSION) = Some(id.to_owned()).filter(|id| is_session_id(id));
}

/// The manager session a record is written under: the top-level agent-harness session a
/// person works in.
///
/// The first of these that matches `^[A-Za-z0-9][A-Za-z0-9._-]{0,199}$`: the id
/// [`set_process_manager_session`] set, [`MANAGER_SESSION_ENV`], `CLAUDE_CODE_SESSION_ID`,
/// `CLAUDE_SESSION_ID`, `CODEX_THREAD_ID`, `CODEX_SESSION_ID`.
pub fn manager_session() -> Option<String> {
    let process = locked(&PROCESS_SESSION).clone();
    let inherited = std::iter::once(MANAGER_SESSION_ENV)
        .chain(HARNESS_SESSION_ENVS)
        .filter_map(|name| std::env::var(name).ok());
    process
        .into_iter()
        .chain(inherited)
        .find(|id| is_session_id(id))
}

/// The variables to give a child process so its records carry this one's labels and
/// manager session.
pub fn child_env() -> Vec<(&'static str, String)> {
    let labels = labels()
        .into_iter()
        .map(|(key, value)| (key, serde_json::Value::String(value)))
        .collect::<serde_json::Map<_, _>>();
    let mut env = vec![(LABELS_ENV, serde_json::Value::Object(labels).to_string())];
    env.extend(manager_session().map(|id| (MANAGER_SESSION_ENV, id)));
    env
}
