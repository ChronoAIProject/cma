#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_parent_rules_spec.rs");

/// Rule — An unready parent defers reconnect exactly when parent pacing is enabled.
#[cfg_attr(verus_keep_ghost, verus_spec(defer => ensures retained_parent_deferral_rule(pacing, parent_ready, defer)))]
pub fn retained_parent_defers_reconnect(pacing: bool, parent_ready: bool) -> bool {
    pacing && !parent_ready
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedRetryRead<R> {
    Superseded,
    Held,
    Due(R),
}

/// Rule — Only a Due observation may pass to the next retry step, carrying its original value.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures retained_retry_due_rule(read, selected)))]
pub fn retained_retry_due<R>(read: RetainedRetryRead<R>) -> Option<R> {
    match read {
        RetainedRetryRead::Superseded | RetainedRetryRead::Held => None,
        RetainedRetryRead::Due(retry) => Some(retry),
    }
}
