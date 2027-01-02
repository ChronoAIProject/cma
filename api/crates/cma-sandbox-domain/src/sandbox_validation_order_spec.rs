use crate::validation_stage_order::{
    validation_result, stage_refused, stage_has_one_answer, ordered_validation_has_one_answer, stage_succeeded,
};

verus! {

pub open spec fn sandbox_validation_stages() -> Seq<SandboxValidationStage> {
    use SandboxValidationStage::*;
    seq![Header, RetirementRecovery, CredentialAndWork, ServiceAccess, Lifecycle,
        RuntimeGeneration, CheckpointCapture, Tail]
}

#[verifier::prophetic]
pub open spec fn sandbox_stage_has_one_answer<E, F: Fn(SandboxValidationStage) -> Result<(), E>>(
    check: F, stage: SandboxValidationStage,
) -> bool {
    stage_has_one_answer(check, stage)
}

#[verifier::prophetic]
pub open spec fn sandbox_validation_has_one_answer<E, F: Fn(SandboxValidationStage) -> Result<(), E>>(check: F) -> bool {
    forall |stage: SandboxValidationStage| #[trigger] sandbox_stage_has_one_answer(check, stage)
}

#[verifier::prophetic]
pub open spec fn sandbox_stage_refused<E, F: Fn(SandboxValidationStage) -> Result<(), E>>(
    check: F, stop: int, error: E,
) -> bool {
    stage_refused(sandbox_validation_stages(), check, stop, error)
}

#[verifier::prophetic]
pub open spec fn sandbox_validation_order_result<E, F: Fn(SandboxValidationStage) -> Result<(), E>>(
    check: F, result: Result<(), E>,
) -> bool {
    match result {
        Ok(()) => validation_result(sandbox_validation_stages(), check, result),
        Err(error) => exists |stop: int| #[trigger] sandbox_stage_refused(check, stop, error),
    }
}

}
