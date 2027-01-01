#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("reclaimer_delete_failure_spec.rs");

// kube-core 4.2.1 recognizes the known NotFound reason in Status::is_not_found.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const NOT_FOUND_REASON: &str = "NotFound";
// HTTP 409 is Conflict (RFC 9110 §15.5.10).
#[cfg_attr(verus_keep_ghost, verus_verify)]
const CONFLICT_STATUS: u16 = 409;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReclaimerDeleteFailure {
    ConfirmedAbsent,
    Refresh,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reclaimer_delete_failure_rule(
    status, attempt, allowed_attempts, result
)))]
pub fn reclaimer_delete_failure(
    status: Option<(u16, &str)>,
    attempt: usize,
    allowed_attempts: usize,
) -> ReclaimerDeleteFailure {
    match status {
        Some((_, reason)) if reason == NOT_FOUND_REASON => ReclaimerDeleteFailure::ConfirmedAbsent,
        Some((code, _)) if code == CONFLICT_STATUS && attempt < allowed_attempts.saturating_sub(1) => {
            ReclaimerDeleteFailure::Refresh
        }
        _ => ReclaimerDeleteFailure::Refuse,
    }
}
