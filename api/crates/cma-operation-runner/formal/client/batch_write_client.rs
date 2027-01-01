use cma_operation_runner::agent_ownership::batch_write::{
    batch_receipt_count_matches, batch_write_plan, BatchWritePlan, RenewalBatchReceipt,
};
use cma_sandbox_domain::ownership::OwnershipError;
use vstd::prelude::*;

verus! {

pub fn check_batch_write_plan(error: OwnershipError)
    requires error is Unavailable,
{
    let committed = batch_write_plan(Some(Ok(RenewalBatchReceipt::Committed(17u8))));
    assert(committed == BatchWritePlan::Apply(17u8)); // checks batch_write_plan_result with check_batch_write_plan in batch_write::batch_write_distinguishes_commit_abort_and_uncertainty
    let partial = batch_write_plan::<u8>(Some(Ok(RenewalBatchReceipt::PartialMatchAborted)));
    assert(partial is CheckPartialFallback);
    let unavailable = batch_write_plan::<u8>(Some(Err(error)));
    assert(unavailable is CheckUnconfirmedObservation);
    let stale = batch_write_plan::<u8>(Some(Err(OwnershipError::Stale)));
    assert(stale == BatchWritePlan::Reject(OwnershipError::Stale));
    let timeout = batch_write_plan::<u8>(None);
    assert(timeout is ContainTimedOut);
}

pub fn check_batch_receipt_count() {
    let duplicates = batch_receipt_count_matches(3, 3, 2);
    assert(!duplicates); // checks batch_receipt_count_result with check_batch_receipt_count in batch_write::batch_receipt_counts_require_the_whole_set_without_duplicates
    let extra = batch_receipt_count_matches(3, 4, 3);
    assert(!extra);
    let exact = batch_receipt_count_matches(3, 3, 3);
    assert(exact);
}

}
