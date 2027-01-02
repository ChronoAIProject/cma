use cma_sandbox_domain::{sandbox_validation_order::*, validation_stage_order::*};
use super::validation_stage_order_has_one_answer;
use vstd::prelude::*;

verus! {

pub open spec fn example_stage(stage: SandboxValidationStage, refusal: u8) -> Result<(), u8> {
    match stage {
        SandboxValidationStage::Header => Err(refusal),
        SandboxValidationStage::Tail => Err(255),
        _ => Ok(()),
    }
}

pub fn check_sandbox_validation_order(refusal: u8) {
    let check = |stage: SandboxValidationStage| -> (checked: Result<(), u8>)
        ensures checked == example_stage(stage, refusal)
    {
        match stage {
            SandboxValidationStage::Header => Err(refusal),
            SandboxValidationStage::Tail => Err(255),
            _ => Ok(()),
        }
    };
    assert forall |stage: SandboxValidationStage| #[trigger] sandbox_stage_has_one_answer(check, stage) by {
        assert(check.requires((stage,)));
        assert(check.ensures((stage,), example_stage(stage, refusal)));
        assert forall |one: Result<(), u8>, other: Result<(), u8>|
            #[trigger] check.ensures((stage,), one) && #[trigger] check.ensures((stage,), other)
            implies one == other by {}
    }
    assert(sandbox_validation_has_one_answer(check));
    let result = sandbox_validation_order(check);
    proof {
        assert(sandbox_validation_stages()[0] is Header);
        assert(check.ensures((SandboxValidationStage::Header,), Err::<(), u8>(refusal)));
        assert(!stage_succeeded(check, SandboxValidationStage::Header));
        assert(result is Ok ==> stage_succeeded(check, SandboxValidationStage::Header));
        assert forall |error: u8, stop: int| #[trigger] sandbox_stage_refused(check, stop, error)
            implies error == refusal by {
            if stop == 0 {
                assert(check.ensures((SandboxValidationStage::Header,), Err::<(), u8>(error)));
            } else {
                assert(stage_succeeded(check, sandbox_validation_stages()[0]));
            }
        }
    }
    assert(result == Err::<(), u8>(refusal)); // checks sandbox_validation_order_result with check_sandbox_validation_order in sandbox_validation_order::sandbox_validation_stops_at_its_first_exact_error
}

pub proof fn sandbox_validation_order_has_one_answer<E, F: Fn(SandboxValidationStage) -> Result<(), E>>(
    check: F, one: Result<(), E>, other: Result<(), E>,
)
    requires
        sandbox_validation_has_one_answer(check),
        sandbox_validation_order_result(check, one),
        sandbox_validation_order_result(check, other),
    ensures one == other,
{
    let stages = sandbox_validation_stages();
    assert forall |i: int| 0 <= i < stages.len()
        implies #[trigger] stage_has_one_answer(check, stages[i]) by {
        assert(sandbox_stage_has_one_answer(check, stages[i]));
    }
    if one is Err {
        let refusal = one->Err_0;
        let stop = choose |i: int| #[trigger] sandbox_stage_refused(check, i, refusal);
        assert(stage_refused(stages, check, stop, refusal));
    }
    if other is Err {
        let refusal = other->Err_0;
        let stop = choose |i: int| #[trigger] sandbox_stage_refused(check, i, refusal);
        assert(stage_refused(stages, check, stop, refusal));
    }
    validation_stage_order_has_one_answer(stages, check, one, other);
}

}
