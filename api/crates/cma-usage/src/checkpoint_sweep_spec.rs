verus! {

pub open spec fn skip_periodic_checkpoint_rule(
    status: Option<&str>, owner_expiry: Option<u64>, now_ms: u64, result: bool,
) -> bool {
    result <==> (status matches Some(stored) && stored@ == "active"@
        && (owner_expiry matches Some(expires) && now_ms < expires))
}

pub open spec fn checkpoint_attempt_rule<T, D, E>(
    attempt: CheckpointAttempt<T, D, E>, result: CheckpointAttemptPlan<T, D, E>,
) -> bool {
    match result {
        CheckpointAttemptPlan::Commit(outcome) => attempt == CheckpointAttempt::Recorded(outcome),
        CheckpointAttemptPlan::Abort(CheckpointAbort::Return(outcome)) =>
            attempt == CheckpointAttempt::ReadOnly(outcome),
        CheckpointAttemptPlan::Abort(CheckpointAbort::Retry) => attempt is TransientDriver,
        CheckpointAttemptPlan::Abort(CheckpointAbort::Driver(error)) => attempt == CheckpointAttempt::Driver(error),
        CheckpointAttemptPlan::Abort(CheckpointAbort::Domain(error)) => attempt == CheckpointAttempt::Domain(error),
        CheckpointAttemptPlan::Abort(CheckpointAbort::Conflict(cause)) => attempt == CheckpointAttempt::Conflict(cause),
    }
}

pub open spec fn checkpoint_commit_rule<D>(outcome: CheckpointCommit<D>, result: CheckpointCommitPlan<D>) -> bool {
    match result {
        CheckpointCommitPlan::Return => outcome is Committed,
        CheckpointCommitPlan::Retry => outcome is Retry,
        CheckpointCommitPlan::Stop(error) =>
            outcome == CheckpointCommit::Unknown(error) || outcome == CheckpointCommit::Failed(error),
    }
}

pub open spec fn checkpoint_exhausted_rule<E>(result: CheckpointFailure<E>) -> bool {
    result == CheckpointFailure::Conflict(CheckpointConflict::AttemptsExhausted)
}

pub open spec fn conflict_count(before: u64, occurred: bool) -> int {
    if occurred && before < u64::MAX { before as int + 1 } else { before as int }
}

pub open spec fn checkpoint_step_rule<E>(
    before: &CheckpointConflicts, after: &CheckpointConflicts,
    outcome: Result<(), CheckpointFailure<E>>, result: Result<(), E>,
) -> bool {
    &&& (result matches Err(error) ==> outcome == Err(CheckpointFailure::Stop(error)))
    &&& (result.is_ok() <==> !(outcome matches Err(CheckpointFailure::Stop(_))))
    &&& after.attempts_exhausted as int == conflict_count(
        before.attempts_exhausted, outcome == Err(CheckpointFailure::Conflict(CheckpointConflict::AttemptsExhausted)))
    &&& after.identity_mismatch as int == conflict_count(
        before.identity_mismatch, outcome == Err(CheckpointFailure::Conflict(CheckpointConflict::IdentityMismatch)))
    &&& after.state_write_miss as int == conflict_count(
        before.state_write_miss, outcome == Err(CheckpointFailure::Conflict(CheckpointConflict::StateWriteMiss)))
}

pub open spec fn checkpoint_public_error_rule<E>(
    failure: CheckpointFailure<E>, conflict: E, error: E,
) -> bool {
    match failure {
        CheckpointFailure::Conflict(_) => error == conflict,
        CheckpointFailure::Stop(original) => error == original,
    }
}

pub open spec fn checkpoint_observed_result_rule<T, E>(
    outcome: &CheckpointOutcome<T>, conflict: E, result: Result<(), E>,
) -> bool {
    match outcome {
        CheckpointOutcome::Recorded(_) | CheckpointOutcome::Unchanged => result == Ok(()),
        CheckpointOutcome::Superseded => result == Err(conflict),
    }
}


pub open spec fn checkpoint_success_rule<T, D, E>(
    outcome: CheckpointOutcome<T>, attempt: CheckpointAttempt<CheckpointOutcome<T>, D, E>,
) -> bool {
    match outcome {
        CheckpointOutcome::Recorded(_) => attempt == CheckpointAttempt::Recorded(outcome),
        CheckpointOutcome::Unchanged | CheckpointOutcome::Superseded =>
            attempt == CheckpointAttempt::ReadOnly(outcome),
    }
}

pub open spec fn checkpoint_report_rule(counts: &CheckpointConflicts, report: bool) -> bool {
    report == (counts.attempts_exhausted > 0 || counts.identity_mismatch > 0 || counts.state_write_miss > 0)
}

}
