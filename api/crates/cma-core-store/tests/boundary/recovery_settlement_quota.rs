use cma_core_store::agent_capacity_recovery::settlement_quota::{
    recovery_needs_live_slot, recovery_workspace_quota_refusal,
};
use cma_sandbox_domain::status::AgentStatus;

#[test]
fn only_transition_into_live_consumes_capacity() {
    for next in [
        AgentStatus::Starting,
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
        AgentStatus::Paused,
    ] {
        assert!(recovery_needs_live_slot(AgentStatus::Failed, next));
        assert!(!recovery_needs_live_slot(AgentStatus::Ready, next));
    }
    for next in [
        AgentStatus::Stopping,
        AgentStatus::Stopped,
        AgentStatus::Restarting,
        AgentStatus::Deleting,
        AgentStatus::Failed,
        AgentStatus::Deleted,
    ] {
        assert!(!recovery_needs_live_slot(AgentStatus::Failed, next));
        assert!(!recovery_needs_live_slot(AgentStatus::Ready, next));
    }
}

#[test]
fn workspace_quota_refuses_at_the_inclusive_limit() {
    assert_eq!(recovery_workspace_quota_refusal(2, 3), None);
    assert_eq!(recovery_workspace_quota_refusal(3, 3), Some(3));
    assert_eq!(recovery_workspace_quota_refusal(4, 3), Some(4));
    assert_eq!(recovery_workspace_quota_refusal(0, 0), Some(0));
    assert_eq!(recovery_workspace_quota_refusal(255, 255), Some(255));
    assert_eq!(recovery_workspace_quota_refusal(u64::MAX, 255), Some(255));
}
