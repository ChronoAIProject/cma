//! First-refusal order across the actual persisted Sandbox validators.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_validation_order_spec.rs");

use crate::validation_stage_order::validation_stage_order;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SandboxValidationStage {
    Header,
    RetirementRecovery,
    CredentialAndWork,
    ServiceAccess,
    Lifecycle,
    RuntimeGeneration,
    CheckpointCapture,
    Tail,
}

// Rule — Run the original aggregate validators in order and return the first exact refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires sandbox_validation_has_one_answer(check),
    ensures sandbox_validation_order_result(check, result),
))]
pub fn sandbox_validation_order<E>(
    check: impl Fn(SandboxValidationStage) -> Result<(), E>,
) -> Result<(), E> {
    use SandboxValidationStage::*;
    let stages = [
        Header,
        RetirementRecovery,
        CredentialAndWork,
        ServiceAccess,
        Lifecycle,
        RuntimeGeneration,
        CheckpointCapture,
        Tail,
    ];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(stages@ == sandbox_validation_stages());
        assert forall |i: int| 0 <= i < stages.len()
            implies #[trigger] stage_has_one_answer(check, stages@[i]) by {
            assert(sandbox_stage_has_one_answer(check, stages@[i]));
        }
        assert(ordered_validation_has_one_answer(stages@, check));
    }
    let result = validation_stage_order(&stages, check);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        if result is Err {
            let error = result->Err_0;
            let stop = choose |i: int| #[trigger] stage_refused(stages@, check, i, error);
            assert(sandbox_stage_refused(check, stop, error));
        }
    }
    result
}
