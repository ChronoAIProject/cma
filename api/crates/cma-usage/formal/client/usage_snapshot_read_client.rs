use cma_usage::usage_snapshot_read_rules::*;
use vstd::prelude::*;

verus! {

pub fn continued_reads_only_classify_snapshot_too_old_as_invalid() {
    let expired = usage_snapshot_error(true, Some(239));
    let first = usage_snapshot_error(false, Some(239));
    let change_stream = usage_snapshot_error(true, Some(286));
    let other = usage_snapshot_error(true, None);
    assert(expired is InvalidContinuation && first is DriverError // checks usage_snapshot_error_rule as usage_snapshot_error with usage_snapshot_read_client::continued_reads_only_classify_snapshot_too_old_as_invalid in usage_snapshot_read_boundary::continued_snapshot_keeps_the_original_expiry_and_custody_refusals
        && change_stream is DriverError && other is DriverError);
}

pub fn lookahead_also_requires_a_current_custody_check() {
    let empty = usage_recheck(0);
    let one = usage_recheck(1);
    let with_lookahead = usage_recheck(201);
    assert(!empty && one && with_lookahead); // checks usage_recheck_rule as usage_recheck with usage_snapshot_read_client::lookahead_also_requires_a_current_custody_check in usage_snapshot_read_boundary::continued_snapshot_keeps_the_original_expiry_and_custody_refusals
}

pub fn actual_snapshot_row_identifiers_and_owners_reach_the_live_query() {
    let both = usage_row_identity(Some("sandbox-id"), Some("recorded-owner"));
    let missing_id = usage_row_identity(None, Some("recorded-owner"));
    let missing_owner = usage_row_identity(Some("sandbox-id"), None);
    assert(missing_id.is_none() && missing_owner.is_none() // checks usage_identity_rule as usage_identity with usage_snapshot_read_client::actual_snapshot_row_identifiers_and_owners_reach_the_live_query in usage_snapshot_read_boundary::snapshot_read_preserves_actual_id_and_owner_scope
        && (both matches Some(identity) && identity.id@ == "sandbox-id"@
            && identity.owner@ == "recorded-owner"@));
}

pub fn owner_scope_keeps_the_actual_owner_and_admits_the_unscoped_read() {
    let scoped = usage_owner_scope(Some("actual-owner"));
    let unscoped = usage_owner_scope(None);
    assert(unscoped.is_none() && (scoped matches Some(key) && key.0@ == "owner"@ && key.1@ == "actual-owner"@)); // checks usage_owner_scope_rule as usage_owner_scope with usage_snapshot_read_client::owner_scope_keeps_the_actual_owner_and_admits_the_unscoped_read in usage_snapshot_read_boundary::snapshot_read_preserves_actual_id_and_owner_scope
}

pub fn point_read_keeps_the_actual_id_and_its_stored_field() {
    let key = usage_state_lookup("actual-sandbox");
    assert(key.0@ == "_id"@ && key.1@ == "actual-sandbox"@); // checks usage_state_lookup_rule as usage_state_lookup with usage_snapshot_read_client::point_read_keeps_the_actual_id_and_its_stored_field in usage_snapshot_read_boundary::snapshot_read_preserves_actual_id_and_owner_scope
}

pub fn either_direction_of_custody_count_drift_is_refused() {
    let exact = usage_custody(true, 201, 201);
    let missing = usage_custody(true, 201, 200);
    let extra = usage_custody(true, 201, 202);
    let first = usage_custody(false, 201, 200);
    assert(exact is Present && missing is InvalidContinuation && extra is InvalidContinuation // checks usage_custody_rule as usage_custody with usage_snapshot_read_client::either_direction_of_custody_count_drift_is_refused in usage_snapshot_read_boundary::continued_snapshot_keeps_the_original_expiry_and_custody_refusals
        && first is ChangedDuringRead);
}

pub fn page_limits_reject_empty_cursor_but_accept_the_largest_page() {
    let exact = usage_page_admitted(200, Some(b"ok"));
    let first = usage_page_admitted(1, None);
    let empty = usage_page_admitted(1, Some(b""));
    let too_many = usage_page_admitted(201, None);
    let zero = usage_page_admitted(0, None);
    assert(exact && first && !empty && !too_many && !zero); // checks usage_page_rule as usage_page with usage_snapshot_read_client::page_limits_reject_empty_cursor_but_accept_the_largest_page in usage_snapshot_read_boundary::page_checks_cursor_bytes_and_retains_the_last_returned_member
}

pub fn event_seek_retains_the_original_positive_parsed_revision() {
    let positive = usage_cursor_revision(Some(22));
    let zero = usage_cursor_revision(Some(0));
    let negative = usage_cursor_revision(Some(-1));
    let absent = usage_cursor_revision(None);
    assert(positive == Some(22) && zero.is_none() && negative.is_none() && absent.is_none()); // checks usage_revision_rule as usage_revision with usage_snapshot_read_client::event_seek_retains_the_original_positive_parsed_revision in usage_snapshot_read_boundary::page_checks_cursor_bytes_and_retains_the_last_returned_member
}

pub fn usage_reader_requests_one_extra_row() {
    let first = usage_page_lookahead(1);
    let largest = usage_page_lookahead(200);
    assert(first == 2 && largest == 201); // checks usage_lookahead_rule as usage_lookahead with usage_snapshot_read_client::usage_reader_requests_one_extra_row in usage_snapshot_read_boundary::page_checks_cursor_bytes_and_retains_the_last_returned_member
}

pub fn usage_reader_removes_only_the_lookahead() {
    let exact = usage_page_retained(200, 200);
    let next = usage_page_retained(201, 200);
    let empty = usage_page_retained(0, 200);
    assert(exact == (200, false) && next == (200, true) && empty == (0, false)); // checks usage_retained_rule as usage_retained with usage_snapshot_read_client::usage_reader_removes_only_the_lookahead in usage_snapshot_read_boundary::page_checks_cursor_bytes_and_retains_the_last_returned_member
}

pub fn summary_quantities_keep_both_bson_integer_widths() {
    let small = usage_summary_quantity(StoredQuantity::Signed32(0));
    let large = usage_summary_quantity(StoredQuantity::Signed64(4_000_000_000));
    let negative = usage_summary_quantity(StoredQuantity::Signed32(-1));
    let other = usage_summary_quantity(StoredQuantity::Other);
    assert(small == Ok(0) && large == Ok(4_000_000_000) // checks usage_quantity_rule as usage_quantity with usage_snapshot_read_client::summary_quantities_keep_both_bson_integer_widths in usage_snapshot_read_boundary::summary_requires_supported_schema_and_an_actual_nonnegative_bson_integer
        && negative == Err(QuantityRefusal::Negative)
        && other == Err(QuantityRefusal::InvalidType));
}

pub fn summary_accepts_only_the_actual_supported_scalar_result() {
    let supported = usage_summary_schema(Some(true));
    let unsupported = usage_summary_schema(Some(false));
    let malformed = usage_summary_schema(None);
    assert(supported && !unsupported && !malformed); // checks usage_summary_schema_rule as usage_summary_schema with usage_snapshot_read_client::summary_accepts_only_the_actual_supported_scalar_result in usage_snapshot_read_boundary::summary_requires_supported_schema_and_an_actual_nonnegative_bson_integer
}

}
