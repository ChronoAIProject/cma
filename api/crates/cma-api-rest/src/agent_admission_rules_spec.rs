verus! {

pub open spec fn agent_receipt_step_rule<S, C, R, T, A>(
    observed: Result<IdempotencyGuard<S, C, R>, R>,
    submission: Option<T>,
    authority: Option<A>,
    result: AgentReceiptStep<IdempotencyGuard<S, C, R>, R, T, A>,
) -> bool {
    let prior_response = match observed {
        Err(response) | Ok(IdempotencyGuard::Replay(response)) => Some(response),
        _ => None,
    };
    match result {
        AgentReceiptStep::Continue(guard) => prior_response.is_none() && observed == Ok(guard),
        AgentReceiptStep::Return(response) => prior_response == Some(response) && submission.is_none(),
        AgentReceiptStep::Reauthorize(response, original) =>
            prior_response == Some(response) && submission == Some(original) && authority.is_none(),
        AgentReceiptStep::Refence(response, original, previous) =>
            prior_response == Some(response) && submission == Some(original)
            && authority == Some(previous),
    }
}

pub open spec fn agent_command_step_rule<S, C, R, T, E>(
    guard: IdempotencyGuard<S, C, R>,
    decoded: Result<T, E>,
    result: AgentCommandStep<IdempotencyGuard<S, C, R>, T, E>,
) -> bool {
    match result {
        AgentCommandStep::Execute(original, command) => original == guard && decoded == Ok(command),
        AgentCommandStep::ReturnFence(problem) =>
            decoded.is_err() && guard == IdempotencyGuard::Fenced(problem),
        AgentCommandStep::FinishDecodeRefusal(original, error) =>
            !(guard is Fenced) && original == guard && decoded == Err(error),
    }
}

pub open spec fn agent_lookup_before_admit_rule<S, C, R>(
    guard: &IdempotencyGuard<S, C, R>, result: bool,
) -> bool {
    &&& (result ==> guard is Acquired)
    &&& (if let IdempotencyGuard::Acquired { replaced_expired, .. } = guard {
        result == *replaced_expired
    } else {
        true
    })
}

}
