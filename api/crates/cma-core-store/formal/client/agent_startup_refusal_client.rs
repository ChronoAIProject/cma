use cma_core_store::agent_log_segments::startup_failure::worktree_refusal::rules::*;
use cma_operation_runner::fenced_timeout::RollbackCause;
use vstd::prelude::*;

verus! {

pub fn a_proof_needs_its_reservation_and_cause() {
    let purged = EndedReceiver::Purged { fence: Some(4) };
    let own = proof_refusal(purged, Some(4), RollbackCause::Deadline);
    let other = proof_refusal(purged, Some(5), RollbackCause::Deadline);
    let unread = proof_refusal(purged, None, RollbackCause::Deadline);
    let foreign = proof_refusal(EndedReceiver::Purged { fence: None }, None, RollbackCause::Deadline);
    let refused = proof_refusal(EndedReceiver::Checkout { on_purge: false }, None, RollbackCause::EffectRefused);
    let late = proof_refusal(EndedReceiver::Checkout { on_purge: false }, None, RollbackCause::Deadline);
    let purge = proof_refusal(EndedReceiver::Checkout { on_purge: true }, None, RollbackCause::Deadline);
    assert(own is None && other == Some(ProofRefusal::OtherReservation) && unread == Some(ProofRefusal::OtherReservation) && foreign == Some(ProofRefusal::NotAnAgentSlot) && refused is None && late == Some(ProofRefusal::OtherCause) && purge is None); // checks startup_proof_rule with agent_startup_refusal_client::a_proof_needs_its_reservation_and_cause in agent_startup_refusal::a_proof_counts_only_for_its_reservation_and_cause
}

pub fn a_receiver_is_bound_by_its_own_evidence(own: bool) {
    let equal = |held: &u8| -> (same: bool) ensures same == own, { own };
    let reserved = StoredEvidence::<'_, u8, u8> { reservation: StoredReservation::Held(&1), checkout: None };
    let refused = StoredEvidence::<'_, u8, u8> { reservation: StoredReservation::Absent, checkout: Some(&2) };
    let both = StoredEvidence::<'_, u8, u8> { reservation: StoredReservation::Held(&1), checkout: Some(&2) };
    let (purged, at_purge, at_open) = (EndedReceiver::Purged { fence: Some(4) }, EndedReceiver::Checkout { on_purge: true }, EndedReceiver::Checkout { on_purge: false });
    let purge = bound_evidence(purged, reserved, equal, equal);
    let late = bound_evidence(at_purge, reserved, equal, equal);
    let open = bound_evidence(at_open, refused, equal, equal);
    let mixed = bound_evidence(purged, both, equal, equal);
    let foreign = bound_evidence(at_open, both, equal, equal);
    assert(purge == (if own { Some(BoundEvidence::Reservation) } else { None }) && late == (if own { Some(BoundEvidence::ReservationWithCheckout) } else { None }) && open == (if own { Some(BoundEvidence::Checkout) } else { None }) && mixed is None && foreign is None); // checks startup_evidence_rule with agent_startup_refusal_client::a_receiver_is_bound_by_its_own_evidence in agent_startup_refusal::a_receiver_is_bound_only_by_its_own_evidence
}

pub fn a_refused_checkout_had_no_other_effect(own: &str, other: &str, held: bool)
    requires own@ != other@,
{
    let equal = |marker: &u8| -> (same: bool) ensures same == held, { held };
    let open = RefusedOpen::<'_, u8> {
        checkout: Some(&1), request: Some(own), skill_refused: false, debts: 0, receipts: 0, ready_at: None, conversation: None, generation: None,
    };
    let fits = refused_open_fits(&open, own, equal);
    let foreign = refused_open_fits(&open, other, equal);
    let ran = refused_open_fits(&RefusedOpen { generation: Some(1), ..open }, own, equal);
    let settled = refused_open_fits(&RefusedOpen { receipts: 1, ..open }, own, equal);
    assert(fits == held && !foreign && !ran && !settled); // checks startup_refused_open_rule with agent_startup_refusal_client::a_refused_checkout_had_no_other_effect in agent_startup_refusal::a_refused_checkout_belongs_to_an_open_without_other_effects
}

