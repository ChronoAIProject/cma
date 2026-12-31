use cma_core_store::agent_capacity_recovery::{
    receipt_read::{recovery_receipt_event, recovery_receipt_step},
    result_rules::ResultPhase,
};

#[test]
fn admission_uses_original_and_other_revisions_use_exact_step() {
    assert_eq!(recovery_receipt_step(1), None);
    for revision in [0, 2, 40, u64::MAX] {
        assert_eq!(recovery_receipt_step(revision), Some(revision));
    }
}

#[test]
fn completed_work_reads_only_its_retained_sequence() {
    assert_eq!(recovery_receipt_event(ResultPhase::Completed, 40), Some(40));
    for phase in [
        ResultPhase::Admitted,
        ResultPhase::Attaching,
        ResultPhase::Superseded,
    ] {
        assert_eq!(recovery_receipt_event(phase, 40), None);
    }
}
