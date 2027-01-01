verus! {

pub open spec fn activity_capture_agent_rule<T>(live: bool, input: T, selected: Option<T>) -> bool {
    &&& (selected is Some) <==> live
    &&& selected matches Some(agent) ==> agent == input
}

/// Only a captured Agent is compared. The comparison then has one answer.
#[verifier::prophetic]
pub open spec fn captured_activity_answers<'a, A, E, F: Fn(&'a A, &'a A) -> bool>(
    observed: Option<&'a (A, E)>, agent: &'a A, equal: F,
) -> bool {
    match observed {
        None => true,
        Some((captured, _)) => crate::rules::answers_one_result_for(equal, captured, agent),
    }
}

#[verifier::prophetic]
pub open spec fn scoped_activity_rule<'a, A, E, F: Fn(&'a A, &'a A) -> bool>(
    observed: Option<&'a (A, E)>, agent: &'a A, equal: F, result: Result<Option<&'a E>, ChangedAgent>,
) -> bool {
    match observed {
        None => result == Ok(None),
        Some((captured, entry)) => exists |same: bool|
            #[trigger] equal.ensures((captured, agent), same)
                && result == if same { Ok(Some(entry)) } else { Err(ChangedAgent) },
    }
}

}
