//! Retained retry time and optional observation for authorized recovery status.

use super::result_rules::ResultPhase;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("status_projection_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(retry => ensures recovery_status_retry_rule(phase, ready_at, retry)))]
pub fn recovery_status_retry_at<T>(phase: ResultPhase, ready_at: T) -> Option<T> {
    if matches!(phase, ResultPhase::Admitted) {
        Some(ready_at)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(observe => ensures recovery_status_observe_rule(enabled, request, observe)))]
pub fn recovery_status_observe<T>(enabled: bool, request: Option<&T>) -> bool {
    enabled && request.is_none()
}
