use cma_operation_runner::agent_ownership::{
    provenance::{heartbeat_mark_identity, select_retry_expiry_mark, with_heartbeat_mark},
    slot_retains_authority, validity_deadline, validity_retirement_state, validity_signal_at_span, Validity,
};

verus! {

pub fn check_validity_signal() {
    let live = Validity::Live { until: 17u8, heartbeat_mark: None };
    let (next, action) = validity_signal_at_span(live, 0, AuthoritySignal::Revoke("operator"));
    assert(next == Validity::Expired { previous_until: 17u8, mark: None }); // checks validity_signal_result with check_validity_signal in local_validity::local_validity_expires_at_equality_before_signals
    assert(action is Expire);
    let (next, action) = validity_signal_at_span(live, 1, AuthoritySignal::Revoke("operator"));
    assert(next == Validity::Revoked("operator") && action is Revoke);
}

pub fn check_validity_retirement_state() {
    let expired = Validity::Expired { previous_until: 17u8, mark: None };
    let result = validity_retirement_state(expired);
    assert(result is Expired); // checks validity_retirement_state_result with check_validity_retirement_state in local_validity::local_validity_expires_at_equality_before_signals
    let live = Validity::Live { until: 17u8, heartbeat_mark: None };
    let result = validity_retirement_state(live);
    assert(result is Live);
}

pub fn check_validity_deadline() {
    let live = Validity::Live { until: 17u8, heartbeat_mark: None };
    let deadline = validity_deadline(live);
    assert(deadline == Some(17u8)); // checks validity_deadline_result with check_validity_deadline in local_validity::local_validity_expires_at_equality_before_signals
    let expired = Validity::Expired { previous_until: 17u8, mark: None };
    let deadline = validity_deadline(expired);
    assert(deadline is None);
}

pub fn check_validity_heartbeat_mark() {
    let live = Validity::Live { until: 17u8, heartbeat_mark: None };
    let marked = with_heartbeat_mark(live, 4);
    let ghost exact = marked matches Validity::Live { until, heartbeat_mark: Some(mark) }
        && until == 17u8 && heartbeat_mark_identity(mark) == (4u64, 17u8);
    assert(exact); // checks validity_heartbeat_mark_result with check_validity_heartbeat_mark in local_validity::retry_expiry_requires_the_exact_mark_generation_and_deadline
    let expired = Validity::Expired { previous_until: 17u8, mark: None };
    let skipped = with_heartbeat_mark(expired, 2);
    assert(skipped == expired);
}

pub fn check_validity_retry_expiry() {
    let live = Validity::Live { until: 17u8, heartbeat_mark: None };
    let marked = with_heartbeat_mark(live, 2);
    let (expired, _) = validity_signal_at_span(marked, 0, AuthoritySignal::Observe);
    let off_by_one = select_retry_expiry_mark(expired, 2, 1);
    assert(off_by_one is None); // checks validity_retry_expiry_result with check_validity_retry_expiry in local_validity::retry_expiry_requires_the_exact_mark_generation_and_deadline
    let foreign = select_retry_expiry_mark(expired, 3, 0);
    assert(foreign is None);
    let accepted = select_retry_expiry_mark(expired, 2, 0);
    assert(accepted matches Some(mark) && heartbeat_mark_identity(mark) == (2u64, 17u8));
}

pub fn check_slot_authority() {
    let different = slot_retains_authority(Some(7), 8);
    assert(!different); // checks slot_authority_result with check_slot_authority in local_validity::coordinator_slot_owns_only_the_retained_allocation
    let empty = slot_retains_authority(None, 8);
    assert(!empty);
    let exact = slot_retains_authority(Some(8), 8);
    assert(exact);
}

}
