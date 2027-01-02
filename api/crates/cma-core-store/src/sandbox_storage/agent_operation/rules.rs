//! When an Agent takes, keeps or drops the operation lease of its Sandbox.

use crate::stored_value::rules::StoredValue;
use cma_sandbox_domain::{lease::MajorOpKind, status::AgentStatus, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The stored fields that identify one operation lease.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ObservedLease<'a> {
    pub operation: &'a str,
    pub kind: MajorOpKind,
    pub phase: OpExecPhase,
    pub fence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChildAdmission {
    Refuse,
    Reuse,
    Admit,
}

/// Rule — Only an executing Revive fences a child. Its own live lease is reused, and only the lease of the abandoned Revive is replaced.
#[cfg_attr(verus_keep_ghost, verus_spec(admission => ensures child_admission_rule(revive, live, current_fence, abandoned, admission)))]
pub fn child_admission(
    revive: ObservedLease<'_>,
    live: Option<ObservedLease<'_>>,
    current_fence: u64,
    abandoned: Option<ObservedLease<'_>>,
) -> ChildAdmission {
    if !matches!(
        (revive.kind, revive.phase),
        (MajorOpKind::ReviveSandbox, OpExecPhase::Executing)
    ) {
        return ChildAdmission::Refuse;
    }
    let Some(live) = live else {
        return ChildAdmission::Admit;
    };
    if !matches!(
        (live.kind, live.phase),
        (MajorOpKind::ReviveSandbox, OpExecPhase::Executing)
    ) || live.fence != current_fence
    {
        return ChildAdmission::Refuse;
    }
    if live.operation == revive.operation {
        return ChildAdmission::Reuse;
    }
    match abandoned {
        Some(old)
            if matches!(old.kind, MajorOpKind::ReviveSandbox)
                && old.operation == live.operation =>
        {
            ChildAdmission::Admit
        }
        _ => ChildAdmission::Refuse,
    }
}

/// Rule — The admission time is the deadline minus the whole hard limit. A limit or a time outside the stored width has none.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures revive_admission_time_rule(deadline_ms, limit_ms, admitted)))]
pub fn revive_admission_time(deadline_ms: i64, limit_ms: u128) -> Option<i64> {
    if limit_ms > i64::MAX as u128 {
        return None;
    }
    deadline_ms.checked_sub(limit_ms as i64)
}

/// Rule — The first child lease takes the next fence of the Agent, and only while that fence fits the stored width.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures first_child_fence_rule(current, next)))]
pub fn first_child_fence(current: u64) -> Option<u64> {
    if current < i64::MAX as u64 {
        Some(current + 1)
    } else {
        None
    }
}

/// Rule — A stored fence counts only when it is positive.
#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures stored_operation_fence_rule(stored, fence)))]
pub fn stored_operation_fence(stored: Option<i64>) -> Option<u64> {
    match stored {
        Some(value) if value > 0 => Some(value as u64),
        _ => None,
    }
}

/// Rule — A stored fence that is not positive is malformed, a missing one stays missing.
#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures known_fence_rule(stored, fence)))]
pub fn known_fence(stored: StoredValue<i64>) -> StoredValue<u64> {
    match stored {
        StoredValue::Absent => StoredValue::Absent,
        StoredValue::Malformed => StoredValue::Malformed,
        StoredValue::Present(value) => match stored_operation_fence(Some(value)) {
            Some(fence) => StoredValue::Present(fence),
            None => StoredValue::Malformed,
        },
    }
}

/// Rule — An envelope with the fence alone is the trace of a settled writer and holds no lease.
#[cfg_attr(verus_keep_ghost, verus_spec(alone => ensures fence_only_envelope_rule(fields, alone)))]
pub fn fence_only_envelope(fields: usize) -> bool {
    fields == 1
}

/// Rule — A lease is settled exactly when the settled operation names it at the same fence.
#[cfg_attr(verus_keep_ghost, verus_spec(done => ensures settled_child_lease_rule(settled_operation, settled_fence, operation, fence, done)))]
pub fn settled_child_lease(
    settled_operation: Option<&str>,
    settled_fence: Option<u64>,
    operation: &str,
    fence: u64,
) -> bool {
    match (settled_operation, settled_fence) {
        (Some(settled), Some(at)) => settled == operation && at == fence,
        _ => false,
    }
}

/// Rule — Every changing status keeps the Agent on the work index, and Ready only with a pending Skill that has an origin.
#[cfg_attr(verus_keep_ghost, verus_spec(pending => ensures agent_work_pending_rule(status, skill_with_origin, pending)))]
pub fn agent_work_pending(status: AgentStatus, skill_with_origin: bool) -> bool {
    match status {
        AgentStatus::Starting
        | AgentStatus::Stopping
        | AgentStatus::Restarting
        | AgentStatus::Deleting => true,
        AgentStatus::Ready => skill_with_origin,
        _ => false,
    }
}
