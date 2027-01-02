verus! {

#[verifier::prophetic]
pub open spec fn stage_has_one_answer<S, E, F: Fn(S) -> Result<(), E>>(check: F, stage: S) -> bool {
    &&& check.requires((stage,))
    &&& exists |answer: Result<(), E>| #[trigger] check.ensures((stage,), answer)
    &&& forall |one: Result<(), E>, other: Result<(), E>|
        #[trigger] check.ensures((stage,), one) && #[trigger] check.ensures((stage,), other) ==> one == other
}

#[verifier::prophetic]
pub open spec fn ordered_validation_has_one_answer<S, E, F: Fn(S) -> Result<(), E>>(
    stages: Seq<S>, check: F,
) -> bool {
    forall |i: int| 0 <= i < stages.len() ==> #[trigger] stage_has_one_answer(check, stages[i])
}

#[verifier::prophetic]
pub open spec fn stage_succeeded<S, E, F: Fn(S) -> Result<(), E>>(check: F, stage: S) -> bool {
    exists |answer: Result<(), E>| #[trigger] check.ensures((stage,), answer) && answer is Ok
}

#[verifier::prophetic]
pub open spec fn stage_refused<S, E, F: Fn(S) -> Result<(), E>>(
    stages: Seq<S>, check: F, stop: int, error: E,
) -> bool {
    &&& 0 <= stop < stages.len()
    &&& check.ensures((stages[stop],), Err(error))
    &&& forall |i: int| 0 <= i < stop ==> #[trigger] stage_succeeded(check, stages[i])
}

#[verifier::prophetic]
pub open spec fn validation_result<S, E, F: Fn(S) -> Result<(), E>>(
    stages: Seq<S>, check: F, result: Result<(), E>,
) -> bool {
    match result {
        Ok(()) => forall |i: int| 0 <= i < stages.len() ==> #[trigger] stage_succeeded(check, stages[i]),
        Err(error) => exists |stop: int| #[trigger] stage_refused(stages, check, stop, error),
    }
}

}
