use cma_sandbox_domain::validation_stage_order::*;
use vstd::prelude::*;

verus! {

pub fn check_validation_stage_order(stages: &[u8]) {
    let check = |stage: u8| -> (answer: Result<(), u8>)
        ensures answer == Err::<(), u8>(stage)
    { Err(stage) };
    proof {
        assert forall |index: int| 0 <= index < stages.len()
            implies #[trigger] stage_has_one_answer(check, stages@[index]) by {
            assert(check.requires((stages@[index],)));
            assert(check.ensures((stages@[index],), Err::<(), u8>(stages@[index])));
        }
        assert(ordered_validation_has_one_answer(stages@, check));
    }
    let result = validation_stage_order(stages, check);
    proof {
        if stages@.len() > 0 {
            assert(check.ensures((stages@[0],), Err::<(), u8>(stages@[0])));
            assert(!stage_succeeded(check, stages@[0]));
        }
    }
    assert(stages@.len() == 0 ==> result is Ok); // checks validation_result with check_validation_stage_order in sandbox_lifecycle_order::generic_validation_order_preserves_empty_and_first_refusal
    assert(stages@.len() > 0 ==> result is Err);
}

}
