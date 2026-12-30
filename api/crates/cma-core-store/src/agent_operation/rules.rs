//! Decisions over the observed Agent operation envelope and child lease.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LiveRevive<'a> {
    pub is_revive: bool,
    pub is_executing: bool,
    pub fence: u64,
    pub operation: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviveAdmission {
    Reuse,
    Install(u64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_revive_admission(
    parent_is_revive, parent_is_executing, allocated_fence, live, operation, abandoned, result
)))]
pub fn revive_admission(
    parent_is_revive: bool,
    parent_is_executing: bool,
    allocated_fence: u64,
    live: Option<LiveRevive<'_>>,
    operation: &str,
    abandoned: Option<&str>,
) -> Option<ReviveAdmission> {
    if !parent_is_revive || !parent_is_executing {
        return None;
    }
    if let Some(live) = live {
        if !live.is_revive || !live.is_executing || live.fence != allocated_fence {
            return None;
        }
        if live.operation == operation {
            return Some(ReviveAdmission::Reuse);
        }
        match abandoned {
            Some(abandoned) if abandoned == live.operation => {}
            _ => return None,
        }
    }
    if allocated_fence >= i64::MAX as u64 {
        return None;
    }
    Some(ReviveAdmission::Install(allocated_fence + 1))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_admission_time(deadline, duration, result)))]
pub fn admitted_at(deadline: i64, duration: i64) -> Option<i64> {
    deadline.checked_sub(duration)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_positive_fence(value, result)))]
pub fn positive_operation_fence(value: Option<i64>) -> Option<u64> {
    match value {
        Some(value) if value > 0 => Some(value as u64),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_payload_required(fields, result)))]
pub fn lease_payload_required(fields: usize) -> bool {
    fields != 1
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attach_unsettled_operation(
    settled_id, settled_fence, lease_id, fence, result
)))]
pub fn attach_operation_lease(
    settled_id: Option<&str>,
    settled_fence: Option<u64>,
    lease_id: &str,
    fence: u64,
) -> bool {
    let names_lease = match settled_id {
        Some(id) => id == lease_id,
        None => false,
    };
    !names_lease || settled_fence != Some(fence)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum AgentWork {
    Transitioning,
    Ready,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_pending_agent_work(work, skill_with_origin, result)))]
pub fn pending_agent_work(work: AgentWork, skill_with_origin: bool) -> bool {
    matches!(work, AgentWork::Transitioning)
        || (matches!(work, AgentWork::Ready) && skill_with_origin)
}
