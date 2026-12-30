use cma_core_store::sandbox_storage::retirement_child_fence::rules::{
    child_fence_step, FenceObservation, FenceStep,
};

#[test]
fn requires_the_same_session_parent_observation_after_unmatched_writes() {
    assert!(matches!(
        child_fence_step(FenceObservation::WriteMatched(1)),
        FenceStep::Allow
    ));
    for count in [0, 2, u64::MAX] {
        assert!(matches!(
            child_fence_step(FenceObservation::WriteMatched(count)),
            FenceStep::ReadParent
        ));
    }
    assert!(matches!(
        child_fence_step(FenceObservation::ParentPresent(false)),
        FenceStep::Allow
    ));
    assert!(matches!(
        child_fence_step(FenceObservation::ParentPresent(true)),
        FenceStep::Refuse
    ));
}
