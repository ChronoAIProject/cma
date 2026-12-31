use cma_operation_runner::agent_ownership::cleanup_pacing::{
    BackgroundHandoffError, background_handoff_error, cleanup_attempt_slot,
    cleanup_deferral, cleanup_history_agent, cleanup_intervention_required, confirmed_cleanup_binding,
};

verus! {

pub fn check_cleanup_deferral(enabled: bool, active: Option<bool>, cooldown: Option<u128>) {
    let disabled = cleanup_deferral(false, Some(true), Some(1));
    let due = cleanup_deferral(true, Some(false), Some(0));
    let deferred = cleanup_deferral(true, Some(false), Some(1));
    assert(disabled is Disabled && due is Due && deferred is Deferred); // checks cleanup_deferral_result with check_cleanup_deferral in cleanup_pacing::admits_cleanup_only_with_a_spare_slot_for_this_agent
    let actual = cleanup_deferral(enabled, active, cooldown);
    assert(actual is ReadActive <==> enabled && active is None);
    assert(actual is ReadCooldown <==> enabled && active == Some(false) && cooldown is None);
}

pub fn check_background_handoff_ownership_error(detail: String) {
    let ghost expected = OwnershipError::Unavailable(detail);
    let error = BackgroundHandoffError::ReceiverUnavailable(detail).into_ownership_error();
    assert(error == expected); // checks background_handoff_ownership_error with check_background_handoff_ownership_error in cleanup_pacing::handoff_unavailability_uses_the_receiver_acknowledgement
    let stale = BackgroundHandoffError::Ownership(OwnershipError::Stale).into_ownership_error();
    assert(stale is Stale);
}

pub fn check_background_handoff_error(detail: String, later: String) {
    let ghost expected = BackgroundHandoffError::ReceiverUnavailable(detail);
    let early = background_handoff_error(false, OwnershipError::Unavailable(detail));
    assert(early == expected); // checks background_handoff_error_result with check_background_handoff_error in cleanup_pacing::handoff_unavailability_uses_the_receiver_acknowledgement
    let late = background_handoff_error(true, OwnershipError::Unavailable(later));
    assert(late is Ownership);
    let stale = background_handoff_error(false, OwnershipError::Stale);
    assert(stale == BackgroundHandoffError::Ownership(OwnershipError::Stale));
}

pub fn check_cleanup_attempt_slot() {
    let exact = cleanup_attempt_slot(false, 1, 1);
    assert(!exact); // checks cleanup_attempt_slot_result with check_cleanup_attempt_slot in cleanup_pacing::admits_cleanup_only_with_a_spare_slot_for_this_agent
    let spare = cleanup_attempt_slot(false, 0, 1);
    assert(spare);
    let already_active = cleanup_attempt_slot(true, 0, 1);
    assert(!already_active);
}

pub fn check_cleanup_intervention() {
    let tenth = cleanup_intervention_required(10);
    assert(tenth); // checks cleanup_intervention_result with check_cleanup_intervention in cleanup_pacing::cleanup_intervention_starts_at_the_tenth_failure
    let ninth = cleanup_intervention_required(9);
    assert(!ninth);
}

pub fn check_cleanup_history_agent() {
    let agent = 31u8;
    let active = cleanup_history_agent(true, &agent);
    assert(active matches Some(acknowledged) && *acknowledged == 31u8); // checks cleanup_history_agent_result with check_cleanup_history_agent in cleanup_pacing::cleanup_acknowledgement_preserves_the_agent_when_enabled
    let inactive = cleanup_history_agent(false, &agent);
    assert(inactive is None);
}

pub fn check_confirmed_cleanup_binding() {
    let unconfirmed = confirmed_cleanup_binding(Some((12u8, false)));
    assert(unconfirmed is None); // checks confirmed_cleanup_binding_result with check_confirmed_cleanup_binding in cleanup_pacing::cleanup_history_checks_only_a_confirmed_original_binding
    let confirmed = confirmed_cleanup_binding(Some((12u8, true)));
    assert(confirmed == Some(12u8));
}

}
