//! Observing the calls a [`RemoteHost`](crate::RemoteHost) implementation makes to its
//! provider.
//!
//! A consumer that shares one provider allowance across many processes has to count what
//! each spends, and nothing an operation answers says so. So an operation may be run
//! inside [`with_remote_observer`], and every call this crate's implementations make on
//! that thread while it runs is handed to the observer as a [`RemoteInvocation`].
//!
//! **The label is the implementation's, and this layer gives it no meaning.** A
//! [`RemoteInvocationKind`] is compared and forwarded, never interpreted here: each
//! implementation declares the labels of the calls it makes, beside its own transport,
//! and a second provider's adds its own without this module changing.
//!
//! **An event is a call that was made, never a charge.** It carries no argument,
//! credential or payload, and says nothing about what the provider billed for it.
//!
//! Reporting is crate-private: an implementation outside this crate cannot yet supply
//! labels, and making that public later is additive.

use std::cell::RefCell;
use std::sync::Arc;

/// One kind of call a [`RemoteHost`](crate::RemoteHost) implementation makes to its
/// provider: a short, stable, lowercase token the implementation chooses for itself.
///
/// Opaque on purpose — it is compared, hashed and forwarded through
/// [`as_str`](Self::as_str), and nothing in this crate reads a meaning into one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RemoteInvocationKind(&'static str);

impl RemoteInvocationKind {
    /// The kind `label` names.
    pub const fn new(label: &'static str) -> Self {
        Self(label)
    }

    /// The label, as the implementation that made the call spells it.
    pub fn as_str(self) -> &'static str {
        self.0
    }
}

/// One call an implementation made to its provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct RemoteInvocation {
    /// Which kind of call it was.
    pub kind: RemoteInvocationKind,
}

type Observer = Arc<dyn Fn(RemoteInvocation) + Send + Sync>;

thread_local! {
    /// This thread's observers, innermost last.
    static OBSERVERS: RefCell<Vec<Observer>> = const { RefCell::new(Vec::new()) };
}

/// Run `operation`, handing `observer` every provider call this crate's
/// [`RemoteHost`](crate::RemoteHost) implementations make on the calling thread while it
/// runs, and answer what `operation` answers.
///
/// A scope nested inside another takes the calls made inside it, and the outer one sees
/// them again only once the inner has ended — on a return or an unwind alike. A scope is
/// its thread's: a thread `operation` starts is observed only where its owner wraps it
/// too. The observer is called on the thread making the call, before that call's answer
/// is read, and must not panic.
pub fn with_remote_observer<T>(
    observer: Arc<dyn Fn(RemoteInvocation) + Send + Sync>,
    operation: impl FnOnce() -> T,
) -> T {
    /// Ends the scope however `operation` ends.
    struct Scope;
    impl Drop for Scope {
        fn drop(&mut self) {
            OBSERVERS.with(|observers| observers.borrow_mut().pop());
        }
    }
    OBSERVERS.with(|observers| observers.borrow_mut().push(observer));
    let _scope = Scope;
    operation()
}

/// Tell the calling thread's innermost observer that a call of `kind` was made. Nothing
/// happens outside a scope.
pub(crate) fn report(kind: RemoteInvocationKind) {
    // Taken out of the cell before it is called, so an observer that opens a scope of its
    // own meets no borrow still held.
    let innermost = OBSERVERS.with(|observers| observers.borrow().last().cloned());
    if let Some(observer) = innermost {
        observer(RemoteInvocation { kind });
    }
}
