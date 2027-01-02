//! First-refusal order across the actual persisted Sandbox validators.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_validation_order_spec.rs");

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
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= stages.len(),
            stages@ == sandbox_validation_stages(),
            sandbox_validation_has_one_answer(check),
            forall |i: int| 0 <= i < index ==> #[trigger] check.ensures((stages@[i],), Ok::<(), E>(())),
        decreases stages.len() - index,
    ))]
    while index < stages.len() {
        let stage = stages[index];
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(sandbox_stage_has_one_answer(check, stage)); }
        if let Err(error) = check(stage) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(sandbox_stage_refused(check, index as int, error));
                assert(exists |stop: int| #[trigger] sandbox_stage_refused(check, stop, error));
            }
            return Err(error);
        }
        index += 1;
    }
    Ok(())
}
