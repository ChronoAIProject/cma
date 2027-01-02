//! The validation order of a Sandbox's persisted lifecycle metadata.

use crate::validation_stage_order::validation_stage_order;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_lifecycle_order_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SandboxLifecycleStage {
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
}

// Rule — After numbered custody, run the original lifecycle validators in order and preserve the first refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires sandbox_lifecycle_has_one_answer(check),
    ensures sandbox_lifecycle_order_result(check, result),
))]
pub fn sandbox_lifecycle_order<E>(
    check: impl Fn(SandboxLifecycleStage) -> Result<(), E>,
) -> Result<(), E> {
    use SandboxLifecycleStage::*;
    let stages = [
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
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(stages@ == sandbox_lifecycle_stages()); }
    validation_stage_order(&stages, check)
}
