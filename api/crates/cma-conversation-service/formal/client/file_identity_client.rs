use cma_conversation_service::file_identity::{
    preview_empty, preview_intake, preview_projection, preview_route, preview_sender, preview_size,
};
use vstd::prelude::*;

verus! {

pub fn check_preview_route(method: &str) {
    let path = "/api/v1/agents/{id}/files/content";
    proof { reveal_strlit("GET"); reveal_strlit("HEAD"); }
    let right = preview_route("GET", Some(path));
    let wrong = preview_route("HEAD", Some(path));
    assert(right && !wrong); // checks preview_route_rule with file_identity_client::check_preview_route in file_identity::requires_get_and_exact_matched_route
    let missing = preview_route(method, None);
    assert(!missing);
}

pub fn check_preview_projection(carried: u64) {
    let path = "/api/v1/agents/{id}/files/content";
    let keep = preview_projection("GET", Some(path), true, 0, Some(carried));
    let refused = preview_projection("GET", Some(path), true, 1, Some(carried));
    assert(keep == Some(carried) && refused is None); // checks preview_projection_rule with file_identity_client::check_preview_projection in file_identity::preserves_only_the_original_eligible_proof
    let disabled = preview_projection("GET", Some(path), false, 0, Some(carried));
    assert(disabled is None);
}

pub fn check_preview_size(bytes: usize) {
    let last = preview_size(3072);
    let first_refused = preview_size(3073);
    assert(last && !first_refused); // checks preview_size_rule with file_identity_client::check_preview_size in file_identity::encoded_limit_includes_3072_bytes
    let actual = preview_size(bytes);
    assert(actual <==> bytes <= 3072);
}

pub fn check_preview_intake(method: &str, matched: Option<&str>) {
    let path = "/api/v1/agents/{id}/files/content";
    let read = preview_intake(true, Some(3072), false, "GET", Some(path));
    let refuse = preview_intake(true, Some(3072), true, "GET", Some(path));
    assert(read is Read && refuse is Refuse); // checks preview_intake_rule with file_identity_client::check_preview_intake in file_identity::intake_preserves_absence_precedence_and_header_limit
    let strip = preview_intake(false, Some(3073), true, method, matched);
    let continue_without_claim = preview_intake(true, None, false, method, matched);
    assert(strip is Strip && continue_without_claim is Continue);
}

pub fn check_preview_empty(bytes: Option<usize>) {
    let empty = preview_empty(Some(0));
    let failed = preview_empty(None);
    assert(empty && !failed); // checks preview_empty_rule with file_identity_client::check_preview_empty in file_identity::only_a_successful_zero_byte_read_qualifies
    let actual = preview_empty(bytes);
    assert(actual <==> bytes == Some(0));
}

pub fn check_preview_sender(sender: &str, now_ms: i64, expires_at_ms: i64) {
    let accepted = preview_sender("member-a", "member-a", 101, 100, false);
    let expired = preview_sender("member-a", "member-a", 100, 100, false);
    assert(accepted && !expired); // checks preview_sender_rule with file_identity_client::check_preview_sender in file_identity::sender_must_match_and_be_live_and_undrained
    let draining = preview_sender(sender, sender, expires_at_ms, now_ms, true);
    assert(!draining);
}

}
