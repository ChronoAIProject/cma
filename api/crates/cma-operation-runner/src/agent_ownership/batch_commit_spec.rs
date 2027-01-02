verus! {

pub open spec fn batch_commit_action_result<E>(
    outcome: Result<BatchCommitAcknowledged<E>, BatchCommitUnacknowledged<E>>,
    result: BatchCommitAction<E>,
) -> bool {
    match result {
        BatchCommitAction::Committed => outcome == Ok(BatchCommitAcknowledged::Committed),
        BatchCommitAction::Retry(error) => outcome == Ok(BatchCommitAcknowledged::Retry(error)),
        BatchCommitAction::ReadBack(error) => outcome == Err(BatchCommitUnacknowledged::Unknown(error)),
        BatchCommitAction::Fail(error) => outcome == Err(BatchCommitUnacknowledged::Failed(error)),
    }
}

pub open spec fn batch_renewal_final_result<Leases>(
    observed: Result<Result<RenewalBatchReceipt<Leases>, OwnershipError>, ()>,
    result: BatchRenewalFinal<Leases>,
) -> bool {
    match result {
        BatchRenewalFinal::TimedOut => observed is Err,
        BatchRenewalFinal::Rejected(error) => observed == Ok(Err(error)),
        BatchRenewalFinal::PartialMatchAborted => observed == Ok(Ok(RenewalBatchReceipt::PartialMatchAborted)),
        BatchRenewalFinal::Confirmed(leases) => observed == Ok(Ok(RenewalBatchReceipt::Committed(leases))),
    }
}

pub open spec fn batch_commit_readback_result<E, R>(
    commit_error: E, observed: Result<bool, R>, result: Result<Option<E>, R>,
) -> bool {
    &&& (result == Ok(None) <==> observed == Ok(true))
    &&& ((result matches Ok(Some(_))) <==> observed == Ok(false))
    &&& (result matches Ok(Some(retained)) ==> retained == commit_error)
    &&& (result is Err <==> observed is Err)
    &&& (result matches Err(failure) ==> observed == Err(failure))
}

pub open spec fn batch_renewal_warning_result(
    observed: Result<Option<&OwnershipError>, ()>, result: Option<&str>,
) -> bool {
    let deadline = observed is Err;
    let unavailable = observed matches Ok(Some(OwnershipError::Unavailable(_)));
    &&& (result matches Some(label) ==> (deadline && label@ == "transaction_deadline"@)
        || (unavailable && label@ == "store_unavailable"@))
    &&& (result is None <==> !deadline && !unavailable)
}

}
