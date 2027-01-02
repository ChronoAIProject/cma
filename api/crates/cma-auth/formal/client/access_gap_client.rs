use cma_auth::access_gap::*;
use vstd::prelude::*;

verus! {

pub fn check_key_step() {
    let first = key_step(true, Some(401), false);
    let second = key_step(true, Some(401), true);
    let missing = key_step(true, None, false);
    let disabled = key_step(false, None, false);
    assert(disabled is Existing);
    let forbidden = key_step(true, Some(403), false);
    let off = key_step(false, Some(401), false);
    assert(first is Renew && missing is Wait && forbidden is Existing && off is Existing);
    assert(second is Wait); // checks key_step_rule with access_gap_client::check_key_step in access_gap::only_one_renewal_before_reservation
}

pub fn check_press_step() {
    let absent = press_step(true, false, true, false, false, false);
    let off = press_step(true, true, false, true, true, false);
    let renew = press_step(true, true, true, true, true, false);
    let ready = press_step(true, true, true, true, true, true);
    let ended = press_step(true, true, true, false, false, true);
    assert(absent is Refuse && off is Unavailable && renew is Renew && ready is Wake);
    assert(ended is Fetch); // checks press_step_rule with access_gap_client::check_press_step in access_gap::press_requires_a_person_and_session
}

pub fn check_access_end() {
    let missing = access_end(false, true, true);
    let ordinary = access_end(true, false, false);
    let timeout = access_end(true, false, true);
    assert(missing is MissingService && ordinary is Ordinary);
    assert(timeout is TimedOut); // checks access_end_rule with access_gap_client::check_access_end in access_gap::only_a_waiting_deadline_times_out
}

pub fn check_recheck_handle() {
    let next = recheck_handle(true, true, true, 3, 4);
    let skipped = recheck_handle(true, true, true, 3, 5);
    let replaced = recheck_handle(true, true, false, 3, 4);
    assert(!skipped && !replaced);
    assert(next); // checks recheck_handle_rule with access_gap_client::check_recheck_handle in access_gap::only_one_generation_of_the_same_handle
}

pub fn check_binding_offer() {
    let off = binding_offer(Some(403), Some("exchange_not_allowed"));
    let unknown = binding_offer(Some(401), Some("invalid_request"));
    let fault = binding_offer(Some(503), None);
    let lost = binding_offer(None, None);
    let offered = binding_offer(Some(400), Some("invalid_request"));
    assert(off is Off && unknown is Off && fault is Fault && lost is Fault);
    assert(offered is Offered); // checks binding_offer_rule with access_gap_client::check_binding_offer in access_gap::only_the_exact_missing_input_answer_confirms_an_offer
}

}
