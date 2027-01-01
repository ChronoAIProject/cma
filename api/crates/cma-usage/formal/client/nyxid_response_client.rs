use cma_usage::nyxid_response_rules::*;
use vstd::prelude::*;

verus! {

pub fn only_the_four_provider_validation_states_are_admitted() {
    proof {
        reveal_strlit("pending");
        reveal_strlit("validated");
        reveal_strlit("superseded");
        reveal_strlit("rejected");
        reveal_strlit("accepted");
    }
    let pending = nyxid_completeness_status(Some("pending"));
    let validated = nyxid_completeness_status(Some("validated"));
    let superseded = nyxid_completeness_status(Some("superseded"));
    let rejected = nyxid_completeness_status(Some("rejected"));
    let unknown = nyxid_completeness_status(Some("accepted"));
    let missing = nyxid_completeness_status(None);
    assert(pending && validated && superseded && rejected && !unknown && !missing); // checks nyxid_completeness_status_rule as nyxid_completeness_status with nyxid_response_client::only_the_four_provider_validation_states_are_admitted in nyxid_response_boundary::nyxid_response_requires_the_original_method_route_and_provider_code
}

pub fn only_a_missing_lookup_is_absent_before_polling_the_body() {
    let missing_lookup = nyxid_response_start(404, true);
    let missing_submit = nyxid_response_start(404, false);
    let forbidden = nyxid_response_start(403, true);
    let conflict = nyxid_response_start(409, false);
    let throttled = nyxid_response_start(429, false);
    let unavailable = nyxid_response_start(500, false);
    assert(matches!(missing_lookup, NyxIdResponseStart::Absent) // checks nyxid_response_start_rule as nyxid_response_start with nyxid_response_client::only_a_missing_lookup_is_absent_before_polling_the_body in nyxid_response_boundary::nyxid_response_requires_the_original_method_route_and_provider_code
        && matches!(missing_submit, NyxIdResponseStart::ReadBody)
        && matches!(forbidden, NyxIdResponseStart::Forbidden)
        && matches!(conflict, NyxIdResponseStart::ReadConflictBody)
        && matches!(throttled, NyxIdResponseStart::RateLimited)
        && matches!(unavailable, NyxIdResponseStart::Unavailable));
}

pub fn changes_and_predecessor_wait_are_distinct_from_identity_conflicts() {
    proof {
        reveal_strlit("conflict");
        reveal_strlit("stream_not_open");
        reveal_strlit("predecessor_missing");
        reveal_strlit("statement_predecessor_missing");
        reveal_strlit("usage-cursors");
        reveal_strlit("usage-receipts");
    }
    let cursor_path = ["usage-cursors", "fixture"];
    let receipt_path = ["usage-receipts", "fixture"];
    let cursor = nyxid_response_body(409, true, &cursor_path, Some("conflict"));
    let receipt = nyxid_response_body(409, true, &receipt_path, Some("conflict"));
    let missing = nyxid_response_body(409, false, &[], Some("statement_predecessor_missing"));
    let accepted = nyxid_response_body(201, false, &[], None);
    let invalid = nyxid_response_body(201, true, &[], None);
    assert(matches!(cursor, NyxIdResponseBody::CursorChanged) // checks nyxid_response_body_rule as nyxid_response_body with nyxid_response_client::changes_and_predecessor_wait_are_distinct_from_identity_conflicts in nyxid_response_boundary::nyxid_response_requires_the_original_method_route_and_provider_code
        && matches!(receipt, NyxIdResponseBody::Conflict)
        && matches!(missing, NyxIdResponseBody::Prerequisite)
        && matches!(accepted, NyxIdResponseBody::Accepted)
        && matches!(invalid, NyxIdResponseBody::Invalid));
}

pub fn request_bodies_include_the_exact_limit_and_exclude_empty_bytes() {
    let empty = nyxid_request_body(0);
    let full = nyxid_request_body(524288);
    let excess = nyxid_request_body(524289);
    assert(!empty && full && !excess); // checks nyxid_request_body_rule as nyxid_request_body with nyxid_response_client::request_bodies_include_the_exact_limit_and_exclude_empty_bytes in nyxid_response_boundary::nyxid_response_keeps_the_exact_body_limits_and_retry_precedence
}

pub fn response_bounds_count_every_chunk_without_wrapping() {
    let full = nyxid_response_chunk(524287, 1);
    let excess = nyxid_response_chunk(524287, 2);
    let wrapped = nyxid_response_chunk(usize::MAX, 1);
    assert(full && !excess && !wrapped); // checks nyxid_response_chunk_rule as nyxid_response_chunk with nyxid_response_client::response_bounds_count_every_chunk_without_wrapping in nyxid_response_boundary::nyxid_response_keeps_the_exact_body_limits_and_retry_precedence
}

pub fn retry_prefers_numeric_seconds_then_clamps_date_and_uses_the_original_default() {
    let numeric = nyxid_retry_after(Some(7), Some(99));
    let min = nyxid_retry_after(None, Some(0));
    let max = nyxid_retry_after(None, Some(u64::MAX));
    let default = nyxid_retry_after(None, None);
    assert(numeric == 7 && min == 1 && max == 3600 && default == 30); // checks nyxid_retry_after_rule as nyxid_retry_after with nyxid_response_client::retry_prefers_numeric_seconds_then_clamps_date_and_uses_the_original_default in nyxid_response_boundary::nyxid_response_keeps_the_exact_body_limits_and_retry_precedence
}

}
