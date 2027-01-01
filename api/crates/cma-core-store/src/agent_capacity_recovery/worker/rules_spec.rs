verus! {

pub open spec fn claimed_request_rule(
    claimed: ReceiptRequest<'_>, agent: &str, requested: ReceiptRequest<'_>, result: bool,
) -> bool {
    result <==> {
        &&& crate::agent_capacity_recovery::receipt_read::recovery_receipt_request_rule(claimed, requested, true)
        &&& agent@ == requested.identity.agent@
    }
}

pub open spec fn reattach_rule(phase: ResultPhase, result: bool) -> bool {
    result <==> phase is Completed
}

#[verifier::prophetic]
pub open spec fn activation_answer_rule<A, T, F: FnOnce(&A, &A) -> bool>(
    before: &A, after: &A, same: F, attached: T, result: ActivationAnswer<T>,
) -> bool {
    match result {
        ActivationAnswer::Current(kept) => same.ensures((before, after), true) && kept == attached,
        ActivationAnswer::Changed => same.ensures((before, after), false),
    }
}

#[verifier::prophetic]
pub open spec fn attach_step_rule<T, E, F: FnOnce(&E) -> bool>(
    answer: Option<Result<T, E>>, unavailable: F, result: AttachStep<T, E>,
) -> bool {
    match answer {
        None => result is Retry,
        Some(Ok(attached)) => result == AttachStep::<T, E>::Confirm(attached),
        Some(Err(error)) => match result {
            AttachStep::Retry => unavailable.ensures((&error,), true),
            AttachStep::Fail(kept) => unavailable.ensures((&error,), false) && kept == error,
            AttachStep::Confirm(_) => false,
        },
    }
}

pub open spec fn completed_revision_rule(claimed: u64, result: Option<u64>) -> bool {
    match result {
        Some(next) => next == claimed + 1,
        None => claimed == u64::MAX,
    }
}

#[verifier::prophetic]
pub open spec fn completion_step_rule<W, F: FnOnce(&W, &W) -> bool>(
    outcome: RecoveryCommit<&W>, reconciled: bool, expected: &W, same: F, result: CompletionStep,
) -> bool {
    match outcome {
        RecoveryCommit::Unknown => if reconciled { result is Report } else { result is Reconcile },
        RecoveryCommit::KnownAbort => result is Report,
        RecoveryCommit::Recorded(recorded) => match result {
            CompletionStep::Activate => same.ensures((recorded, expected), true),
            CompletionStep::Refuse => same.ensures((recorded, expected), false),
            _ => false,
        },
    }
}

} // verus!
