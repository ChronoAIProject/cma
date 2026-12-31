verus! {

pub open spec fn admission_applied_rule<R, D, E>(applied: Applied<R, D, E>, result: AppliedStep<R, D, E>) -> bool {
    result == match applied {
        Applied::Receipt(receipt) => AppliedStep::Commit(receipt),
        Applied::Refused(error) => AppliedStep::Refuse(error),
        Applied::AgentDuplicate => AppliedStep::Replay,
        Applied::Driver { error, unknown_commit, transient } => if unknown_commit { AppliedStep::Unanswered } else if transient { AppliedStep::Repeat(error) } else { AppliedStep::Fail(error) },
    }
}

pub open spec fn admission_commit_rule<E>(resolution: CommitResolution<E>, result: CommitStep<E>) -> bool {
    match resolution {
        CommitResolution::Committed => result is Answer,
        CommitResolution::Retry(error) => result == CommitStep::Repeat(error),
        CommitResolution::Unknown(error) => result == CommitStep::ReadBack(error),
        CommitResolution::Failed(error) => result == CommitStep::Fail(error),
    }
}

pub open spec fn admission_required_rule<T, E>(value: Option<T>, missing: E, result: Result<T, E>) -> bool {
    match value {
        Some(value) => result == Ok::<T, E>(value),
        None => result == Err::<T, E>(missing),
    }
}

pub open spec fn admission_stored_rule<T, E>(admission: T, stored: bool, unknown: E, result: Result<T, E>) -> bool {
    result == if stored { Ok::<T, E>(admission) } else { Err::<T, E>(unknown) }
}

pub open spec fn admission_wakes_rule(admitted: bool, triggered: bool, result: Wakes) -> bool {
    result.agent == admitted && result.command == (admitted && triggered)
}

} // verus!
