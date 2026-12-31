use cma_operation_runner::agent_ownership::batch_commit::{
    BatchCommitAcknowledged, BatchCommitAction, BatchCommitUnacknowledged, BatchRenewalFinal,
    batch_commit_action, batch_renewal_final, batch_renewal_warning, settle_batch_commit,
};
use cma_operation_runner::agent_ownership::batch_write::RenewalBatchReceipt;

verus! {

pub fn check_batch_commit_action<E>(outcome: Result<BatchCommitAcknowledged<E>, BatchCommitUnacknowledged<E>>) {
    let unknown = batch_commit_action(Err(BatchCommitUnacknowledged::Unknown(31u8)));
    let failed = batch_commit_action(Err(BatchCommitUnacknowledged::Failed(32u8)));
    assert((unknown matches BatchCommitAction::ReadBack(31u8)) && (failed matches BatchCommitAction::Fail(32u8))); // checks batch_commit_action_result with check_batch_commit_action in batch_commit::batch_commit_reads_back_only_uncertain_results
    let ghost observed = outcome;
    let action = batch_commit_action(outcome);
    assert(action matches BatchCommitAction::Retry(error) ==> observed == Ok(BatchCommitAcknowledged::Retry(error)));
}

pub fn check_batch_renewal_final<Leases>(result: Result<Result<RenewalBatchReceipt<Leases>, OwnershipError>, ()>) {
    let partial = batch_renewal_final::<u8>(Ok(Ok(RenewalBatchReceipt::PartialMatchAborted)));
    let committed = batch_renewal_final(Ok(Ok(RenewalBatchReceipt::Committed(7u8))));
    let timeout = batch_renewal_final::<u8>(Err(()));
    let refused = batch_renewal_final::<u8>(Ok(Err(OwnershipError::Stale)));
    assert(partial is PartialMatchAborted && (committed matches BatchRenewalFinal::Confirmed(7u8)) && timeout is TimedOut && (refused matches BatchRenewalFinal::Rejected(OwnershipError::Stale))); // checks batch_renewal_final_result with check_batch_renewal_final in batch_commit::batch_diagnostics_distinguish_timeout_store_failure_and_success
    let ghost observed = result;
    let decision = batch_renewal_final(result);
    assert(decision matches BatchRenewalFinal::Confirmed(leases) ==>
        observed == Ok(Ok(RenewalBatchReceipt::Committed(leases))));
}

pub fn check_batch_commit_readback() {
    let missing = settle_batch_commit::<u8, u16>(31, Ok(false));
    assert(missing == Ok(Some(31u8))); // checks batch_commit_readback_result with check_batch_commit_readback in batch_commit::readback_retains_the_relevant_error
    let confirmed = settle_batch_commit::<u8, u16>(31, Ok(true));
    assert(confirmed == Ok(None::<u8>));
    let failed = settle_batch_commit(31u8, Err(7u16));
    assert(failed == Err(7u16));
}

pub fn check_batch_renewal_warning(unavailable: &OwnershipError)
    requires *unavailable is Unavailable,
{
    let deadline = batch_renewal_warning(Err(()));
    assert(deadline matches Some(label) && label@ == "transaction_deadline"@); // checks batch_renewal_warning_result with check_batch_renewal_warning in batch_commit::batch_diagnostics_distinguish_timeout_store_failure_and_success
    let store = batch_renewal_warning(Ok(Some(unavailable)));
    assert(store matches Some(label) && label@ == "store_unavailable"@);
    let success = batch_renewal_warning(Ok(None));
    assert(success is None);
}

}
