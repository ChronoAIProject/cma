use cma_sandbox_ops::agent_worker::ownership_pacing_rules::*;

#[test]
fn handoff_preserves_work_and_background_finality() {
    assert_eq!(
        ownership_finish_plan(OwnershipObservation::InProgress),
        None
    );
    assert_eq!(
        ownership_finish_plan(OwnershipObservation::Failed),
        Some(OwnershipFinishPlan::DetachThenBackgroundHandoff)
    );
    for settled in [
        OwnershipObservation::Missing,
        OwnershipObservation::Deleted,
        OwnershipObservation::Stopped,
    ] {
        assert_eq!(
            ownership_finish_plan(settled),
            Some(OwnershipFinishPlan::DetachThenHandoff)
        );
    }
}

#[test]
fn defer_only_background_work_without_control_intent() {
    assert!(allows_background_ownership_delay(true, false, false));
    assert!(!allows_background_ownership_delay(true, true, false));
    assert!(!allows_background_ownership_delay(true, false, true));
    assert!(!allows_background_ownership_delay(false, false, false));
}
