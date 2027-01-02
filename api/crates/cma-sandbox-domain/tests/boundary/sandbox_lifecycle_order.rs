use std::cell::RefCell;

use cma_sandbox_domain::{
    sandbox_lifecycle_order::{sandbox_lifecycle_order, SandboxLifecycleStage::*},
    validation_stage_order::validation_stage_order,
};

#[test]
fn lifecycle_tests_each_original_stage_before_the_first_refusal() {
    let all = [
        HomeRestore,
        RetirementArchive,
        ImageOrigin,
        CustomRuntime,
        SuspendedRuntime,
        FailedProvision,
        UnpublishedRecovery,
        RecoveryAttempt,
        RuntimeUpdate,
        Interruption,
        BackgroundCheckpoint,
        HomeRecovery,
        RetainedHome,
        CaptureStamp,
        CheckpointHistory,
        Rotation,
        Pause,
    ];
    for (index, stop) in all.iter().copied().enumerate() {
        let visited = RefCell::new(Vec::new());
        let result = sandbox_lifecycle_order(|actual| {
            visited.borrow_mut().push(actual);
            if actual == stop {
                Err(actual)
            } else {
                Ok(())
            }
        });
        assert_eq!(result, Err(stop));
        assert_eq!(visited.into_inner(), all[..=index]);
    }
}

#[test]
fn generic_validation_order_preserves_empty_and_first_refusal() {
    assert_eq!(
        validation_stage_order::<u8, u8>(&[], |_| panic!("empty sequence")),
        Ok(()),
    );
    let visited = RefCell::new(Vec::new());
    assert_eq!(
        validation_stage_order(&[1_u8, 2, 3, 4], |stage| {
            visited.borrow_mut().push(stage);
            if stage > 1 {
                Err(stage)
            } else {
                Ok(())
            }
        }),
        Err(2)
    );
    assert_eq!(visited.into_inner(), [1, 2]);
}
