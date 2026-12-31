//! Route the provider's actual reply with one bounded retry across an attach.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_choice_refusal_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) enum RefusalAction {
    AwaitConfirmation,
    RetryOnce,
    KeepCurrent,
}

/// A returned RPC error permits a preference fallback after the remaining retry.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retained_choice_refusal(has_error, retry_available, result)
))]
pub(super) fn classify_choice_refusal(has_error: bool, retry_available: bool) -> RefusalAction {
    match (has_error, retry_available) {
        (false, _) => RefusalAction::AwaitConfirmation,
        (true, true) => RefusalAction::RetryOnce,
        (true, false) => RefusalAction::KeepCurrent,
    }
}
