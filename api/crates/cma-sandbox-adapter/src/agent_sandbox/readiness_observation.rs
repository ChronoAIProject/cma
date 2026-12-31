//! Call-local timeout classification; a past observation never covers a new read.
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("readiness_observation_spec.rs");

/// Records whether a deadline interrupted polling after a validated Pending
/// result, or interrupted an outstanding/erroring dependency observation.
#[derive(Default)]
pub struct NativeReadinessObservation {
    pending: AtomicBool,
}

impl NativeReadinessObservation {
    /// The caller returns `None` only after validating the exact resource and
    /// observing it Pending. Starting another read invalidates that evidence.
    // formal: core — Reset before reading and update from the completed observation. | agent_sandbox::readiness_observation::pending_after_read
    pub async fn observe<T, E>(
        &self,
        operation: impl Future<Output = Result<Option<T>, E>>,
    ) -> Result<Option<T>, E> {
        self.pending.store(false, Ordering::Relaxed);
        let result = operation.await;
        self.pending
            .store(pending_after_read(&result), Ordering::Relaxed);
        result
    }

    // formal: core — Choose from the caller's two labels using the actual atomic observation. | agent_sandbox::readiness_observation::readiness_timeout
    pub fn timeout<R: Copy>(&self, pending: R, timed_out: R) -> R {
        readiness_timeout(self.pending.load(Ordering::Relaxed), pending, timed_out)
    }

    // formal: no decision — Store the caller's new observation in the atomic flag.
    pub fn set_pending(&self, pending: bool) {
        self.pending.store(pending, Ordering::Relaxed);
    }
}

/// Only a successful observation of an absent result establishes Pending.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures readiness_pending_rule(read, result)))]
pub fn pending_after_read<T, E>(read: &Result<Option<T>, E>) -> bool {
    matches!(read, Ok(None))
}

/// The last completed Pending observation selects the supplied Pending reason.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    readiness_timeout_rule(observed, pending, timed_out, result),
))]
pub fn readiness_timeout<R: Copy>(observed: bool, pending: R, timed_out: R) -> R {
    if observed {
        pending
    } else {
        timed_out
    }
}
