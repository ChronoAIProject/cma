//! Exact live and settled initial Agent Open attachment fences.

use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::AgentStatus,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
use cma_sandbox_domain::status::agent_live;
#[cfg(verus_keep_ghost)]
include!("agent_tool_open_fence_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OpenLease {
    pub kind: MajorOpKind,
    pub phase: OpExecPhase,
    pub expires_at: i64,
    pub deadline_at: i64,
    pub fence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures tool_open_live_fence_rule(status, lease, now, fence)))]
pub fn tool_open_live_fence(status: AgentStatus, lease: OpenLease, now: i64) -> Option<u64> {
    if matches!(status, AgentStatus::Starting)
        && matches!(lease.kind, MajorOpKind::StartAgent)
        && matches!(lease.phase, OpExecPhase::Executing)
        && lease.expires_at > now
        && lease.deadline_at > now
    {
        Some(lease.fence)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures tool_open_settled_fence_rule(status, has_lease, observed, requested, valid)))]
pub fn tool_open_settled_fence(
    status: AgentStatus,
    has_lease: bool,
    observed: u64,
    requested: u64,
) -> bool {
    requested > 0
        && status.is_live()
        && !matches!(status, AgentStatus::Starting)
        && !has_lease
        && observed == requested
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PendingOpenFence {
    pub allow_starting_takeover: bool,
    pub current_origin: u64,
    pub expected_origin: u64,
    pub expected_write: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures tool_open_pending_fence_rule(status, lease, now, expected, valid)))]
pub fn tool_open_pending_fence(
    status: AgentStatus,
    lease: OpenLease,
    now: i64,
    expected: PendingOpenFence,
) -> bool {
    let takeover = expected.allow_starting_takeover
        && matches!(lease.kind, MajorOpKind::StartAgent)
        && matches!(status, AgentStatus::Starting);
    let write_matches = if takeover {
        expected.expected_write <= lease.fence
    } else {
        lease.fence == expected.expected_write
    };
    matches!(lease.phase, OpExecPhase::Executing)
        && write_matches
        && expected.current_origin == expected.expected_origin
        && lease.expires_at > now
        && lease.deadline_at > now
}
