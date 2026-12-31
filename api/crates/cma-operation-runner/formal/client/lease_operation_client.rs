use cma_operation_runner::agent_ownership::lease_operation::{
    LeasePlacementEvidence, LeaseWriteKind, LeaseWriteOutcome, LeaseWriteReceipt,
    ReplacementAcquisition, apply_receipt, lease_placement_allows_acquisition, lease_task_is_running,
    lease_task_loss, lease_write_receipt, replacement_acquisition, unresolved,
};

verus! {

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
