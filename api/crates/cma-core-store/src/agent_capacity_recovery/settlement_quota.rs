//! Live workspace capacity checks for accepted recovery settlement.

use cma_sandbox_domain::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("settlement_quota_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(required => ensures recovery_live_slot_rule(current, next, required)))]
pub fn recovery_needs_live_slot(current: AgentStatus, next: AgentStatus) -> bool {
    !current.is_live() && next.is_live()
}

/// A refusal reports the observed live count, saturated to the original error field width.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures recovery_workspace_quota_rule(live, limit, refusal)))]
pub fn recovery_workspace_quota_refusal(live: u64, limit: u8) -> Option<u8> {
    if live < limit as u64 {
        return None;
    }
    Some(if live <= u8::MAX as u64 {
        live as u8
    } else {
        u8::MAX
    })
}
