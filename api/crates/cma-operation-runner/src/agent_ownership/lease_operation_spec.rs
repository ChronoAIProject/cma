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

pub open spec fn replacement_acquisition_result<Clock, Lease, Token>(
    outcome: &LeaseWriteOutcome<Clock, Lease, Token>,
    result: Option<ReplacementAcquisition<'_, Clock, Lease, Token>>,
) -> bool {
    let has_grant = *outcome matches LeaseWriteOutcome::Acquired { lease: Some(_), .. };
    let has_token = *outcome matches LeaseWriteOutcome::ReconciledAcquisition(Some(_));
    &&& (result is None <==> !has_grant && !has_token)
    &&& (result matches Some(ReplacementAcquisition::Granted { started, now_ms, lease }) ==>
        *outcome == (LeaseWriteOutcome::Acquired { started: *started, now_ms, lease: Some(*lease) }))
    &&& (result matches Some(ReplacementAcquisition::Reconciled(token)) ==>
        *outcome == LeaseWriteOutcome::ReconciledAcquisition(Some(*token)))
}

pub open spec fn unresolved_write_error_result(result: OwnershipError) -> bool {
    result matches OwnershipError::Unavailable(message)
        && message@ == "admitted lease write remains unresolved"@
}

pub open spec fn applied_lease_receipt_result<Clock, Lease, Token>(
    receipt: LeaseWriteReceipt<Lease, (Clock, i64)>,
    result: LeaseWriteOutcome<Clock, Lease, Token>,
) -> bool {
    &&& (result is Acquired <==> receipt is Acquired)
    &&& (result matches LeaseWriteOutcome::Acquired { started, now_ms, lease } ==>
        receipt == (LeaseWriteReceipt::Acquired { sample: (started, now_ms), lease }))
    &&& (result is Renewed <==> receipt is Renewed)
    &&& (result matches LeaseWriteOutcome::Renewed(lease) ==> receipt == LeaseWriteReceipt::Renewed(lease))
    &&& (result is RenewalRefused <==> receipt is RenewalRefused)
    &&& (result matches LeaseWriteOutcome::RenewalRefused(error) ==> receipt == LeaseWriteReceipt::RenewalRefused(error))
    &&& (result is NotIssued <==> receipt is NotIssued || receipt is RenewalNotAdmitted)
    &&& (receipt is NotIssued ==>
        (result matches LeaseWriteOutcome::NotIssued(error)
        && receipt == LeaseWriteReceipt::NotIssued(error)))
    &&& (receipt is RenewalNotAdmitted ==>
        (result matches LeaseWriteOutcome::NotIssued(OwnershipError::Unavailable(message))
        && message@ == "renewal admission deadline exceeded"@))
    &&& (result is Uncertain <==> receipt is Uncertain || receipt is TimedOut)
    &&& (receipt is Uncertain ==>
        (result matches LeaseWriteOutcome::Uncertain(error)
        && receipt == LeaseWriteReceipt::Uncertain(error)))
    &&& (receipt is TimedOut ==>
        (result matches LeaseWriteOutcome::Uncertain(error) && unresolved_write_error_result(error)))
}

}
