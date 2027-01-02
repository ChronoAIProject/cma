use cma_sandbox_domain::{
    sandbox_lifecycle_order::*,
    validation_stage_order::*,
};
use super::validation_stage_order_has_one_answer;
use vstd::prelude::*;

verus! {

pub open spec fn lifecycle_case(stage: SandboxLifecycleStage, refusal: u8) -> Result<(), u8> {
    match stage {
        SandboxLifecycleStage::HomeRestore => Err(refusal),
        SandboxLifecycleStage::Pause => Err(255),
        _ => Ok(()),
    }
}

pub fn check_sandbox_lifecycle_order(refusal: u8) {
    let check = |stage: SandboxLifecycleStage| -> (checked: Result<(), u8>)
        ensures checked == lifecycle_case(stage, refusal)
    {
        match stage {
            SandboxLifecycleStage::HomeRestore => Err(refusal),
            SandboxLifecycleStage::Pause => Err(255),
            _ => Ok(()),
        }
    };
    let ghost stages = sandbox_lifecycle_stages();
    proof {
        assert forall |index: int| 0 <= index < stages.len()
            implies #[trigger] stage_has_one_answer(check, stages[index]) by {
            assert(check.requires((stages[index],)));
            assert(check.ensures((stages[index],), lifecycle_case(stages[index], refusal)));
        }
        assert(sandbox_lifecycle_has_one_answer(check));
    }
    let result = sandbox_lifecycle_order(check);
    proof {
        assert(check.ensures((stages[0],), Err::<(), u8>(refusal)));
        assert(!stage_succeeded(check, stages[0]));
        assert(result is Ok ==> stage_succeeded(check, stages[0]));
        assert forall |error: u8, stop: int| #[trigger] stage_refused(stages, check, stop, error)
            implies error == refusal by {
            if stop == 0 {
                assert(check.ensures((stages[0],), Err::<(), u8>(error)));
            } else {
                assert(stage_succeeded(check, stages[0]));
            }
        }
    }
    assert(result == Err::<(), u8>(refusal)); // checks sandbox_lifecycle_order_result with check_sandbox_lifecycle_order in sandbox_lifecycle_order::lifecycle_tests_each_original_stage_before_the_first_refusal
}

pub proof fn sandbox_lifecycle_order_has_one_answer<E, F: Fn(SandboxLifecycleStage) -> Result<(), E>>(
    check: F, one: Result<(), E>, other: Result<(), E>,
)
    requires
        sandbox_lifecycle_has_one_answer(check),
        sandbox_lifecycle_order_result(check, one),
        sandbox_lifecycle_order_result(check, other),
    ensures one == other,
{
    let stages = sandbox_lifecycle_stages();
    validation_stage_order_has_one_answer(stages, check, one, other);
}

}
