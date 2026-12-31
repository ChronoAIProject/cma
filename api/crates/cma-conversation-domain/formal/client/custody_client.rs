use cma_conversation_domain::read_custody::{
    extends_kept_window, falls_back_to_durable_reads, may_review_outside_approval, row_source, valid_unbound_response,
};

verus! {

pub fn check_outside_approval() {
    let owner = may_review_outside_approval(true, true);
    let reader = may_review_outside_approval(false, true);
    let limited = may_review_outside_approval(true, false);
    assert(owner && !reader && !limited); // checks outside_approval_rule with check_outside_approval in read_custody::only_the_owner_reviews_an_outside_approval
}

pub fn check_durable_fallback() {
    let owner = falls_back_to_durable_reads(true, true);
    let reader = falls_back_to_durable_reads(false, true);
    let durable = falls_back_to_durable_reads(true, false);
    assert(owner && !reader && !durable); // checks durable_fallback_rule with check_durable_fallback in read_custody::only_the_owner_goes_on_with_durable_reads
}

pub fn check_row_source() {
    let held = row_source(true, true);
    let kept = row_source(false, true);
    let missing = row_source(false, false);
    assert(held is Held && kept is Refuse && missing is Reopen); // checks row_source_rule with check_row_source in read_custody::a_complete_copy_is_never_reopened
}

pub fn check_window_extension() {
    let behind = extends_kept_window(Some(3), 4);
    let level = extends_kept_window(Some(4), 4);
    let ahead = extends_kept_window(Some(5), 4);
    let none = extends_kept_window(None, 4);
    assert(behind && !level && !ahead && !none); // checks window_extension_rule with check_window_extension in read_custody::a_window_grows_to_the_head
}

pub fn check_unbound_response() {
    let empty = valid_unbound_response(false, 0);
    let filled = valid_unbound_response(false, 1);
    let bound = valid_unbound_response(true, 1);
    assert(empty && !filled && bound); // checks unbound_response_rule with check_unbound_response in read_custody::a_response_without_a_turn_is_empty
}

}
