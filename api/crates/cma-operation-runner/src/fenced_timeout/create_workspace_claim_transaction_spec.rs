verus! {

use crate::transaction::{ordinary_workspace, staged_workspace};
use cma_sandbox_domain::lease::lease_facts;

pub open spec fn workspace_claim_finish_result<C,O,E>(observed: Result<WorkspaceClaimStage<C,O>,E>, action: WorkspaceClaimFinish<C,O,E>) -> bool {
    &&& (action is Commit <==> observed matches Ok(WorkspaceClaimStage::Claimed(_)))
    &&& (action is AbortOrphan <==> observed matches Ok(WorkspaceClaimStage::ParentMissing(_)))
    &&& (action is Abort <==> observed matches Ok(WorkspaceClaimStage::Declined) || observed is Err)
    &&& (action matches WorkspaceClaimFinish::Commit(claim) ==> observed == Ok(WorkspaceClaimStage::Claimed(claim)))
    &&& (action matches WorkspaceClaimFinish::AbortOrphan(orphan) ==> observed == Ok(WorkspaceClaimStage::ParentMissing(orphan)))
    &&& (action matches WorkspaceClaimFinish::Abort(outcome) ==> (outcome == Ok(()) <==> observed == Ok(WorkspaceClaimStage::Declined))
        && (outcome matches Err(error) ==> observed == Err(error)))
}

pub open spec fn workspace_numbered_claim_result<T,O,D,E>(work: StagedWork<T>, observed: Result<bool,WorkspaceNumberedFault<D,E>>, result: Result<WorkspaceClaimStage<StagedClaim<T>,O>,WorkspaceClaimFailure<D,E>>) -> bool {
    let declined = observed == Ok(false) || observed matches Err(WorkspaceNumberedFault::Driver { transient: true, .. });
    &&& (result matches Ok(WorkspaceClaimStage::Claimed(_)) <==> observed == Ok(true))
    &&& (result matches Ok(WorkspaceClaimStage::Claimed(claim)) ==> staged_workspace(&claim) == ordinary_workspace(&work))
    &&& (result == Ok(WorkspaceClaimStage::Declined) <==> declined)
    &&& (result matches Err(WorkspaceClaimFailure::Domain(_)) <==> observed matches Err(WorkspaceNumberedFault::Domain(_)))
    &&& (result matches Err(WorkspaceClaimFailure::Domain(error)) ==> observed == Err(WorkspaceNumberedFault::Domain(error)))
    &&& (result matches Err(WorkspaceClaimFailure::Driver(_)) <==> observed matches Err(WorkspaceNumberedFault::Driver { transient: false, .. }))
    &&& (result matches Err(WorkspaceClaimFailure::Driver(error)) ==> observed == Err(WorkspaceNumberedFault::Driver { error, transient: false }))
    &&& !(result matches Ok(WorkspaceClaimStage::ParentMissing(_)))
}

pub open spec fn workspace_claim_hydration_result<T>(returned: Option<u64>, ordinary: Option<T>, numbered: ActiveOpLease, expiry: String, result: Result<Option<WorkspaceClaimHydration<T>>, WorkspaceClaimHydrationError>) -> bool {
    let exact = returned == Some(lease_facts(&numbered).2);
    &&& (result == Ok(None) <==> !exact)
    &&& (result == Err(WorkspaceClaimHydrationError::MissingOrdinary) <==> exact && ordinary is None)
    &&& (result matches Ok(Some(_)) <==> exact && ordinary is Some)
    &&& (result matches Ok(Some(plan)) ==> ordinary == Some(plan.ordinary)
        && plan.numbered == numbered && plan.expiry@ == expiry@)
}

}
