//! The process-wide serialisation rule for Sync-target mutations.
//!
//! Every operation that materialises or removes a Sync target — the global
//! sync batch, Artifact removal, assign/unassign, resync, project tool
//! configuration, project removal, gitignore updates, and the Propagation
//! step of a managed-skill update — runs one at a time, by construction:
//! each of those *entry points* wraps its own body in [`serialized`]. No
//! command carries lock state and no caller decides per call site whether to
//! lock; the rule lives here. A save of the folder settings those operations read
//! (`settings::folders`) mutates no target and takes it too, so that none of them
//! sees the preference and the selection change in between.
//!
//! The mutex is **private to this module** — that is the point of the
//! boundary, and the same shape `git_cache.rs` uses for the git clone cache.
//! It is a plain non-reentrant `std::sync::Mutex`, which imposes one
//! discipline on core:
//!
//! > **An entry point never calls another entry point.** Composite
//! > operations call the unlocked `pub(crate)` internal seam of the
//! > operation they compose (`*_unlocked`, `remove_project_tool_and_artifacts`,
//! > `artifact_removal::plan`, …). Calling the locked twin from inside the
//! > critical section deadlocks.
//!
//! Readers that must not queue behind a mutation use [`try_serialized`]: the
//! reconcile pass run by the project listing takes that door and reports
//! `reconciled: false` when a mutation is in flight, rather than making the
//! listing wait.

use std::sync::Mutex;

/// The one mutation guard. `Mutex::new` is const, so no lazy init is needed.
static GUARD: Mutex<()> = Mutex::new(());

/// The guard this thread serialises on: always [`GUARD`] outside tests.
fn guard() -> &'static Mutex<()> {
    #[cfg(test)]
    if let Some(private) = PRIVATE_GUARD.with(std::cell::Cell::get) {
        return private;
    }
    &GUARD
}

#[cfg(test)]
thread_local! {
    static PRIVATE_GUARD: std::cell::Cell<Option<&'static Mutex<()>>> =
        const { std::cell::Cell::new(None) };
}

/// Test-only seam: run `op` with this thread's [`serialized`] and
/// [`try_serialized`] calls on a fresh guard of their own instead of the
/// process-wide one. `cargo test` runs tests in parallel and many take the
/// process-wide guard, so "no mutation in flight" is never reliably true
/// there; a test asserting the uncontended path makes it true for itself.
/// Threads spawned by `op` still use the process-wide guard.
#[cfg(test)]
pub(crate) fn with_private_guard<T>(op: impl FnOnce() -> T) -> T {
    struct Restore(Option<&'static Mutex<()>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            PRIVATE_GUARD.with(|cell| cell.set(self.0));
        }
    }
    // One small leak per call, test builds only.
    let private: &'static Mutex<()> = Box::leak(Box::new(Mutex::new(())));
    let _restore = Restore(PRIVATE_GUARD.with(|cell| cell.replace(Some(private))));
    op()
}

/// Run `op` as the only Sync-target mutation in this process.
///
/// Poisoning is recovered rather than propagated: the guard protects nothing
/// but the right to run, so a panicking mutation must not wedge every later
/// one.
pub(crate) fn serialized<T>(op: impl FnOnce() -> T) -> T {
    let _guard = guard().lock().unwrap_or_else(|err| err.into_inner());
    op()
}

/// Run `op` only if no mutation is in flight, otherwise return `None`
/// immediately. For read paths that would rather report un-reconciled data
/// than block behind a mutation.
pub(crate) fn try_serialized<T>(op: impl FnOnce() -> T) -> Option<T> {
    match guard().try_lock() {
        Ok(_guard) => Some(op()),
        Err(std::sync::TryLockError::Poisoned(poisoned)) => {
            let _guard = poisoned.into_inner();
            Some(op())
        }
        Err(std::sync::TryLockError::WouldBlock) => None,
    }
}

#[cfg(test)]
#[path = "tests/mutation_guard.rs"]
mod tests;
