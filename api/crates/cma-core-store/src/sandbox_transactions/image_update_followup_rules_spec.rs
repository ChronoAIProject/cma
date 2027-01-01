verus! {

pub open spec fn followup_member_named_rule(member: &str, named: bool) -> bool {
    named == (member@.len() > 0)
}

pub open spec fn followup_target_rule(
    status: SandboxStatus, target: Option<&str>, pending: Option<&str>,
) -> bool {
    &&& (pending is Some) == (status is Active && target is Some)
    &&& pending is Some ==> pending == target
}

pub open spec fn followup_owner_epoch_rule(stored: StoredOwnerEpoch, epoch: Option<u64>) -> bool {
    &&& (epoch is Some) == (stored is Missing || (stored matches StoredOwnerEpoch::Signed(value) && value >= 1))
    &&& epoch matches Some(owner) ==> owner as int == (match stored {
        StoredOwnerEpoch::Signed(value) => value as int,
        _ => 1int,
    })
}

pub open spec fn followup_attempt_rule(started: usize, allowed: bool) -> bool {
    !allowed == (started >= 3)
}

pub open spec fn followup_next_rule(result: FollowupResult, next: FollowupNext) -> bool {
    &&& (next is Commit) == (result is Staged)
    &&& (next is Complete) == (result is Committed)
    &&& (next is Confirm) == (result is CommitUnknown)
    &&& (next is NotPending) == (result is NotPending)
    &&& (next is Defer) == (result matches FollowupResult::StageRefused(refusal) && !(refusal is Other))
    &&& (next is Retry) == (result is CommitAborted
        || (result matches FollowupResult::StartFailed { transient } && transient)
        || (result matches FollowupResult::StageFailed { transient } && transient))
}

pub open spec fn followup_aborts_rule(result: FollowupResult, aborts: bool) -> bool {
    !aborts == (result is StartFailed || result is Staged || result is Committed
        || result is CommitAborted || result is CommitUnknown || result is CommitUnresolved)
}

pub open spec fn followup_refusal_rule(conflict: bool, busy: bool, budget: bool, refusal: FollowupRefusal) -> bool {
    &&& (refusal is Conflict) == conflict
    &&& (refusal is LifecycleBusy) == (!conflict && busy)
    &&& (refusal is Budget) == (!conflict && !busy && budget)
}

#[verifier::prophetic]
pub open spec fn staged_result_rule<S, D, F: FnOnce(D) -> bool>(
    staged: Result<Result<Option<S>, StageFailure<D>>, D>, transient: F, result: FollowupResult,
) -> bool {
    match staged {
        Err(error) => result matches FollowupResult::StartFailed { transient: again }
            && transient.ensures((error,), again),
        Ok(Err(StageFailure::Driver(error))) => result matches FollowupResult::StageFailed { transient: again }
            && transient.ensures((error,), again),
        Ok(Err(StageFailure::Refused(refusal))) => result == FollowupResult::StageRefused(refusal),
        Ok(Ok(None)) => result is NotPending,
        Ok(Ok(Some(_))) => result is Staged,
    }
}

/// An error of the driver has one judgement. Nothing else is judged.
#[verifier::prophetic]
pub open spec fn staged_result_answers<S, D, F: FnOnce(D) -> bool>(
    staged: Result<Result<Option<S>, StageFailure<D>>, D>, transient: F,
) -> bool {
    match staged {
        Err(error) => crate::rules::answers_one_result_to(transient, error),
        Ok(Err(StageFailure::Driver(error))) => crate::rules::answers_one_result_to(transient, error),
        _ => true,
    }
}

} // verus!
