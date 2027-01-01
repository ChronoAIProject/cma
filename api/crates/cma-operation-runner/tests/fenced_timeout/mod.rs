use cma_operation_runner::fenced_timeout::rollback_phase;

#[test]
fn rollback_phase_admits_fencing_only() {
    use cma_sandbox_domain::lease::OpExecPhase;
    assert!(rollback_phase(OpExecPhase::FencingRollback));
    assert!(!rollback_phase(OpExecPhase::Executing));
}
