//! Qualify the retained reasons a first message can fail before dispatch.

use crate::first_message_shape::{first_message_unattempted, FirstMessageShape};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("first_message_failure_spec.rs");

// Rule — No dispatch generation or recorded dispatch, write, or execution time proves an absent dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(absent => ensures first_message_without_dispatch_result(record, absent)))]
pub fn first_message_without_dispatch(record: &FirstMessageShape<'_>) -> bool {
    record.dispatch_generation == 0
        && record.dispatch_fenced_at.is_none()
        && record.write_confirmed_at.is_none()
        && record.execution_observed_at.is_none()
}

// Rule — Runtime loss may close a retried first message with no remaining dispatch and the exact nonretryable failure.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures unattempted_runtime_loss_result(record, allowed)))]
pub fn unattempted_runtime_loss(record: &FirstMessageShape<'_>) -> bool {
    first_message_without_dispatch(record)
        && matches!(record.failure, Some(failure) if failure.code == "runtime_lost" && !failure.retryable)
}

// Rule — A common command can close only a never-attempted first message with the exact nonretryable refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures unattempted_common_failure_result(record, allowed)))]
pub fn unattempted_common_failure(record: &FirstMessageShape<'_>) -> bool {
    first_message_unattempted(record)
        && matches!(record.failure, Some(failure)
            if failure.code == "trigger_command_refused_before_dispatch" && !failure.retryable)
}

// Rule — An original startup refusal requires every attempt field to be empty, a recognized nonretryable code, and the exact failure time.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures unattempted_startup_failure_result(record, allowed)))]
pub fn unattempted_startup_failure(record: &FirstMessageShape<'_>) -> bool {
    if !first_message_unattempted(record) {
        return false;
    }
    matches!(
        record.failure,
        Some(failure) if (failure.code == "agent_startup_failed"
            || failure.code == "owner_budget_exhausted"
            || failure.code == "turn_budget_exhausted"
            || failure.code == "budget_unavailable"
            || failure.code == "platform_budget_exhausted"
            || failure.code == "session_capacity_unavailable") && !failure.retryable
            && matches!(record.failed_at, Some(at) if at == failure.occurred_at)
    )
}
