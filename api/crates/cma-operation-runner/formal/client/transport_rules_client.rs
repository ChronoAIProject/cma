use cma_operation_runner::agent_ownership::transport_rules::{
    fault_names_receiver, live_settlement, may_mask_a_receiver_failure, owner_check_end,
    recorded_reason, revocation_cause, settlement_refusal, LiveSettlement, OwnerCheck,
    SettlementRefusal,
};
use cma_sandbox_contract::owner_protocol::{
    OwnershipFailureReason as RecordedReason, OwnershipPhase as FailedPhase,
};
use cma_sandbox_contract::receiver_settlement::ReceiverSettlementFailure as SettlementFailure;
use cma_sandbox_domain::ownership::OwnershipError as TransportRefusal;

verus! {

pub fn check_transport_owner() {
    let current = owner_check_end::<u8>(Ok(()), true);
    let lost = owner_check_end::<u8>(Ok(()), false);
    let refused = owner_check_end::<u8>(Err(7), true);
    assert(current is Current && lost is Lost && refused == OwnerCheck::Refused(7u8)); // checks owner_check_result with check_transport_owner in transport_rules::a_check_needs_an_answer_and_a_current_authority
    let unarmed = fault_names_receiver(None, "a");
    assert(!unarmed); // checks named_receiver_result with check_transport_owner in transport_rules::a_fault_reaches_only_its_receiver
    let dropped = revocation_cause(None);
    let challenge = revocation_cause(Some(FailedPhase::Challenge));
    assert(dropped@ == "confirmation_dropped"@ && challenge@ == "receiver_challenge_failed"@); // checks revocation_cause_result with check_transport_owner in transport_rules::every_failed_phase_has_its_own_cause
    let stale = recorded_reason(&TransportRefusal::Stale);
    let protocol = recorded_reason(&TransportRefusal::IncompatibleProtocol);
    assert(stale is AuthorityLost && protocol is ProtocolMismatch); // checks recorded_reason_result with check_transport_owner in transport_rules::only_the_exact_deadline_text_is_a_deadline
}

pub fn check_transport_settlement() {
    let waits = settlement_refusal(SettlementFailure::Deadline);
    let silent = settlement_refusal(SettlementFailure::Unavailable);
    let unknown = settlement_refusal(SettlementFailure::Unclassified);
    let lost = settlement_refusal(SettlementFailure::AuthorityLost);
    assert(waits is Unsettled && silent is Unsettled && !(unknown is Unsettled) && lost is Stale); // checks settlement_refusal_result with check_transport_settlement in transport_rules::a_refusal_is_never_reported_as_unsettled
    let stale = may_mask_a_receiver_failure(&TransportRefusal::Stale);
    let protocol = may_mask_a_receiver_failure(&TransportRefusal::IncompatibleProtocol);
    assert(!stale && !protocol); // checks masked_failure_result with check_transport_settlement in transport_rules::only_an_unavailable_result_may_mask_a_failure
    let typed = live_settlement(true, false);
    let settle = live_settlement(false, true);
    let revoke = live_settlement(false, false);
    assert(typed is Typed && settle is Settle && revoke is Revoke); // checks live_settlement_result with check_transport_settlement in transport_rules::the_policy_and_the_drain_choose_the_call
}

}
