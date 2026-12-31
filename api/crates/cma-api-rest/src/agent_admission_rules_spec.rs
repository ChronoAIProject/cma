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

pub open spec fn agent_body_intake_rule<T, E, C, S>(
    body: Result<T, E>, caller: Option<C>, service: Option<S>,
    result: AgentBodyIntake<T, E, C, S>,
) -> bool {
    match result {
        AgentBodyIntake::DecodeSucceeded(value) => body == Ok(value),
        AgentBodyIntake::RefuseDecode(error) =>
            body == Err(error) && (caller.is_none() || service.is_none()),
        AgentBodyIntake::CheckStanding(error, original_caller, original_service) =>
            body == Err(error) && caller == Some(original_caller)
            && service == Some(original_service),
    }
}

pub open spec fn agent_accepted_body_rule(message: bool, result: Option<bool>) -> bool {
    &&& (message <==> result.is_some())
    &&& (result.is_some() ==> result == Some(true))
}

pub open spec fn agent_folded_read_reservation_rule(
    kind: FoldedRefusalKind, fallback_reported: bool, result: bool,
) -> bool {
    &&& (result ==> !fallback_reported && kind != FoldedRefusalKind::Other)
    &&& (!result ==> fallback_reported || kind == FoldedRefusalKind::Other)
}

pub open spec fn agent_folded_reply_rule<R, E>(
    reply: R, observed: FoldedAdmission<E>, result: Result<Option<R>, E>,
) -> bool {
    let sealed = observed == FoldedAdmission::<E>::Succeeded { sealed: true };
    let failure_can_fallback = if let FoldedAdmission::Failed {
        fallback_reported, reservation_attempted, ..
    } = observed {
        fallback_reported || reservation_attempted == Some(false)
    } else {
        false
    };
    &&& ((result == Ok(Some(reply))) <==> sealed)
    &&& ((result == Ok(None)) <==> (!sealed && (observed is Succeeded || failure_can_fallback)))
    &&& match result {
        Err(error) => if let FoldedAdmission::Failed { error: original, .. } = observed {
            !failure_can_fallback && error == original
        } else {
            false
        },
        Ok(Some(response)) => response == reply,
        Ok(None) => true,
    }
}

pub open spec fn agent_completion_rule<R, O, E>(
    admission: Result<(), E>, encoded: Option<(R, O, bool)>, result: AgentCompletion<R, O, E>,
) -> bool {
    match result {
        AgentCompletion::LeaveRecoverable(error) => admission == Err(error),
        AgentCompletion::AlreadySealed(reply) => admission.is_ok()
            && encoded.is_some() && encoded.unwrap().0 == reply && encoded.unwrap().2,
        AgentCompletion::RecordEncoded(reply, outcome) =>
            admission.is_ok() && encoded == Some((reply, outcome, false)),
        AgentCompletion::RecordAcknowledgement => admission.is_ok() && encoded.is_none(),
    }
}

pub open spec fn agent_direct_reply_rule<R, E>(
    reply: R, admission: Result<DirectAdmissionOutcome, E>, result: DirectAdmissionReply<R, E>,
) -> bool {
    &&& ((result == DirectAdmissionReply::Acknowledge(reply))
        <==> (admission == Ok(DirectAdmissionOutcome::Committed)))
    &&& ((result == DirectAdmissionReply::AccountDeletionInProgress)
        <==> (admission == Ok(DirectAdmissionOutcome::AccountDeletionInProgress)))
    &&& ((result == DirectAdmissionReply::Fallback)
        <==> (admission == Ok(DirectAdmissionOutcome::Fallback)))
    &&& match result {
        DirectAdmissionReply::Acknowledge(response) => response == reply,
        DirectAdmissionReply::CheckStanding(error) => admission == Err(error),
        _ => true,
    }
}

pub open spec fn agent_direct_refusal_rule<E>(admission: E, standing: Result<(), E>, result: E) -> bool {
    &&& (standing.is_ok() ==> result == admission)
    &&& (standing.is_err() ==> standing == Err(result))
}

pub open spec fn agent_fenced_reply_rule<R, E>(
    fence: IdempotencyProblem, lookup: Result<Option<R>, E>, result: FencedAdmissionReply<E>,
) -> bool {
    let found = if let Ok(receipt) = lookup { receipt.is_some() } else { false };
    &&& ((result == FencedAdmissionReply::Acknowledge) <==> found)
    &&& ((result == FencedAdmissionReply::ReturnFence(fence)) <==> (lookup == Ok(None)))
    &&& match result {
        FencedAdmissionReply::ReturnFence(problem) => problem == fence,
        FencedAdmissionReply::RefuseLookup(error) => lookup == Err(error),
        FencedAdmissionReply::Acknowledge => true,
    }
}

pub open spec fn agent_outer_completion_rule<C, O, D, E>(
    claim: &C, outcome: &O, digest: Result<D, E>, result: Option<(&C, &O, D)>,
) -> bool {
    &&& (result.is_some() <==> digest.is_ok())
    &&& (if let Some((bound_claim, bound_outcome, key)) = result {
        bound_claim == claim && bound_outcome == outcome && digest == Ok(key)
    } else {
        true
    })
}

}
