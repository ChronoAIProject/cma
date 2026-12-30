//! Eligibility to revisit a legacy reconciliation park.

use super::super::reconciliation_reason::{
    Reason, STOP_RUNTIME_REPLACED, STOP_SOURCE_SETTLED, STOP_TURN_CHANGED,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(eligible => ensures unchecked_reconciliation_park_rule(reason, parked, checked, recheck, eligible)))]
pub fn requires_predecessor_check(
    reason: &str,
    parked: Option<bool>,
    checked: Option<bool>,
    recheck: Option<&str>,
) -> bool {
    parked == Some(true)
        && !(checked == Some(true) && matches!(recheck, Some(stored) if stored == reason))
}

#[cfg_attr(verus_keep_ghost, verus_spec(reason => ensures reconciliation_target_loss_priority_rule(current, original, reason)))]
pub fn select_target_loss(current: Option<&str>, original: Option<&str>) -> Option<Reason> {
    if matches!(current, Some(code) if code == STOP_RUNTIME_REPLACED)
        || matches!(original, Some(code) if code == STOP_RUNTIME_REPLACED)
    {
        Some(Reason::StopResponseRuntimeReplaced)
    } else if matches!(current, Some(code) if code == STOP_TURN_CHANGED)
        || matches!(original, Some(code) if code == STOP_TURN_CHANGED)
    {
        Some(Reason::StopResponseTurnChanged)
    } else if matches!(current, Some(code) if code == STOP_SOURCE_SETTLED)
        || matches!(original, Some(code) if code == STOP_SOURCE_SETTLED)
    {
        Some(Reason::StopResponseSourceSettled)
    } else {
        None
    }
}
