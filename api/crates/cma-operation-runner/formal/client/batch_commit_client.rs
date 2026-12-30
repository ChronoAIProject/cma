use cma_operation_runner::agent_ownership::batch_commit::{batch_renewal_warning, settle_batch_commit};

verus! {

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
