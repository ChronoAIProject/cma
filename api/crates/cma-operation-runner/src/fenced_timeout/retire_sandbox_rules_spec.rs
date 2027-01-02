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
    page: Result<usize, E>,
    publication: Result<RetirementPublication, E>,
    progress: Result<usize, E>,
) -> bool {
    match progress {
        Err(error) => page == Err(error) || (page is Ok && publication == Err(error)),
        Ok(completed) => {
            &&& page is Ok && publication is Ok
            &&& completed as int == if publication matches Ok(RetirementPublication::Retired { .. })
                    && page->0 < usize::MAX {
                page->0 as int + 1
            } else {
                page->0 as int
            }
        },
    }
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
    let debts_clear = observed.debts_closed matches Some(closed) && closed;
    let pool_clear = observed.pool_cleanup_pending matches Some(pending) && !pending;
    let archive_clear = observed.archive_pending matches Some(pending) && !pending;
    let debts_blocked = observed.debts_closed matches Some(closed) && !closed;
    let pool_blocked = observed.pool_cleanup_pending matches Some(pending) && pending;
    let archive_blocked = observed.archive_pending matches Some(pending) && pending;
    match step {
        RetirementFinalityAction::ReadDebts => observed.debts_closed is None,
        RetirementFinalityAction::ReadPoolCleanup => debts_clear && observed.pool_cleanup_pending is None,
        RetirementFinalityAction::ReadArchive => debts_clear && pool_clear && observed.archive_pending is None,
        RetirementFinalityAction::WriteRetired => debts_clear && pool_clear && archive_clear,
        RetirementFinalityAction::Pending =>
            debts_blocked || (debts_clear && pool_blocked) || (debts_clear && pool_clear && archive_blocked),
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
