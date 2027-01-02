use cma_sandbox_domain::lease::lease_facts;

verus! {

pub open spec fn retirement_sweep_result<Sandbox, Owner, Error>(
    observed: RetirementObservation<'_, Sandbox, Owner, Error>,
    action: &RetirementAction<'_, Sandbox, Owner, Error>,
) -> bool {
    match observed {
        RetirementObservation::Discovered { sandbox, owner, lease, needs_operator_seal } => {
            let selected_target = match action {
                RetirementAction::Seal(target) | RetirementAction::Publish(target) => Some(target),
                RetirementAction::Refused(_) => None,
            };
            &&& (action is Seal) == needs_operator_seal
            &&& (action is Publish) == !needs_operator_seal
            &&& (selected_target matches Some(target)
                && target.sandbox == sandbox
                && target.owner == owner
                && target.operation_id@ == lease_facts(lease).0
                && target.write_fence == lease_facts(lease).2)
        },
        RetirementObservation::SealReturned { target, result } => {
            &&& (action matches RetirementAction::Publish(pinned) && *pinned == target)
                == (result is Ok)
            &&& (action matches RetirementAction::Refused(error)
                && result == Err(*error)) == (result is Err)
        },
    }
}

pub open spec fn retirement_progress_result<E>(
    first_error: Option<E>,
    publication: Result<Option<String>, E>,
    progress: (usize, Option<E>),
) -> bool {
    &&& progress.0 <= 1
    &&& (progress.0 == 1) == (publication matches Ok(Some(_)))
    &&& (first_error is Some ==> progress.1 == first_error)
    &&& (first_error is None ==> match publication {
        Ok(_) => progress.1 is None,
        Err(error) => progress.1 == Some(error),
    })
}

pub open spec fn retirement_publication_source_result(
    fence: RetirementFence,
    lease: Option<&ActiveOpLease>,
    status: SandboxStatus,
    operation: &str,
    source: &RetirementPublicationSource<'_>,
) -> bool {
    let bound = fence is Current && lease is Some
        && lease_facts(lease->0).1 is RetireSandbox
        && lease_facts(lease->0).0 == operation@;
    match source {
        RetirementPublicationSource::StaleFence => fence is Stale,
        RetirementPublicationSource::Superseded =>
            !(fence is Stale || (bound && (status is Retiring || status is Retired))),
        RetirementPublicationSource::Retiring(actual) =>
            bound && status is Retiring && lease == Some(*actual),
        RetirementPublicationSource::Retired(actual) =>
            bound && status is Retired && lease == Some(*actual),
    }
}

pub open spec fn retirement_finality_result(
    observed: RetirementFinality,
    step: RetirementFinalityAction,
) -> bool {
    let closed = observed matches RetirementFinality::DebtsClosed(closed) && closed;
    let pool_clear = observed matches RetirementFinality::PoolCleanupPending(pending) && !pending;
    let archive_clear = observed matches RetirementFinality::ArchivePending(pending) && !pending;
    match step {
        RetirementFinalityAction::ReadPoolCleanup => closed,
        RetirementFinalityAction::ReadArchive => pool_clear,
        RetirementFinalityAction::WriteRetired => archive_clear,
        RetirementFinalityAction::Pending => !(closed || pool_clear || archive_clear),
    }
}

pub open spec fn retirement_readback_result(
    expected: RetirementIdentity<'_>,
    purge_after: &str,
    observed: RetirementIdentity<'_>,
    status: SandboxStatus,
    stored_purge_after: Option<&str>,
    matched: bool,
) -> bool {
    matched == (status is Retired
        && (observed.sandbox@, observed.owner@, observed.operation@, observed.write_fence)
            == (expected.sandbox@, expected.owner@, expected.operation@, expected.write_fence)
        && stored_purge_after is Some && stored_purge_after->0@ == purge_after@)
}

}
