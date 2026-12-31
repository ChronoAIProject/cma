// The exact choices of a Restart that records the Open of its Agent.

verus! {

pub open spec fn restart_dispatch_running(lease: &LeaseObservation<'_>, times: DispatchTimes) -> bool {
    match (times.updated, times.dispatched) {
        (Some(updated), Some(dispatched)) => {
            &&& lease.phase is Executing
            &&& updated <= dispatched
            &&& dispatched as int * 1_000 < lease.until_ms as int
            &&& dispatched as int * 1_000 < lease.deadline_ms as int
        },
        _ => false,
    }
}

pub open spec fn restart_dispatch_parents<L, C>(parents: &DispatchParents<'_, L, C>) -> bool {
    &&& parents.sandbox is Active
    &&& parents.operation is None
    &&& parents.capture is None
    &&& parents.delivered
    &&& parents.workspace is Ready
    &&& parents.worktree_revision == parents.source_revision
}

#[verifier::prophetic]
pub open spec fn restart_dispatch_permit_rule<L, C, F: FnOnce() -> bool, G: FnOnce() -> bool, H: FnOnce() -> bool, I: FnOnce() -> bool>(
    lease: &LeaseObservation<'_>,
    times: DispatchTimes,
    parents: &DispatchParents<'_, L, C>,
    request: F,
    options: G,
    retained: H,
    qualified: I,
    permitted: bool,
) -> bool {
    if !(restart_dispatch_running(lease, times) && restart_dispatch_parents(parents)) {
        !permitted
    } else if permitted {
        &&& request.ensures((), true)
        &&& options.ensures((), true)
        &&& retained.ensures((), true)
        &&& qualified.ensures((), true)
    } else {
        ||| request.ensures((), false)
        ||| options.ensures((), false)
        ||| retained.ensures((), false)
        ||| qualified.ensures((), false)
    }
}

#[verifier::prophetic]
pub open spec fn restart_dispatch_step_rule<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    recorded: Option<&'a T>,
    requested: &'a T,
    equal: F,
    step: DispatchStep,
) -> bool {
    match recorded {
        None => step is Write,
        Some(recorded) => match step {
            DispatchStep::Write => false,
            DispatchStep::Repeat => equal.ensures((recorded, requested), true),
            DispatchStep::Refuse => equal.ensures((recorded, requested), false),
        },
    }
}

pub open spec fn restart_dispatch_end_rule<E>(written: bool, resolution: CommitResolution<E>, end: DispatchEnd<E>) -> bool {
    match resolution {
        CommitResolution::Committed => end is Recorded,
        CommitResolution::Retry(_) => end is Again,
        CommitResolution::Unknown(error) => if written { end == DispatchEnd::ReadBack(error) } else { end is Again },
        CommitResolution::Failed(error) => end == DispatchEnd::<E>::Failed(error),
    }
}

pub open spec fn restart_dispatch_publication_rule(found: Option<bool>, proved: bool) -> bool {
    proved <==> found != Some(false)
}

}
