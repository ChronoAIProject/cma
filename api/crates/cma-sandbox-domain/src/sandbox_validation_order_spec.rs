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
    &&& check.requires((stage,))
    &&& exists |answer: Result<(), E>| #[trigger] check.ensures((stage,), answer)
    &&& forall |one: Result<(), E>, other: Result<(), E>|
        #[trigger] check.ensures((stage,), one) && #[trigger] check.ensures((stage,), other) ==> one == other
}

#[verifier::prophetic]
pub open spec fn sandbox_validation_has_one_answer<E, F: Fn(SandboxValidationStage) -> Result<(), E>>(check: F) -> bool {
    forall |stage: SandboxValidationStage| #[trigger] sandbox_stage_has_one_answer(check, stage)
}

#[verifier::prophetic]
pub open spec fn sandbox_stage_refused<E, F: Fn(SandboxValidationStage) -> Result<(), E>>(
    check: F, stop: int, error: E,
) -> bool {
    let stages = sandbox_validation_stages();
    &&& 0 <= stop < stages.len()
    &&& check.ensures((stages[stop],), Err(error))
    &&& forall |i: int| 0 <= i < stop ==> #[trigger] check.ensures((stages[i],), Ok::<(), E>(()))
}

#[verifier::prophetic]
pub open spec fn sandbox_validation_order_result<E, F: Fn(SandboxValidationStage) -> Result<(), E>>(
    check: F, result: Result<(), E>,
) -> bool {
    let stages = sandbox_validation_stages();
    match result {
        Ok(()) => forall |i: int| 0 <= i < stages.len() ==> #[trigger] check.ensures((stages[i],), Ok::<(), E>(())),
        Err(error) => exists |stop: int| #[trigger] sandbox_stage_refused(check, stop, error),
    }
}

}
