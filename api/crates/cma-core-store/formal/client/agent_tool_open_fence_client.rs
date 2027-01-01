use cma_core_store::agent_tool_open_fence::{
    tool_open_live_fence, tool_open_pending_fence, tool_open_settled_fence, OpenLease,
    PendingOpenFence,
};
use cma_sandbox_domain::{lease::{MajorOpKind, OpExecPhase}, status::AgentStatus};
use vstd::prelude::*;

verus! {

fn live_fence_requires_start_execution_and_both_times() {
    let lease = OpenLease { kind: MajorOpKind::StartAgent, phase: OpExecPhase::Executing,
        expires_at: 12, deadline_at: 13, fence: 19 };
    let live = tool_open_live_fence(AgentStatus::Starting, lease, 11);
    let expired = tool_open_live_fence(AgentStatus::Starting, lease, 12);
    let at_deadline = tool_open_live_fence(AgentStatus::Starting, OpenLease { deadline_at: 11, ..lease }, 11);
    let stale_phase = tool_open_live_fence(AgentStatus::Starting, OpenLease { phase: OpExecPhase::FencingRollback, ..lease }, 11);
    let ghost expected = live == Some(19u64) && expired is None && at_deadline is None && stale_phase is None;
    assert(expected); // checks tool_open_live_fence_rule with agent_tool_open_fence_client::live_fence_requires_start_execution_and_both_times in agent_tool_open_fence::live_start_requires_current_execution_and_both_bounds
}

fn settled_fence_requires_exact_positive_current_fence() {
    let matching = tool_open_settled_fence(AgentStatus::Ready, false, 17, 17);
    let replaced = tool_open_settled_fence(AgentStatus::Ready, false, 17, 16);
    let leased = tool_open_settled_fence(AgentStatus::Ready, true, 17, 17);
    let initial = tool_open_settled_fence(AgentStatus::Starting, false, 17, 17);
    let zero = tool_open_settled_fence(AgentStatus::Ready, false, 0, 0);
    assert(matching && !replaced && !leased && !initial && !zero); // checks tool_open_settled_fence_rule with agent_tool_open_fence_client::settled_fence_requires_exact_positive_current_fence in agent_tool_open_fence::settled_fence_binds_original_positive_generation
}

fn pending_takeover_keeps_original_origin_and_bounds() {
    let lease = OpenLease { kind: MajorOpKind::StartAgent, phase: OpExecPhase::Executing,
        expires_at: 12, deadline_at: 13, fence: 19 };
    let expected = PendingOpenFence { allow_starting_takeover: true, current_origin: 17,
        expected_origin: 17, expected_write: 18 };
    let takeover = tool_open_pending_fence(AgentStatus::Starting, lease, 11, expected);
    let ordinary = tool_open_pending_fence(AgentStatus::Starting, lease, 11,
        PendingOpenFence { allow_starting_takeover: false, ..expected });
    let restarting = tool_open_pending_fence(AgentStatus::Restarting, lease, 11, expected);
    let wrong_origin = tool_open_pending_fence(AgentStatus::Starting, lease, 11,
        PendingOpenFence { expected_origin: 16, ..expected });
    let expired = tool_open_pending_fence(AgentStatus::Starting, lease, 12, expected);
    assert(takeover && !ordinary && !restarting && !wrong_origin && !expired); // checks tool_open_pending_fence_rule with agent_tool_open_fence_client::pending_takeover_keeps_original_origin_and_bounds in agent_tool_open_fence::pending_fence_preserves_the_narrow_starting_takeover
}

}
