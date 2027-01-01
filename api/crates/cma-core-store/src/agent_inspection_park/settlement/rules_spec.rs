verus! {

pub open spec fn confirmation_start_rule(transient: bool, result: bool) -> bool {
    result <==> transient
}

pub open spec fn confirmation_applied_rule(applied: Applied, result: AppliedStep) -> bool {
    match applied {
        Applied::Written => result is Commit,
        Applied::Unchanged => result is Stale,
        Applied::Transient => result is Repeat,
        Applied::Refused => result is Fail,
    }
}

pub open spec fn confirmation_commit_rule<E>(resolution: CommitResolution<E>, result: CommitStep<E>) -> bool {
    match resolution {
        CommitResolution::Committed => result is Confirmed,
        CommitResolution::Retry(_) => result is Repeat,
        CommitResolution::Unknown(_) => result is ReadBack,
        CommitResolution::Failed(error) => result == CommitStep::Fail(error),
    }
}

pub open spec fn confirmation_readback_rule(stored: bool, result: Result<(), OwnershipError>) -> bool {
    match result {
        Ok(_) => stored,
        Err(error) => !stored && error is Stale,
    }
}

}
