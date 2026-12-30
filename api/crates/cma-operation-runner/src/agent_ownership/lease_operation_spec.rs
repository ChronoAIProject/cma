verus! {

pub open spec fn lease_placement_result(evidence: LeasePlacementEvidence<'_>, accepts: bool) -> bool {
    accepts <==> (
        (evidence matches LeasePlacementEvidence::Found { requested, observed }
            && requested@ == observed@)
        || (evidence matches LeasePlacementEvidence::Missing { parent_placement_available }
            && !parent_placement_available)
    )
}

pub open spec fn lease_task_running_result(
    result_present: bool, task_finished: Option<bool>, running: bool,
) -> bool {
    !running <==> result_present || task_finished == Some(true)
}

pub open spec fn lease_task_loss_result(abort_requested: bool, loss: LeaseTaskLoss) -> bool {
    loss is TerminatedWithoutReceipt <==> !abort_requested
}

pub open spec fn lease_write_receipt_result<Lease, Sample>(
    kind: LeaseWriteKind<Sample>,
    observed: Option<Result<Option<Lease>, OwnershipError>>,
    result: LeaseWriteReceipt<Lease, Sample>,
) -> bool {
    let success = observed matches Some(Ok(_));
    let unavailable = observed matches Some(Err(OwnershipError::Unavailable(_)));
    let refused = observed matches Some(Err(_)) && !unavailable;
    &&& (result is Acquired <==> success && kind is Acquisition)
    &&& (result matches LeaseWriteReceipt::Acquired { sample, lease } ==>
        kind == LeaseWriteKind::Acquisition(sample) && observed == Some(Ok(lease)))
    &&& (result is Renewed <==> kind is Renewal && (observed matches Some(Ok(Some(_)))))
    &&& (result matches LeaseWriteReceipt::Renewed(lease) ==> observed == Some(Ok(Some(lease))))
    &&& (result is RenewalNotAdmitted <==> kind is Renewal && observed == Some(Ok(None)))
    &&& (result is NotIssued <==> kind is Acquisition && refused)
    &&& (result matches LeaseWriteReceipt::NotIssued(error) ==> observed == Some(Err(error)))
    &&& (result is RenewalRefused <==> kind is Renewal && refused)
    &&& (result matches LeaseWriteReceipt::RenewalRefused(error) ==> observed == Some(Err(error)))
    &&& (result is Uncertain <==> unavailable)
    &&& (result matches LeaseWriteReceipt::Uncertain(error) ==> observed == Some(Err(error)))
    &&& (result is TimedOut <==> observed is None)
}

}
