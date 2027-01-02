use cma_operation_runner::fenced_timeout::create_workspace_claim_transaction::*;
use cma_operation_runner::transaction::{ordinary_workspace, staged_workspace, StagedWork};
use cma_sandbox_domain::lease::{ActiveOpLease, lease_facts};
use vstd::prelude::*;

verus! {

pub fn check_workspace_claim_finish() {
    let claim = workspace_claim_finish::<u64,u64,u64>(Ok(WorkspaceClaimStage::Claimed(61)));
    let orphan = workspace_claim_finish::<u64,u64,u64>(Ok(WorkspaceClaimStage::ParentMissing(27)));
    let absent_orphan = workspace_claim_finish::<u64,Option<u64>,u64>(Ok(WorkspaceClaimStage::ParentMissing(None)));
    let declined = workspace_claim_finish::<u64,u64,u64>(Ok(WorkspaceClaimStage::Declined));
    let error = workspace_claim_finish::<u64,u64,u64>(Err(89));
    proof {
        match &error { WorkspaceClaimFinish::Abort(Ok(unit)) => { assert(*unit == ()); }, _ => {} }
        match &declined { WorkspaceClaimFinish::Abort(Ok(unit)) => { assert(*unit == ()); }, _ => {} }
    }
    assert(claim matches WorkspaceClaimFinish::Commit(61));
    assert(orphan matches WorkspaceClaimFinish::AbortOrphan(27)); // checks workspace_claim_finish_result with create_workspace_claim_transaction_client::check_workspace_claim_finish in create_workspace_claim_transaction::claim_finish_distinguishes_commit_orphan_and_abort
    assert(absent_orphan matches WorkspaceClaimFinish::AbortOrphan(None));
    assert(declined matches WorkspaceClaimFinish::Abort(Ok(())));
    assert(error matches WorkspaceClaimFinish::Abort(Err(89)));
}

pub fn check_workspace_numbered_claim(applied_work: StagedWork<u64>, missed_work: StagedWork<u64>, domain_work: StagedWork<u64>, transient_work: StagedWork<u64>, permanent_work: StagedWork<u64>) {
    let ghost staged = ordinary_workspace(&applied_work);
    let applied = workspace_numbered_claim::<u64,u64,u64,u64>(applied_work, Ok(true));
    let missed = workspace_numbered_claim::<u64,u64,u64,u64>(missed_work, Ok(false));
    let domain = workspace_numbered_claim::<u64,u64,u64,u64>(domain_work, Err(WorkspaceNumberedFault::Domain(27)));
    let transient = workspace_numbered_claim::<u64,u64,u64,u64>(transient_work, Err(WorkspaceNumberedFault::Driver { error: 31, transient: true }));
    let permanent = workspace_numbered_claim::<u64,u64,u64,u64>(permanent_work, Err(WorkspaceNumberedFault::Driver { error: 33, transient: false }));
    assert((applied matches Ok(WorkspaceClaimStage::Claimed(claim)) && staged_workspace(&claim) == staged) && missed == Ok(WorkspaceClaimStage::Declined) && domain == Err(WorkspaceClaimFailure::Domain(27)) && transient == Ok(WorkspaceClaimStage::Declined) && permanent == Err(WorkspaceClaimFailure::Driver(33))); // checks workspace_numbered_claim_result with create_workspace_claim_transaction_client::check_workspace_numbered_claim in create_workspace_claim_transaction::numbered_claim_routes_exact_write_and_error
}

pub fn check_workspace_claim_hydration(lease: ActiveOpLease, missing_work: ActiveOpLease, mismatch: ActiveOpLease, absent: ActiveOpLease)
    requires lease_facts(&mismatch).2 != 0,
{
    let ghost original = lease;
    let fence = lease.observe().fence;
    let missing_work_fence = missing_work.observe().fence;
    let exact = workspace_claim_hydration(Some(fence), Some(7u64), lease, "expiry".to_owned());
    let missing = workspace_claim_hydration::<u64>(Some(missing_work_fence), None, missing_work, "another".to_owned());
    let wrong = workspace_claim_hydration::<u64>(Some(0), None, mismatch, "another".to_owned());
    let absent = workspace_claim_hydration(None, Some(8u64), absent, "another".to_owned());
    assert((exact matches Ok(Some(plan)) && plan.ordinary == 7 && plan.numbered == original && plan.expiry@ == "expiry"@) && missing == Err(WorkspaceClaimHydrationError::MissingOrdinary) && wrong == Ok(None) && absent == Ok(None)); // checks workspace_claim_hydration_result with create_workspace_claim_transaction_client::check_workspace_claim_hydration in create_workspace_claim_transaction::paired_hydration_requires_exact_returned_fence
}

}