pub fn a_person_can_repair_a_refused_checkout() {
    let refused = EndedReceiver::Checkout { on_purge: true };
    let manual = command_waits(refused, StartOrigin::Manual);
    let profile = command_waits(refused, StartOrigin::WorkspaceProfile);
    let trigger = command_waits(refused, StartOrigin::Trigger);
    let purged = command_waits(EndedReceiver::Purged { fence: Some(4) }, StartOrigin::Manual);
    assert(manual && profile && !trigger && !purged); // checks startup_command_waits_rule with agent_startup_refusal_client::a_person_can_repair_a_refused_checkout in agent_startup_refusal::only_a_repairable_checkout_keeps_its_command
}

pub fn a_first_command_must_stay_the_claimed_one(own: &str, other: &str, held: bool)
    requires own@ != other@,
{
    let equal = |stored: &u8, claimed: &u8| -> (same: bool) ensures same == held, { held };
    let command = FirstCommand::<'_, u8> { receipt: Some(&1), hold: Some(own) };
    let none = FirstCommand::<'_, u8> { receipt: None, hold: None };
    let kept = command_unchanged(command, true, command, true, equal);
    let sent = command_unchanged(command, false, command, true, equal);
    let failing = command_unchanged(command, false, command, false, equal);
    let paid = command_unchanged(FirstCommand { hold: Some(other), ..command }, true, command, false, equal);
    let absent = command_unchanged(none, false, none, true, equal);
    let gone = command_unchanged(none, true, command, false, equal);
    assert(kept == held && !sent && failing == held && !paid && absent && !gone); // checks startup_command_rule with agent_startup_refusal_client::a_first_command_must_stay_the_claimed_one in agent_startup_refusal::a_startup_ends_only_with_its_claimed_command
}

pub fn a_command_fails_with_its_startup(hold: &str) {
    let command = FirstCommand::<'_, u8> { receipt: Some(&1), hold: Some(hold) };
    let failed = command_end(command, false);
    let queued = command_end(command, true);
    let orphan = command_end(FirstCommand::<'_, u8> { receipt: None, hold: Some(hold) }, true);
    let none = command_end(FirstCommand::<'_, u8> { receipt: None, hold: None }, false);
    assert(failed == CommandEnd::Fail(&1u8) && queued == CommandEnd::<u8>::Nothing && orphan == CommandEnd::<u8>::HoldWithoutCommand && none == CommandEnd::<u8>::Nothing); // checks startup_command_end_rule with agent_startup_refusal_client::a_command_fails_with_its_startup in agent_startup_refusal::a_startup_ends_only_with_its_claimed_command
}

/// The same inputs have one answer.
proof fn bound_evidence_has_one_answer<D, M, Call2: FnOnce(&D) -> bool, Call3: FnOnce(&M) -> bool>(
    ended: EndedReceiver, stored: StoredEvidence<'_, D, M>, same_reservation: Call2, same_checkout: Call3, one: Option<BoundEvidence>, other: Option<BoundEvidence>,
)
    requires
        stored.reservation matches StoredReservation::Held(held) ==> cma_core_store::rules::answers_one_result_to(same_reservation, held),
        stored.checkout matches Some(held) ==> cma_core_store::rules::answers_one_result_to(same_checkout, held),
        startup_evidence_rule(ended, stored, same_reservation, same_checkout, one),
        startup_evidence_rule(ended, stored, same_reservation, same_checkout, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn refused_open_fits_has_one_answer<M, Call2: FnOnce(&M) -> bool>(
    open: &RefusedOpen<'_, M>, request: &str, same: Call2, one: bool, other: bool,
)
    requires
        open.checkout matches Some(held) ==> cma_core_store::rules::answers_one_result_to(same, held),
        startup_refused_open_rule(open, request, same, one),
        startup_refused_open_rule(open, request, same, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn command_unchanged_has_one_answer<R, Call4: FnOnce(&R, &R) -> bool>(
    stored: FirstCommand<'_, R>, pending: bool, claimed: FirstCommand<'_, R>, waits: bool, same: Call4, one: bool, other: bool,
)
    requires
        stored.receipt matches Some(held) ==> claimed.receipt matches Some(named)
            ==> cma_core_store::rules::answers_one_result_for(same, held, named),
        startup_command_rule(stored, pending, claimed, waits, same, one),
        startup_command_rule(stored, pending, claimed, waits, same, other),
    ensures
        one == other,
{
}

} // verus!
