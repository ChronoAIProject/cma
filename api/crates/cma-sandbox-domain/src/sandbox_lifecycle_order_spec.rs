use crate::validation_stage_order::{ordered_validation_has_one_answer, stage_refused, validation_result};

verus! {

pub open spec fn sandbox_lifecycle_stages() -> Seq<SandboxLifecycleStage> {
    use SandboxLifecycleStage::*;
    seq![HomeRestore, RetirementArchive, ImageOrigin, CustomRuntime, SuspendedRuntime,
        FailedProvision, UnpublishedRecovery, RecoveryAttempt, RuntimeUpdate, Interruption,
        BackgroundCheckpoint, HomeRecovery, RetainedHome, CaptureStamp,
        CheckpointHistory, Rotation, Pause]
}

#[verifier::prophetic]
pub open spec fn sandbox_lifecycle_has_one_answer<E, F: Fn(SandboxLifecycleStage) -> Result<(), E>>(
    check: F,
) -> bool {
    ordered_validation_has_one_answer(sandbox_lifecycle_stages(), check)
}

#[verifier::prophetic]
pub open spec fn sandbox_lifecycle_order_result<E, F: Fn(SandboxLifecycleStage) -> Result<(), E>>(
    check: F, result: Result<(), E>,
) -> bool {
    let stages = sandbox_lifecycle_stages();
    match result {
        Ok(()) => validation_result(stages, check, result),
        Err(error) => exists |stop: int| #[trigger] stage_refused(stages, check, stop, error),
    }
}

}
