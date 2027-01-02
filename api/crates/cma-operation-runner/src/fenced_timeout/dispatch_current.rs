//! The complete synchronous current-custody read immediately before publication.

use super::{
    OperationContext,
    sandbox_dispatch_rules::{
        AuthorityDecision, DispatchCurrentScope, dispatch_current_lease, dispatch_current_scope,
        dispatch_tracker,
    },
};
use cma_sandbox_domain::lease::{ActiveOpLease, current_lease_expiry};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("dispatch_current_spec.rs");

/// Rule — No configured renewal returns the original context. Otherwise read
/// readiness, the original tracker, its current lease, and only then the clock.
/// Matching and strictly live observed custody changes just the original expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires current_dispatch_answers(&original, renewal, registration, ready, watch, clock),
    ensures current_dispatch_result(original, renewal, registration, ready, watch, clock, result),
))]
pub fn dispatch_current_context<R, T, Ready, Watch, Clock>(
    mut original: OperationContext,
    renewal: Option<R>,
    registration: Option<T>,
    ready: Ready,
    watch: Watch,
    clock: Clock,
) -> Option<OperationContext>
where
    Ready: FnOnce(R) -> bool,
    Watch: FnOnce(T) -> Option<ActiveOpLease>,
    Clock: FnOnce() -> i64,
{
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost admitted = original; }
    let Some(port) = renewal else {
        return Some(original);
    };
    let readiness = ready(port);
    if !matches!(
        dispatch_current_scope(true, Some(readiness)),
        DispatchCurrentScope::ReadTracker
    ) {
        return None;
    }
    let Ok(Some(tracker)) = dispatch_tracker(true, registration) else {
        return None;
    };
    let Ok(Some(observed)) = dispatch_tracker(true, watch(tracker)) else {
        return None;
    };
    if !matches!(
        dispatch_current_lease(&original.lease, &observed, None),
        AuthorityDecision::Observe
    ) {
        return None;
    }
    let sampled = clock();
    if !matches!(
        dispatch_current_lease(&original.lease, &observed, Some(sampled)),
        AuthorityDecision::Authorize
    ) {
        return None;
    }
    let expiry = observed.observe().until_ms;
    original.lease = current_lease_expiry(original.lease, expiry);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(original == current_context_with_expiry(admitted, expiry));
    }
    Some(original)
}
