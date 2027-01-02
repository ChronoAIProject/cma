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
    assert((stages@.len() == 0 ==> result is Ok) && (stages@.len() > 0 ==> result is Err)); // checks validation_result with check_validation_stage_order in sandbox_lifecycle_order::generic_validation_order_preserves_empty_and_first_refusal
}

proof fn a_refusal_cannot_also_succeed<S, E, F: Fn(S) -> Result<(), E>>(
    stage: S, check: F, refusal: E,
)
    requires
        stage_has_one_answer(check, stage),
        check.ensures((stage,), Err::<(), E>(refusal)),
    ensures !stage_succeeded(check, stage),
{
    if stage_succeeded(check, stage) {
        let accepted = choose |answer: Result<(), E>|
            #[trigger] check.ensures((stage,), answer) && answer is Ok;
        assert(accepted == Err::<(), E>(refusal));
    }
}

pub proof fn validation_stage_order_has_one_answer<S, E, F: Fn(S) -> Result<(), E>>(
    stages: Seq<S>, check: F, one: Result<(), E>, other: Result<(), E>,
)
    requires
        ordered_validation_has_one_answer(stages, check),
        validation_result(stages, check, one),
        validation_result(stages, check, other),
    ensures one == other,
{
    if one is Ok && other is Ok {
        assert(one->Ok_0 == other->Ok_0);
        assert(one == other);
        return;
    }
    if one is Ok {
        let refusal = other->Err_0;
        let stop = choose |index: int| #[trigger] stage_refused(stages, check, index, refusal);
        assert(stage_has_one_answer(check, stages[stop]));
        a_refusal_cannot_also_succeed(stages[stop], check, refusal);
        assert(stage_succeeded(check, stages[stop]));
        return;
    }
    if other is Ok {
        let refusal = one->Err_0;
        let stop = choose |index: int| #[trigger] stage_refused(stages, check, index, refusal);
        assert(stage_has_one_answer(check, stages[stop]));
        a_refusal_cannot_also_succeed(stages[stop], check, refusal);
        assert(stage_succeeded(check, stages[stop]));
        return;
    }

    let first = one->Err_0;
    let second = other->Err_0;
    let a = choose |index: int| #[trigger] stage_refused(stages, check, index, first);
    let b = choose |index: int| #[trigger] stage_refused(stages, check, index, second);
    if a < b {
        assert(stage_has_one_answer(check, stages[a]));
        a_refusal_cannot_also_succeed(stages[a], check, first);
        assert(stage_succeeded(check, stages[a]));
    } else if b < a {
        assert(stage_has_one_answer(check, stages[b]));
        a_refusal_cannot_also_succeed(stages[b], check, second);
        assert(stage_succeeded(check, stages[b]));
    } else {
        assert(stage_has_one_answer(check, stages[a]));
        assert(check.ensures((stages[a],), Err::<(), E>(first)));
        assert(check.ensures((stages[a],), Err::<(), E>(second)));
        assert(first == second);
        assert(one == other);
    }
}

}
