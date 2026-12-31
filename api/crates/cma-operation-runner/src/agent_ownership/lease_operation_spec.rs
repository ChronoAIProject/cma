verus! {

pub open spec fn bounded_store_reply_result<T>(
    observed: Option<Result<T, OwnershipError>>,
    result: Result<T, OwnershipError>,
) -> bool {
    &&& (observed matches Some(completed) ==> result == completed)
    &&& (observed is None ==> (result matches Err(OwnershipError::Unavailable(message))
        && message@ == "ownership operation exceeded its deadline"@))
}

pub open spec fn acquisition_needs_reconciliation_result<Clock, Lease, Token>(
    outcome: &LeaseWriteOutcome<Clock, Lease, Token>,
    result: bool,
) -> bool {
    result <==> outcome is Uncertain
}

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

pub open spec fn acquisition_settlement_result<Clock, Lease, Token>(
    outcome: LeaseWriteOutcome<Clock, Lease, Token>,
    retained: bool,
    receiver: Option<Settlement>,
    result: AcquisitionSettlement<Clock, Lease, Token>,
) -> bool {
    match result {
        AcquisitionSettlement::Granted { started, now_ms, lease } =>
            outcome == (LeaseWriteOutcome::Acquired { started, now_ms, lease: Some(lease) }),
        AcquisitionSettlement::Reconciled(token) =>
            outcome == LeaseWriteOutcome::ReconciledAcquisition(Some(token)),
        AcquisitionSettlement::NoOwner { remove_slot } =>
            ((outcome matches LeaseWriteOutcome::Acquired { lease: None, .. })
                || outcome == LeaseWriteOutcome::ReconciledAcquisition(None))
            && (remove_slot <==> !retained || receiver is Some),
        AcquisitionSettlement::NotIssued { error, remove_slot } =>
            outcome == LeaseWriteOutcome::NotIssued(error) && (remove_slot <==> !retained),
        AcquisitionSettlement::Uncertain(error) => outcome == LeaseWriteOutcome::Uncertain(error),
        AcquisitionSettlement::WrongOperation => outcome is Renewed || outcome is RenewalRefused,
    }
}

pub open spec fn unissued_acquisition_result(
    error: &OwnershipError, policy: MaintenancePolicy, may_publish: bool,
    draining: Option<bool>, result: UnissuedAcquisition,
) -> bool {
    let can_ignore_stale = *error is Stale && !may_publish;
    let contains = *error is Unavailable && policy is ContainFailures;
    &&& (result is SampleDraining <==> can_ignore_stale && draining is None)
    &&& (result is IgnoreDraining <==> can_ignore_stale && draining == Some(true))
    &&& (result is LogContained <==> contains)
    &&& (result is ReturnError <==> !contains && (!can_ignore_stale || draining == Some(false)))
}

pub open spec fn settled_acquisition_epoch_result(
    receiver: Option<Settlement>, result: Option<u64>,
) -> bool {
    &&& (result is Some <==> receiver matches Some(Settlement::Superseded { .. }))
    &&& (result matches Some(epoch) ==> receiver == Some(Settlement::Superseded { newer_epoch: epoch }))
}

pub open spec fn supersede_acquisition_receiver_result(
    receiver: Option<Option<Settlement>>, epoch: u64, result: Option<Settlement>,
) -> bool {
    &&& (result is Some <==> receiver == Some(None))
    &&& (result is Some ==> result == Some(Settlement::Superseded { newer_epoch: epoch }))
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
