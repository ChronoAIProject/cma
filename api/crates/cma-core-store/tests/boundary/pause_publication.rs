use cma_core_store::sandbox_transactions::pause_publication::{
    can_publish_pause, PauseAgentObservation,
};
use cma_sandbox_domain::status::AgentStatus;

#[test]
fn every_agent_must_be_eligible_for_pause_publication() {
    let mut agents = [
        PauseAgentObservation {
            sandbox: "sandbox-a",
            owner: "owner-a",
            status: AgentStatus::Starting,
            has_active_turn: false,
            has_turn_timeout: false,
        },
        PauseAgentObservation {
            sandbox: "sandbox-a",
            owner: "owner-a",
            status: AgentStatus::Paused,
            has_active_turn: false,
            has_turn_timeout: false,
        },
    ];
    assert!(can_publish_pause("sandbox-a", "owner-a", &[]));
    assert!(can_publish_pause("sandbox-a", "owner-a", &agents));
    for status in [
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
    ] {
        agents[1].status = status;
        assert!(!can_publish_pause("sandbox-a", "owner-a", &agents));
    }
    agents[1].status = AgentStatus::Stopped;
    assert!(can_publish_pause("sandbox-a", "owner-a", &agents));
    agents[1].has_turn_timeout = true;
    assert!(!can_publish_pause("sandbox-a", "owner-a", &agents));
    agents[1].has_turn_timeout = false;
    agents[1].has_active_turn = true;
    assert!(!can_publish_pause("sandbox-a", "owner-a", &agents));
    agents[1].has_active_turn = false;
    agents[1].owner = "owner-b";
    assert!(!can_publish_pause("sandbox-a", "owner-a", &agents));
    agents[1].owner = "owner-a";
    agents[1].sandbox = "sandbox-b";
    assert!(!can_publish_pause("sandbox-a", "owner-a", &agents));
}
