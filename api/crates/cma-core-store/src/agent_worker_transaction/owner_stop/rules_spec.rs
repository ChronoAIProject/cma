// The exact choices of the settlement of an acknowledged Stop.

verus! {

#[verifier::prophetic]
pub open spec fn stop_budget_rule<F: FnOnce() -> bool>(
    interrupts: bool,
    parents: bool,
    receipt: F,
    budget: StopBudget,
) -> bool {
    if !interrupts {
        budget is Unchanged
    } else if !parents {
        budget is Refused
    } else {
        &&& budget is Settle || budget is Refused
        &&& receipt.ensures((), budget is Settle)
    }
}

pub open spec fn owner_stop_request_rule(
    request: StopRequest<'_>,
    reasons: StopReasons<'_>,
    answered: bool,
    completed_at: Option<u64>,
    settles: bool,
) -> bool {
    settles <==> {
        &&& (request.reason matches Some(reason)
            && (reason@ == reasons.owner@ || reason@ == reasons.binding_retired@))
        &&& request.operation is StopAgent
        &&& request.phase is Executing
        &&& request.status is Stopping
        &&& request.active_turn is None
        &&& request.authorized
        &&& answered
        &&& completed_at is Some
    }
}

pub open spec fn owner_stop_fence_rule(check: FenceCheck, refused: Option<TransitionOutcome>) -> bool {
    refused == match check {
        FenceCheck::Current => None::<TransitionOutcome>,
        FenceCheck::StaleFence => Some(TransitionOutcome::StaleFence),
        FenceCheck::Superseded => Some(TransitionOutcome::Superseded),
    }
}

#[verifier::prophetic]
pub open spec fn owner_stop_parents_rule<F: FnOnce() -> bool>(
    same_agent: bool,
    current: ParentRevisions,
    observed: ParentRevisions,
    runtime: F,
    kept: bool,
) -> bool {
    if same_agent && current == observed {
        runtime.ensures((), kept)
    } else {
        !kept
    }
}

pub open spec fn owner_stop_numbers_rule(revision: u64, last: u64, numbers: StopNumbers) -> bool {
    if revision == u64::MAX {
        numbers is RevisionFull
    } else if last == u64::MAX {
        numbers is LogFull
    } else {
        numbers == StopNumbers::Next { revision: (revision + 1) as u64, entry: (last + 1) as u64 }
    }
}

pub open spec fn owner_stop_reply_rule(conversation: Option<&str>, reason: &str, owner: &str, kept: bool) -> bool {
    kept <==> conversation is Some && reason@ == owner@
}

#[verifier::prophetic]
pub open spec fn owner_stop_log_rule<T, E, F: Fn(&E) -> bool>(
    recorded: Result<Option<T>, E>,
    lost_row: F,
    log: StopLog<E>,
) -> bool {
    match recorded {
        Ok(Some(_)) => log is Written,
        Ok(None) => log is Missing,
        Err(error) => match log {
            StopLog::Superseded => lost_row.ensures((&error,), true),
            StopLog::Failed(kept) => kept == error && lost_row.ensures((&error,), false),
            _ => false,
        },
    }
}

pub open spec fn stopped_worktree_rule(status: WorktreeStatus, fails: bool) -> bool {
    fails <==> status is Creating
}

pub open spec fn stopped_worktree_write_rule(outcome: PreemptionOutcome, failed: bool) -> bool {
    failed <==> outcome is Applied
}

pub open spec fn owner_stop_end_rule<W, E, P>(
    completion: Completion<TransitionOutcome, W, E, P>,
    end: StopEnd<W, E, P>,
) -> bool {
    end == match completion {
        Completion::Unchanged(outcome) => StopEnd::Answer(outcome),
        Completion::Committed(_) => StopEnd::Answer(TransitionOutcome::Applied),
        Completion::Unknown { write, error, operation_time } => match operation_time {
            Some(at) => StopEnd::ReadBack { write, at },
            None => StopEnd::Unconfirmed(error),
        },
    }
}

pub open spec fn owner_stop_overflow_rule(overflow: StopWriteOverflow, field: &str) -> bool {
    field@ == match overflow {
        StopWriteOverflow::Revision => "owner Stop revision"@,
        StopWriteOverflow::OriginFence => "originating Stop fence"@,
    }
}

}
