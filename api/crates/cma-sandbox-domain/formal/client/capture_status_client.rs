use cma_sandbox_domain::status::{AgentStatus, WorkspaceStatus};
use cma_sandbox_domain::store::runtime_activity::{
    capture_agent_active, capture_sandbox_active, capture_workspace_active,
};
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {

pub fn check_capture_sandbox(status: SandboxStatus, in_flight: bool, parked: bool) {
    let starting = capture_sandbox_active(SandboxStatus::Provisioning, false, false);
    let intercepted = capture_sandbox_active(SandboxStatus::Provisioning, false, true);
    let idle = capture_sandbox_active(SandboxStatus::Active, false, false);
    assert(starting && !intercepted && !idle); // checks capture_sandbox_rule with capture_status_client::check_capture_sandbox in store_cases::activity_capture_distinguishes_retained_and_pending_work
    let result = capture_sandbox_active(status, in_flight, parked);
    assert(parked ==> !result);
    assert(in_flight && !parked ==> result);
    assert(!in_flight && !parked ==> (result <==> status is Provisioning || status is Pausing || status is Reviving || status is Rotating || status is Retiring));
}

pub fn check_capture_workspace(status: WorkspaceStatus, leased: bool) {
    let ready = capture_workspace_active(WorkspaceStatus::Ready, false);
    let leased_ready = capture_workspace_active(WorkspaceStatus::Ready, true);
    let removing = capture_workspace_active(WorkspaceStatus::Removing, false);
    assert(!ready && leased_ready && removing); // checks capture_workspace_rule with capture_status_client::check_capture_workspace in store_cases::activity_capture_distinguishes_retained_and_pending_work
    let busy = capture_workspace_active(status, leased);
    assert(busy <==> leased || status is Preparing || status is Removing);
}

pub fn check_capture_agent(
    status: AgentStatus, settled: bool, queued: usize, turn: Option<u64>, blocked: bool,
    deleted_at: Option<&str>, debt: usize,
) {
    let historical = capture_agent_active(AgentStatus::Deleted, true, 0, Some(1), false, Some("t"), 0);
    let pending = capture_agent_active(AgentStatus::Deleted, true, 0, Some(1), false, Some("t"), 1);
    assert(!historical && pending); // checks capture_agent_rule with capture_status_client::check_capture_agent in store_cases::activity_capture_distinguishes_retained_and_pending_work
    let waiting = capture_agent_active(AgentStatus::WaitingApproval, true, 0, None, false, None, 0);
    let paused = capture_agent_active(AgentStatus::Paused, true, 0, None, false, None, 0);
    assert(waiting && !paused);
    let busy = capture_agent_active(status, settled, queued, turn, blocked, deleted_at, debt);
    assert(!busy ==> settled && queued == 0 && !blocked);
    assert(!busy && status is Deleted ==> deleted_at is Some && debt == 0);
    assert(!busy && !(status is Deleted) ==> turn is None);
}

}
