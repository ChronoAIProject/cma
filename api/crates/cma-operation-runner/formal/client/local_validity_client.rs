use cma_operation_runner::agent_ownership::{
    provenance::{heartbeat_mark_identity, select_retry_expiry_mark, with_heartbeat_mark},
    slot_retains_authority, validity_deadline, validity_is_receiver_cancelled,
    validity_is_unpublished, validity_observe_at_span, validity_retirement_state,
    validity_signal_at_span, Validity,
};
use cma_operation_runner::ownership::{
    complete_local_work, local_work_admission, local_work_release, retry_evidence_action,
    LocalWorkAdmission, RetryEvidenceAction,
};

verus! {

pub fn check_validity_observe() {
    let live = Validity::Live { until: 17u8, heartbeat_mark: None };
    let observed = validity_observe_at_span(live, 0);
    assert(observed == (Validity::Expired { previous_until: 17u8, mark: None }, true)); // checks validity_observe_result with check_validity_observe in local_validity::local_validity_observations_preserve_exact_state
    let future = validity_observe_at_span(live, 1);
    assert(future == (live, false));
    let repeated = validity_observe_at_span(observed.0, -1);
    assert(repeated == (observed.0, false));
}

pub fn check_validity_unpublished() {
    let unpublished = validity_is_unpublished(Validity::<u8>::Unpublished);
    assert(unpublished); // checks validity_unpublished_result with check_validity_unpublished in local_validity::local_validity_observations_preserve_exact_state
    let cancelled = validity_is_unpublished(Validity::ReceiverCancelled { previous_until: 17u8, source: "receiver" });
    assert(!cancelled);
}

pub fn check_validity_receiver_cancelled() {
    let cancelled = validity_is_receiver_cancelled(Validity::ReceiverCancelled { previous_until: 17u8, source: "receiver" });
    assert(cancelled); // checks validity_receiver_cancelled_result with check_validity_receiver_cancelled in local_validity::local_validity_observations_preserve_exact_state
    let revoked = validity_is_receiver_cancelled(Validity::<u8>::Revoked("receiver"));
    assert(!revoked);
}

pub fn check_complete_local_work() {
    let completed = complete_local_work(Some(17u8), 41u64);
    assert(completed == Ok(41u64)); // checks local_work_completion_result with check_complete_local_work in local_validity::local_authority_rules_preserve_exact_results_and_recording
    let stale = complete_local_work(None::<u8>, 83u64);
    assert(stale is Err && stale->Err_0 is Stale);
}

pub fn check_local_work_admission(live: bool, count: usize) {
    let first = local_work_admission(true, 0);
    assert(first == LocalWorkAdmission::Admit(1)); // checks local_work_admission_result with check_local_work_admission in local_validity::local_work_count_preserves_admission_and_release
    let actual = local_work_admission(live, count);
    assert(actual is Refuse <==> !live);
    assert(actual is Overflow <==> live && count == usize::MAX);
    let at_limit = local_work_admission(true, usize::MAX);
    assert(at_limit is Overflow);
    let stale = local_work_admission(false, usize::MAX);
    assert(stale is Refuse);
}

pub fn check_local_work_release(count: usize) {
    let last = local_work_release(1);
    assert(last == Some(0usize)); // checks local_work_release_result with check_local_work_release in local_validity::local_work_count_preserves_admission_and_release
    let actual = local_work_release(count);
    assert(actual is None <==> count == 0);
    let empty = local_work_release(0);
    assert(empty is None);
}

pub fn check_retry_evidence_action() {
    let evidence = retry_evidence_action(Some(41u8), 1);
    assert(evidence matches RetryEvidenceAction::Reuse(retained) && retained == 41u8); // checks retry_evidence_action_result with check_retry_evidence_action in local_validity::local_authority_rules_preserve_exact_results_and_recording
    let fresh = retry_evidence_action(None::<u8>, 0);
    let unavailable = retry_evidence_action(None::<u8>, 1);
    assert(fresh is Install && unavailable is Refuse);
}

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
