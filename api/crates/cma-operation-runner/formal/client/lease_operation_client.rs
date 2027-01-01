use cma_operation_runner::agent_ownership::lease_operation::{
    AcquisitionSettlement, LeasePlacementEvidence, LeaseWriteKind, LeaseWriteOutcome,
    LeaseWriteReceipt, ReplacementAcquisition, UnissuedAcquisition, acquisition_needs_reconciliation, acquisition_settlement,
    apply_receipt, bounded_store_reply, lease_placement_allows_acquisition, lease_task_is_running, lease_task_loss,
    lease_write_receipt, replacement_acquisition, settled_acquisition_epoch,
    supersede_acquisition_receiver, unissued_acquisition, unresolved,
};
use cma_operation_runner::agent_ownership::{MaintenancePolicy, Settlement};

verus! {

pub fn check_bounded_store_reply(value: u64, error: OwnershipError) {
    let elapsed = bounded_store_reply::<u64>(None);
    assert(elapsed matches Err(OwnershipError::Unavailable(message)) && message@ == "ownership operation exceeded its deadline"@); // checks bounded_store_reply_result with check_bounded_store_reply in lease_operation::bounded_store_reply_keeps_store_errors_distinct_from_elapsed

    let success = bounded_store_reply(Some(Ok(value)));
    assert(success == Ok(value));
    let ghost requested_error = error;
    let refused = bounded_store_reply::<u64>(Some(Err(error)));
    assert(refused == Err(requested_error));
}

pub fn check_acquisition_needs_reconciliation<Clock, Lease, Token>(
    outcome: &LeaseWriteOutcome<Clock, Lease, Token>,
) {
    let uncertain = LeaseWriteOutcome::<u8, u8, u8>::Uncertain(OwnershipError::Stale);
    let refused = LeaseWriteOutcome::<u8, u8, u8>::NotIssued(OwnershipError::Stale);
    let needs_read = acquisition_needs_reconciliation(&uncertain);
    let refuses_read = !acquisition_needs_reconciliation(&refused);
    assert(needs_read && refuses_read); // checks acquisition_needs_reconciliation_result with check_acquisition_needs_reconciliation in lease_operation::acquisition_readback_requires_an_uncertain_write
    let actual = acquisition_needs_reconciliation(outcome);
    assert(actual <==> outcome is Uncertain);
}

pub fn check_acquisition_settlement<Clock, Lease, Token>(
    outcome: LeaseWriteOutcome<Clock, Lease, Token>,
    retained: bool,
    receiver: Option<Settlement>,
) {
    let absent = LeaseWriteOutcome::<u8, u8, u8>::ReconciledAcquisition(None);
    let cleared = acquisition_settlement(absent, true, Some(Settlement::Released));
    let kept = acquisition_settlement(LeaseWriteOutcome::<u8, u8, u8>::ReconciledAcquisition(None), true, None);
    assert((cleared matches AcquisitionSettlement::NoOwner { remove_slot: true }) && (kept matches AcquisitionSettlement::NoOwner { remove_slot: false })); // checks acquisition_settlement_result with check_acquisition_settlement in lease_operation::acquisition_settlement_preserves_slot_and_receiver_evidence
    let ghost observed = outcome;
    let actual = acquisition_settlement(outcome, retained, receiver);
    assert(actual matches AcquisitionSettlement::Granted { started, now_ms, lease } ==>
        observed == (LeaseWriteOutcome::Acquired { started, now_ms, lease: Some(lease) }));
    assert(actual matches AcquisitionSettlement::NotIssued { error, remove_slot } ==>
        observed == LeaseWriteOutcome::NotIssued(error) && remove_slot == !retained);
    assert(actual is WrongOperation <==> observed is Renewed || observed is RenewalRefused);
}

pub fn check_unissued_acquisition(error: &OwnershipError, policy: MaintenancePolicy, draining: Option<bool>) {
    let stale = OwnershipError::Stale;
    let missing = unissued_acquisition(&stale, MaintenancePolicy::Legacy, false, None);
    let draining_stale = unissued_acquisition(&stale, MaintenancePolicy::Legacy, false, Some(true));
    let running_stale = unissued_acquisition(&stale, MaintenancePolicy::Legacy, false, Some(false));
    assert(missing is SampleDraining && draining_stale is IgnoreDraining && running_stale is ReturnError); // checks unissued_acquisition_result with check_unissued_acquisition in lease_operation::acquisition_settlement_preserves_slot_and_receiver_evidence
    let publishing = unissued_acquisition(error, policy, true, draining);
    assert(publishing is LogContained <==> *error is Unavailable && policy is ContainFailures);
    assert(!(publishing is SampleDraining) && !(publishing is IgnoreDraining));
}

pub fn check_settled_acquisition_epoch(receiver: Option<Settlement>) {
    let exact = settled_acquisition_epoch(Some(Settlement::Superseded { newer_epoch: 7 }));
    let released = settled_acquisition_epoch(Some(Settlement::Released));
    assert(exact == Some(7) && released is None); // checks settled_acquisition_epoch_result with check_settled_acquisition_epoch in lease_operation::acquisition_settlement_preserves_slot_and_receiver_evidence
    let observed = settled_acquisition_epoch(receiver);
    assert(observed matches Some(epoch) ==> receiver == Some(Settlement::Superseded { newer_epoch: epoch }));
}

pub fn check_supersede_acquisition_receiver(receiver: Option<Option<Settlement>>, epoch: u64) {
    let pending = supersede_acquisition_receiver(Some(None), 7);
    let settled = supersede_acquisition_receiver(Some(Some(Settlement::Released)), 7);
    assert(pending == Some(Settlement::Superseded { newer_epoch: 7 }) && settled is None); // checks supersede_acquisition_receiver_result with check_supersede_acquisition_receiver in lease_operation::acquisition_settlement_preserves_slot_and_receiver_evidence
    let actual = supersede_acquisition_receiver(receiver, epoch);
    assert(actual is None <==> receiver != Some(None));
    assert(actual is Some ==> actual == Some(Settlement::Superseded { newer_epoch: epoch }));
}

pub fn check_unresolved_write_error() {
    let error = unresolved();
    let timed = apply_receipt::<u8, u8, u8>(LeaseWriteReceipt::TimedOut);
    let ghost direct = &error matches OwnershipError::Unavailable(message)
        && message@ == "admitted lease write remains unresolved"@;
    let ghost mapped = &timed matches LeaseWriteOutcome::Uncertain(OwnershipError::Unavailable(message))
        && message@ == "admitted lease write remains unresolved"@;
    assert(direct && mapped); // checks unresolved_write_error_result with check_unresolved_write_error in lease_operation::admitted_write_receipts_keep_uncertainty_and_refusal_distinct
}

pub fn check_applied_lease_receipt<Clock, Lease, Token>(
    receipt: LeaseWriteReceipt<Lease, (Clock, i64)>,
) {
    let ghost observed = receipt;
    let actual = apply_receipt::<Clock, Lease, Token>(receipt);
    let missing = apply_receipt::<u8, u8, u8>(LeaseWriteReceipt::RenewalNotAdmitted);
    let timed = apply_receipt::<u8, u8, u8>(LeaseWriteReceipt::TimedOut);
    let refused = apply_receipt::<u8, u8, u8>(LeaseWriteReceipt::RenewalRefused(OwnershipError::Stale));
    let grant = apply_receipt::<u8, u8, u8>(LeaseWriteReceipt::Acquired { sample: (11, 22), lease: Some(7) });
    let ghost missing_not_issued = &missing matches LeaseWriteOutcome::NotIssued(OwnershipError::Unavailable(message))
        && message@ == "renewal admission deadline exceeded"@;
    let ghost uncertainty = actual is Uncertain <==> observed is TimedOut || observed is Uncertain;
    let ghost replacement_absent = !(actual is ReconciledAcquisition);
    assert(missing_not_issued && timed is Uncertain && uncertainty && replacement_absent && (&refused matches LeaseWriteOutcome::RenewalRefused(OwnershipError::Stale)) && (&grant matches LeaseWriteOutcome::Acquired { started, now_ms, lease } && (*started, *now_ms, *lease) == (11, 22, Some(7)))); // checks applied_lease_receipt_result with check_applied_lease_receipt in lease_operation::admitted_write_receipts_keep_uncertainty_and_refusal_distinct
}

pub fn check_replacement_acquisition<Clock, Lease, Token>(
    outcome: &LeaseWriteOutcome<Clock, Lease, Token>,
) {
    let selected = replacement_acquisition(outcome);
    let grant = LeaseWriteOutcome::<u8, u8, u8>::Acquired { started: 11, now_ms: 22, lease: Some(7) };
    let granted = replacement_acquisition(&grant);
    let reconciled = LeaseWriteOutcome::<u8, u8, u8>::ReconciledAcquisition(Some(8));
    let token = replacement_acquisition(&reconciled);
    let unresolved = LeaseWriteOutcome::<u8, u8, u8>::Uncertain(OwnershipError::Stale);
    let refused = replacement_acquisition(&unresolved);
    let ghost no_candidate = !(*outcome matches LeaseWriteOutcome::Acquired { lease: Some(_), .. })
        && !(*outcome matches LeaseWriteOutcome::ReconciledAcquisition(Some(_)));
    let ghost keeps_grant = selected matches Some(ReplacementAcquisition::Granted { started, now_ms, lease })
        ==> *outcome == (LeaseWriteOutcome::Acquired { started: *started, now_ms, lease: Some(*lease) });
    let ghost keeps_token = selected matches Some(ReplacementAcquisition::Reconciled(token))
        ==> *outcome == LeaseWriteOutcome::ReconciledAcquisition(Some(*token));
    let ghost exact_grant = granted matches Some(ReplacementAcquisition::Granted { started, now_ms, lease })
        && (*started, now_ms, *lease) == (11, 22, 7);
    let ghost exact_token = token matches Some(ReplacementAcquisition::Reconciled(token)) && *token == 8;
    assert((selected is None <==> no_candidate) && keeps_grant && keeps_token && exact_grant && exact_token && refused is None); // checks replacement_acquisition_result with check_replacement_acquisition in lease_operation::replacement_acquisition_keeps_the_exact_observed_evidence
}

pub fn check_lease_write_receipt(error: OwnershipError)
    requires error is Unavailable,
{
    let ghost expected = error;
    let renewal = LeaseWriteKind::<u8>::Renewal;
    let actual = lease_write_receipt::<u8, u8>(renewal, Some(Err(error)));
    assert(actual is Uncertain); // checks lease_write_receipt_result with check_lease_write_receipt in lease_operation::admitted_write_receipts_keep_uncertainty_and_refusal_distinct
    assert(actual == LeaseWriteReceipt::Uncertain(expected));
    let stale = lease_write_receipt::<u8, u8>(renewal, Some(Err(OwnershipError::Stale)));
    assert(stale == LeaseWriteReceipt::RenewalRefused(OwnershipError::Stale));
    let not_issued = lease_write_receipt::<u8, u8>(renewal, Some(Ok(None)));
    assert(not_issued is RenewalNotAdmitted);
    let acquisition = lease_write_receipt(LeaseWriteKind::Acquisition(11u8), Some(Ok(Some(7u8))));
    assert(acquisition == (LeaseWriteReceipt::Acquired { sample: 11u8, lease: Some(7u8) }));
}

pub fn check_lease_placement_agent() {
    proof {
        reveal_strlit("agent-a");
        reveal_strlit("agent-a ");
    }
    let matches = lease_placement_allows_acquisition(LeasePlacementEvidence::Found {
        requested: "agent-a", observed: "agent-a ",
    });
    assert(!matches); // checks lease_placement_result with check_lease_placement_agent in lease_operation::lease_placement_requires_the_exact_agent
    let exact = lease_placement_allows_acquisition(LeasePlacementEvidence::Found {
        requested: "agent-a", observed: "agent-a",
    });
    assert(exact);
    let legacy = lease_placement_allows_acquisition(LeasePlacementEvidence::Missing {
        parent_placement_available: false,
    });
    assert(legacy);
    let missing = lease_placement_allows_acquisition(LeasePlacementEvidence::Missing {
        parent_placement_available: true,
    });
    assert(!missing);
}

pub fn check_lease_task_running() {
    let running = lease_task_is_running(false, Some(true));
    assert(!running); // checks lease_task_running_result with check_lease_task_running in lease_operation::lease_task_state_keeps_unobserved_completion_distinct
    let unknown = lease_task_is_running(false, None);
    assert(unknown);
    let returned = lease_task_is_running(true, None);
    assert(!returned);
}

pub fn check_lease_task_loss() {
    let loss = lease_task_loss(false);
    assert(loss is TerminatedWithoutReceipt); // checks lease_task_loss_result with check_lease_task_loss in lease_operation::lease_join_preserves_pending_and_aborted_custody
    let aborted = lease_task_loss(true);
    assert(aborted is AbortedBeforeReceipt);
}

}
