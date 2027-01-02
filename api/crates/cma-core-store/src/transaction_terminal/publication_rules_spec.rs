verus! {

pub open spec fn first_read_rule(scoped: bool, read: FirstRead) -> bool {
    (read is Barrier) == scoped
}

pub open spec fn barrier_cleanup_rule(selection_failed: bool, cleanup: BarrierCleanup) -> bool {
    (cleanup is NothingSent) == selection_failed
}

pub open spec fn fence_cleanup_rule(
    requested: bool, write_conflict: bool, cleanup: FenceCleanup,
) -> bool {
    (cleanup is ConfirmAbort) == (requested && write_conflict)
}

pub open spec fn commit_admission_rule<E>(
    refusal: Option<E>, admission: CommitAdmission<E>,
) -> bool {
    match admission {
        CommitAdmission::Send => refusal is None,
        CommitAdmission::AbortUnsent(kept) => refusal == Some(kept),
    }
}

pub open spec fn precommit_refusal_rule<R, E>(
    refusal: R, abort: Result<(), E>, outcome: Result<R, E>,
) -> bool {
    match outcome {
        Ok(kept) => abort is Ok && kept == refusal,
        Err(error) => abort == Err::<(), E>(error),
    }
}

pub open spec fn abort_confirmed_rule(
    acknowledged: bool, already_aborted: bool, confirmed: bool,
) -> bool {
    confirmed == (acknowledged || already_aborted)
}

pub open spec fn commit_notifies_observer_rule<E>(
    result: &Result<(), CommitFailure<E>>, notify: bool,
) -> bool {
    notify <==> (result matches Err(failure) && failure is Unknown)
}

pub open spec fn abort_route_result(
    barrier_sent: bool, fence_ran: bool, stage_entered: bool, route: AbortRoute,
) -> bool {
    let used = barrier_sent || fence_ran || stage_entered;
    &&& (route is Local <==> !used)
    &&& (route is Acknowledge <==> used)
}

}
