use cma_core_store::agent_capacity_recovery::checkpoint_source::{
    recovery_checkpoint_proved, recovery_checkpoint_required, recovery_checkpoint_turn_precedes,
};
use cma_sandbox_domain::status::AgentStatus;

#[test]
fn checkpoint_is_required_only_for_a_failed_status_change() {
    assert!(recovery_checkpoint_required(Some(AgentStatus::Failed)));
    assert!(!recovery_checkpoint_required(Some(AgentStatus::Restarting)));
    assert!(!recovery_checkpoint_required(None));
}

#[test]
fn checkpoint_predecessor_requires_a_positive_earlier_turn() {
    assert!(!recovery_checkpoint_turn_precedes(0, 9));
    assert!(recovery_checkpoint_turn_precedes(8, 9));
    assert!(!recovery_checkpoint_turn_precedes(9, 9));
    assert!(!recovery_checkpoint_turn_precedes(10, 9));
}

#[test]
fn a_checkpoint_needs_its_anchor_its_agent_and_an_earlier_turn() {
    assert!(recovery_checkpoint_proved(true, || true, 8, 9));
    assert!(!recovery_checkpoint_proved(true, || false, 8, 9));
    assert!(!recovery_checkpoint_proved(true, || true, 9, 9));
    // Without its anchor the checkpoint is not compared with the Agent.
    let asked = || panic!("the Agent is asked for after the anchor");
    assert!(!recovery_checkpoint_proved(false, asked, 8, 9));
}
