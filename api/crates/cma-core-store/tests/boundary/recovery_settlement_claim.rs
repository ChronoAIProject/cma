use cma_core_store::{
    agent_access_requests::worker_rules::next_claim_revision,
    agent_capacity_recovery::{
        result_rules::ResultPhase, settlement_claim::recovery_claim_is_terminal,
    },
};

#[test]
fn claim_preserves_completed_and_superseded_work() {
    assert!(recovery_claim_is_terminal(ResultPhase::Completed));
    assert!(recovery_claim_is_terminal(ResultPhase::Superseded));
    assert!(!recovery_claim_is_terminal(ResultPhase::Admitted));
    assert!(!recovery_claim_is_terminal(ResultPhase::Attaching));
    assert_eq!(next_claim_revision(7), Some(8));
    assert_eq!(next_claim_revision(u64::MAX), None);
}
