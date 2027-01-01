verus! {

pub open spec fn begins_checkpoint_capture_rule(
    capturing: bool, next_captures: bool, begins: bool,
) -> bool {
    !begins == (capturing || !next_captures)
}

pub open spec fn written_capture_fence_rule(stored: Option<i64>, fence: Option<i64>) -> bool {
    &&& fence is Some == (stored matches Some(value) && value > 0)
    &&& fence is Some ==> fence == stored
}

pub open spec fn receipt_database_matches_rule(recorded: &str, current: &str, same: bool) -> bool {
    same == (recorded@ == current@)
}

#[verifier::prophetic]
pub open spec fn captured_child_confirmed_rule<C, F: FnOnce(C, C) -> bool>(
    actual: C, recorded: C, same: F, stored: Option<i64>, fence: i64, confirmed: bool,
) -> bool {
    if confirmed {
        stored == Some(fence) && same.ensures((actual, recorded), true)
    } else {
        stored != Some(fence) || same.ensures((actual, recorded), false)
    }
}

#[verifier::prophetic]
pub open spec fn captured_agent_confirmed_rule<
    A, S, R, E, F: FnOnce(A, A) -> bool, G: FnOnce() -> Result<S, E>, H: FnOnce(S, R) -> bool,
>(
    actual: A, recorded: CapturedRecord<A, R>, same_agent: F, source: G, same_source: H,
    stored: Option<i64>, confirmed: Result<bool, E>,
) -> bool {
    let kept = same_agent.ensures((actual, recorded.agent), true);
    let bound = |answer: bool| exists|found: S| #[trigger] source.ensures((), Ok::<S, E>(found))
        && same_source.ensures((found, recorded.source), answer);
    match confirmed {
        Ok(true) => kept && bound(true) && stored == Some(recorded.fence),
        Ok(false) => same_agent.ensures((actual, recorded.agent), false)
            || (kept && (bound(false) || (bound(true) && stored != Some(recorded.fence)))),
        Err(error) => kept && source.ensures((), Err::<S, E>(error)),
    }
}

/// The Agent has one comparison. Only for the same one, the source has one reading and that reading one comparison.
#[verifier::prophetic]
pub open spec fn captured_agent_answers<
    A, S, R, E, F: FnOnce(A, A) -> bool, G: FnOnce() -> Result<S, E>, H: FnOnce(S, R) -> bool,
>(actual: A, recorded: CapturedRecord<A, R>, same_agent: F, source: G, same_source: H) -> bool {
    &&& crate::rules::answers_one_result_for(same_agent, actual, recorded.agent)
    &&& same_agent.ensures((actual, recorded.agent), true) ==> {
        &&& crate::rules::answers_one_result(source)
        &&& forall|found: S| #[trigger] source.ensures((), Ok::<S, E>(found))
            ==> crate::rules::answers_one_result_for(same_source, found, recorded.source)
    }
}

} // verus!
