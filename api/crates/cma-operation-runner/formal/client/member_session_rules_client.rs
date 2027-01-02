use cma_operation_runner::agent_ownership::member_session_rules::{
    member_update_retries, missing_member_permit, open_refusal, session_is_admitted, OpenRefusal,
    OpenWait,
};

verus! {

pub fn check_open_refusal(reason: String) {
    let ghost original = reason;
    let driver = open_refusal(OpenWait::Conflict, Some(reason));
    let conflict = open_refusal(OpenWait::Conflict, None);
    let elapsed = open_refusal(OpenWait::Unavailable, None);
    assert(driver == OpenRefusal::Driver(original) && conflict is Conflict && elapsed is TimedOut); // checks open_refusal_result with check_open_refusal in member_session_rules::a_refused_session_keeps_its_cause
}

pub fn check_member_update_retry() {
    let conflict = member_update_retries(Some(112));
    let other = member_update_retries(Some(11000));
    let unknown = member_update_retries(None);
    assert(conflict && !other && !unknown); // checks member_update_retry_result with check_member_update_retry in member_session_rules::only_a_write_conflict_repeats_the_update
}

pub fn check_session_admission() {
    let held = session_is_admitted(1);
    let free = session_is_admitted(0);
    assert(held && !free); // checks session_admitted_result with check_session_admission in member_session_rules::a_session_is_admitted_only_with_a_permit
}

pub fn check_missing_member_permit() {
    let missing = missing_member_permit(true, false);
    let held = missing_member_permit(true, true);
    let disabled = missing_member_permit(false, false);
    let unneeded = missing_member_permit(false, true);
    assert(missing && !held && !disabled && !unneeded); // checks missing_member_permit_result with check_missing_member_permit in member_session_rules::a_missing_permit_is_reported_only_when_required
}

}
