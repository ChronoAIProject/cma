use cma_core_store::agent_capacity_recovery::{
    result_rules::ResultPhase,
    status_projection::{recovery_status_observe, recovery_status_retry_at},
};

#[test]
fn only_admitted_work_exposes_its_original_ready_time() {
    let ready_at = "2026-12-31T10:19:53Z";
    assert_eq!(
        recovery_status_retry_at(ResultPhase::Admitted, ready_at.to_owned()),
        Some(ready_at.to_owned())
    );
    for phase in [
        ResultPhase::Attaching,
        ResultPhase::Completed,
        ResultPhase::Superseded,
    ] {
        assert_eq!(recovery_status_retry_at(phase, ready_at), None);
    }
}

#[test]
fn observation_requires_flag_and_no_request() {
    assert!(recovery_status_observe::<u64>(true, None));
    assert!(!recovery_status_observe(true, Some(&7_u64)));
    assert!(!recovery_status_observe::<u64>(false, None));
    assert!(!recovery_status_observe(false, Some(&7_u64)));
}
