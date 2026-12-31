use cma_operation_runner::agent_ownership::{
    lease_operation::LeaseWriteOutcome,
    renewal_settlement::{
        renewal_abort, renewal_join, renewal_readback, renewal_reply, RenewalJoin, RenewalReply,
    },
};

verus! {

pub fn check_renewal_reply(lease: u8) {
    let renewal = renewal_reply(LeaseWriteOutcome::<u8, u8, u8>::Renewed(lease));
    assert(renewal == RenewalReply::Validate(lease)); // checks renewal_reply_result with check_renewal_reply in renewal_settlement::renewal_reply_and_custody_join_keep_distinct_outcomes
    let stale = renewal_reply(LeaseWriteOutcome::<u8, u8, u8>::RenewalRefused(OwnershipError::Stale));
    assert(stale == RenewalReply::Failed(OwnershipError::Stale));
    let unrelated = renewal_reply(LeaseWriteOutcome::<u8, u8, u8>::ReconciledAcquisition(Some(9u8)));
    assert(unrelated is WrongOperation);
}

pub fn check_renewal_join(error: OwnershipError)
    requires error is Unavailable,
{
    let stale = renewal_join(LeaseWriteOutcome::<u8, u8, u8>::RenewalRefused(OwnershipError::Stale));
    let unissued = renewal_join(LeaseWriteOutcome::<u8, u8, u8>::NotIssued(OwnershipError::IncompatibleProtocol));
    assert(stale is Settled && unissued is Settled); // checks renewal_join_result with check_renewal_join in renewal_settlement::renewal_reply_and_custody_join_keep_distinct_outcomes
    let ghost expected = error;
    let uncertain = renewal_join(LeaseWriteOutcome::<u8, u8, u8>::Uncertain(error));
    assert(uncertain == RenewalJoin::ReadOwner(expected));
}

pub fn check_renewal_abort(error: OwnershipError)
    requires error is Invalid,
{
    let stale = renewal_abort(Some(LeaseWriteOutcome::<u8, u8, u8>::RenewalRefused(OwnershipError::Stale)));
    assert(stale == Ok(None)); // checks renewal_abort_result with check_renewal_abort in renewal_settlement::aborted_renewal_keeps_only_the_applicable_receipt_or_error
    let renewed = renewal_abort(Some(LeaseWriteOutcome::<u8, u8, u8>::Renewed(17u8)));
    assert(renewed == Ok(Some(17u8)));
    let ghost expected = error;
    let invalid = renewal_abort(Some(LeaseWriteOutcome::<u8, u8, u8>::Uncertain(error)));
    assert(invalid == Err(expected));
}

pub fn check_renewal_readback(write_error: OwnershipError, read_error: OwnershipError) {
    let absent = renewal_readback::<u8>(OwnershipError::Stale, Some(Ok(None)));
    assert(absent == Ok(())); // checks renewal_readback_result with check_renewal_readback in renewal_settlement::renewal_readback_requires_a_conclusive_absence
    let ghost expected = write_error;
    let present = renewal_readback(write_error, Some(Ok(Some(13u8))));
    assert(present == Err(expected));
    let ghost expected = read_error;
    let failed = renewal_readback::<u8>(OwnershipError::Stale, Some(Err(read_error)));
    assert(failed == Err(expected));
}

}
