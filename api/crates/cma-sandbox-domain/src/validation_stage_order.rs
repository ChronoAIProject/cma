//! Return the original error from the first unsuccessful validation stage.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("validation_stage_order_spec.rs");

// Rule — Evaluate every supplied stage in order until one returns its exact refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires ordered_validation_has_one_answer(stages@, check),
    ensures validation_result(stages@, check, result),
))]
pub fn validation_stage_order<S: Copy, E>(
    stages: &[S],
    check: impl Fn(S) -> Result<(), E>,
) -> Result<(), E> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= stages.len(),
            ordered_validation_has_one_answer(stages@, check),
            forall |i: int| 0 <= i < index ==> #[trigger] check.ensures((stages@[i],), Ok::<(), E>(())),
        decreases stages.len() - index,
    ))]
    while index < stages.len() {
        let stage = stages[index];
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(stage_has_one_answer(check, stage)); }
        let checked = check(stage);
        if let Err(error) = checked {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(stage_refused(stages@, check, index as int, error));
                assert(exists |stop: int| #[trigger] stage_refused(stages@, check, stop, error));
            }
            return Err(error);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(checked == Ok::<(), E>(()));
            assert(stage == stages@[index as int]);
            assert(check.ensures((stages@[index as int],), Ok::<(), E>(())));
            assert forall |i: int| 0 <= i <= index
                implies #[trigger] check.ensures((stages@[i],), Ok::<(), E>(())) by {}
        }
        index += 1;
    }
    Ok(())
}
